//! D01 (PAC dosyası/URL çözümleyici, sistem proxy scutil ayrıştırıcı, proxy kimlik bilgisi),
//! C03 (PAC/sistem proxy konum algılama) ve D04 (özel DoH/DoT doğrulama) testleri.

use std::fs;
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::pac::{
    PacDirective, apply_proxy_credentials, evaluate_pac, fetch_and_cache_pac, parse_scutil_proxy,
    resolve_pac_for_url,
};
use akis_core::{Dns, DnsServer, Network, NetworkConfig, Proxy};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

#[tokio::test]
async fn d01_c03_pac_evaluation_remote_cache_scutil_and_custom_dns() {
    // 1. PAC FindProxyForURL değerlendirme (shExpMatch, dnsDomainIs, isPlainHostName, isInNet).
    let pac = r#"
function FindProxyForURL(url, host) {
    // Yerel adresler doğrudan
    if (isPlainHostName(host) || isInNet(host, "10.0.0.0", "255.0.0.0")) {
        return "DIRECT";
    }
    if (dnsDomainIs(host, ".corp.internal") || shExpMatch(host, "*.special.example")) {
        return "SOCKS5 127.0.0.1:1080; DIRECT";
    }
    return "PROXY proxy.example:3128; DIRECT";
}
"#;
    assert_eq!(
        evaluate_pac(pac, "https://intranet/", "intranet"),
        vec![PacDirective::Direct]
    );
    assert_eq!(
        evaluate_pac(pac, "https://10.2.3.4/a", "10.2.3.4"),
        vec![PacDirective::Direct]
    );
    assert_eq!(
        evaluate_pac(pac, "https://dl.special.example/a", "dl.special.example"),
        vec![
            PacDirective::Socks5("127.0.0.1:1080".into()),
            PacDirective::Direct
        ]
    );
    assert_eq!(
        evaluate_pac(pac, "https://cdn.ubuntu.com/iso", "cdn.ubuntu.com"),
        vec![
            PacDirective::HttpProxy("proxy.example:3128".into()),
            PacDirective::Direct
        ]
    );

    // 2. Yerel PAC dosyası + Network::new(Proxy::Pac) doğrulaması.
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let pac_file = std::env::temp_dir().join(format!("akis-test-{n}.pac"));
    fs::write(&pac_file, pac).unwrap();
    let pac_path = pac_file.to_string_lossy().into_owned();
    assert_eq!(
        resolve_pac_for_url(&pac_path, "https://cdn.ubuntu.com/iso", "cdn.ubuntu.com").as_deref(),
        Some("http://proxy.example:3128")
    );
    let net = Network::new(NetworkConfig {
        proxy: Proxy::Pac { url: pac_path },
        ..Default::default()
    })
    .unwrap();
    assert!(net.client(false).is_ok());
    let _ = fs::remove_file(&pac_file);

    // 3. Canlı HTTP sunucusundan PAC indirme ve önbelleğe alma.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pac_clone = pac.to_string();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{pac_clone}",
                pac_clone.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });
    let pac_url = format!("http://{addr}/proxy.pac");
    fetch_and_cache_pac(&reqwest::Client::new(), &pac_url)
        .await
        .unwrap();
    assert_eq!(
        resolve_pac_for_url(&pac_url, "https://a.corp.internal/x", "a.corp.internal").as_deref(),
        Some("socks5h://127.0.0.1:1080")
    );

    // 4. macOS `scutil --proxy` ayrıştırıcısı + proxy kimlik bilgisi.
    let sample_scutil = r#"<dictionary> {
  ExceptionsList : <array> {
    0 : *.local
    1 : 169.254/16
  }
  HTTPEnable : 1
  HTTPPort : 8080
  HTTPProxy : 127.0.0.1
  ProxyAutoConfigEnable : 1
  ProxyAutoConfigURLString : http://corp.local/wpad.dat
  SOCKSEnable : 1
  SOCKSPort : 1080
  SOCKSProxy : 127.0.0.1
}"#;
    let sys = parse_scutil_proxy(sample_scutil);
    assert_eq!(sys.http_proxy.as_deref(), Some("http://127.0.0.1:8080"));
    assert_eq!(sys.socks_proxy.as_deref(), Some("socks5h://127.0.0.1:1080"));
    assert_eq!(sys.pac_url.as_deref(), Some("http://corp.local/wpad.dat"));
    assert_eq!(sys.no_proxy, "*.local,169.254/16");

    let authed = apply_proxy_credentials("http://proxy.example:3128", "berk", "sifre").unwrap();
    assert_eq!(authed, "http://berk:sifre@proxy.example:3128/");

    // 5. D04 Özel DoH / DoT doğrulama.
    let custom_dns_net = Network::new(NetworkConfig {
        dns: Dns::Doh {
            server: DnsServer::Custom {
                ip: "9.9.9.9".parse::<IpAddr>().unwrap(),
                name: "dns.quad9.net".into(),
                path: Some("/dns-query".into()),
            },
        },
        ..Default::default()
    });
    assert!(custom_dns_net.is_ok());
}

#[tokio::test]
async fn d03_interface_bound_dns_acts_as_kill_switch_on_missing_interface() {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        // Sistem DNS'i seçili olsa bile olmayan bağdaştırıcıda DNS sorgusu kill switch gibi hemen reddedilir!
        let net_sys = Network::new(NetworkConfig {
            dns: Dns::System,
            interface: Some("akis_nonexistent_if99".into()),
            ..Default::default()
        })
        .unwrap();
        let err = net_sys.resolve("example.com").await.unwrap_err();
        assert!(
            !err.is_empty(),
            "olmayan bağdaştırıcıda sistem DNS çözümlenmemeli"
        );

        // DoH seçiliyken de aynı bağdaştırıcı kilidi geçerlidir.
        let net_doh = Network::new(NetworkConfig {
            dns: Dns::Doh {
                server: DnsServer::Cloudflare,
            },
            interface: Some("akis_nonexistent_if99".into()),
            ..Default::default()
        })
        .unwrap();
        let err_doh = net_doh.resolve("example.com").await.unwrap_err();
        assert!(
            !err_doh.is_empty(),
            "olmayan bağdaştırıcıda DoH sorgusu çözümlenmemeli"
        );
    }
}
