//! Proxy, uzak ad çözümleme ve bağdaştırıcıya bağlama; yerel test proxy'leriyle.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use akis_core::{
    Dns, DnsServer, DownloadError, DownloadOptions, Manager, Network, NetworkConfig, Proxy, Store,
    download,
};
use akis_lab::{Faults, content, http_proxy, socks5_proxy, start};

const MB: u64 = 1 << 20;

fn tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("akis-net-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn fetch(url: String, tag: &str, cfg: NetworkConfig) -> Result<Vec<u8>, DownloadError> {
    let mut o = DownloadOptions::new(url, tmp(tag));
    o.allow_insecure_http = true;
    o.network = Network::new(cfg).unwrap();
    let out = download::run(o, None, Arc::new(AtomicBool::new(false))).await?;
    Ok(std::fs::read(out.path).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn http_proxy_carries_every_connection() {
    let body = content(8 * MB);
    let lab = start(body.clone(), Faults::default()).await;
    let proxy = http_proxy().await;
    let cfg = NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("http://{}", proxy.addr),
        },
        ..Default::default()
    };
    assert_eq!(fetch(lab.url("p.bin"), "http", cfg).await.unwrap(), body);
    let via = proxy.connections.load(Ordering::SeqCst);
    assert!(via >= 1, "trafik proxy'den geçmeli");
    assert_eq!(
        via,
        lab.connections.load(Ordering::SeqCst),
        "sunucuya proxy dışından bağlantı olmamalı"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn socks5h_resolves_names_at_the_proxy() {
    let body = content(4 * MB);
    let lab = start(body.clone(), Faults::default()).await;
    let proxy = socks5_proxy().await;
    // Bu ad yerelde çözülemez; yalnızca proxy çözerse indirme başarır.
    let url = format!("http://akis-lab.invalid:{}/s.bin", lab.addr.port());
    let cfg = NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("socks5h://{}", proxy.addr),
        },
        ..Default::default()
    };
    assert_eq!(fetch(url.clone(), "socks5h", cfg).await.unwrap(), body);
    assert!(proxy.connections.load(Ordering::SeqCst) >= 1);

    // Aynı ad proxy'siz denenirse DNS hatası açıklayıcı metinle gelmeli.
    let err = fetch(
        url,
        "nosocks",
        NetworkConfig {
            proxy: Proxy::None,
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("DNS"), "{err}");
    assert!(
        matches!(err, DownloadError::Unreachable(..)),
        "olmayan ad yeniden denenmemeli: {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_proxy_list_bypasses_manual_proxy() {
    let body = content(MB);
    let lab = start(body.clone(), Faults::default()).await;
    let proxy = http_proxy().await;
    let cfg = NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("http://{}", proxy.addr),
        },
        no_proxy: "127.0.0.1".into(),
        ..Default::default()
    };
    assert_eq!(fetch(lab.url("n.bin"), "noproxy", cfg).await.unwrap(), body);
    assert_eq!(proxy.connections.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn dead_proxy_gives_explanatory_error() {
    let lab = start(content(MB), Faults::default()).await;
    // Dinleyen olmayan port.
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let cfg = NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("socks5://{free}"),
        },
        ..Default::default()
    };
    let t0 = std::time::Instant::now();
    let err = fetch(lab.url("d.bin"), "dead", cfg).await.unwrap_err();
    assert!(
        t0.elapsed().as_secs() < 5,
        "ayar hatası yeniden denenmemeli"
    );
    assert!(err.to_string().to_lowercase().contains("proxy"), "{err}");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test(flavor = "multi_thread")]
async fn interface_binding_acts_as_kill_switch() {
    let body = content(2 * MB);
    let lab = start(body.clone(), Faults::default()).await;
    let lo = if cfg!(target_os = "macos") {
        "lo0"
    } else {
        "lo"
    };
    let ok = NetworkConfig {
        proxy: Proxy::None,
        interface: Some(lo.into()),
        ..Default::default()
    };
    assert_eq!(fetch(lab.url("i.bin"), "iface", ok).await.unwrap(), body);
    // Var olmayan bağdaştırıcı: bağlantı hiç kurulmamalı (başka yoldan gitmemeli).
    let before = lab.connections.load(Ordering::SeqCst);
    let gone = NetworkConfig {
        proxy: Proxy::None,
        interface: Some("akisyok0".into()),
        ..Default::default()
    };
    let err = fetch(lab.url("i.bin"), "iface-gone", gone)
        .await
        .unwrap_err();
    assert!(
        matches!(err, DownloadError::Unreachable(..)),
        "yeniden denenmemeli: {err:?}"
    );
    assert_eq!(
        lab.connections.load(Ordering::SeqCst),
        before,
        "sunucuya hiç bağlantı gitmemeli"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn manager_persists_network_settings() {
    let dir = tmp("persist");
    let db = dir.join("akis.db");
    let cfg = NetworkConfig {
        proxy: Proxy::Manual {
            url: "socks5h://127.0.0.1:9050".into(),
        },
        dns: Dns::Doh {
            server: DnsServer::Quad9,
        },
        ..Default::default()
    };
    {
        let m = Manager::new(Arc::new(Store::open(&db).unwrap()), dir.clone()).unwrap();
        assert_eq!(m.network().config(), &NetworkConfig::default());
        assert!(
            m.set_network(NetworkConfig {
                proxy: Proxy::Manual {
                    url: "ftp://x".into()
                },
                ..Default::default()
            })
            .is_err()
        );
        m.set_network(cfg.clone()).unwrap();
    }
    let m = Manager::new(Arc::new(Store::open(&db).unwrap()), dir).unwrap();
    assert_eq!(m.network().config(), &cfg);
}

/// Gerçek ağ gerektirir: `cargo test -- --ignored doh`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn doh_and_dot_resolve_real_names() {
    for dns in [
        Dns::Doh {
            server: DnsServer::Cloudflare,
        },
        Dns::Dot {
            server: DnsServer::Quad9,
        },
    ] {
        let n = Network::new(NetworkConfig {
            dns: dns.clone(),
            ..Default::default()
        })
        .unwrap();
        let r = akis_core::net::test(&n, akis_core::net::TEST_URL)
            .await
            .unwrap();
        assert_eq!(r.status, 200, "{dns:?}");
        assert!(r.body.contains("ip="), "{}", r.body);
    }
}
