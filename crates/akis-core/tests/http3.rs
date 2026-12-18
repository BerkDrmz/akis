//! HTTP/3 (QUIC) indirme (#1): yerel QUIC sunucusuna (yalnızca 127.0.0.1 UDP) karşı.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use akis_core::manager::protocol_cache::HttpProtocol;
use akis_core::net::{NetworkConfig, Proxy};
use akis_core::{AddRequest, DownloadOptions, Event, Manager, Network, Status, Store, download};
use akis_lab::{Faults, content, socks5_proxy, start_tls, start_tls_at};
use sha2::{Digest, Sha256};

const MB: u64 = 1 << 20;

fn fp(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

fn tmp(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("akis-h3-{tag}-"))
        .tempdir()
        .unwrap()
}

/// Aynı port numarasında QUIC (UDP) ve `Alt-Svc` bildiren HTTPS (TCP) sunucusu.
async fn pair(body: &[u8], rate: u64) -> (akis_lab::h3::H3Lab, akis_lab::Lab) {
    for _ in 0..20 {
        let q = akis_lab::h3::start(body.to_vec(), 0, rate).await;
        let port = q.addr.port();
        let faults = Faults {
            extra_headers: vec![("Alt-Svc".into(), format!("h3=\":{port}\"; ma=3600"))],
            ..Default::default()
        };
        if let Some(t) = start_tls_at(body.to_vec(), faults, port).await {
            return (q, t);
        }
    }
    panic!("aynı numaralı UDP ve TCP portu bulunamadı");
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_over_quic_in_parallel_streams() {
    let body = content(6 * MB);
    let q = akis_lab::h3::start(body.clone(), 0, 2 * MB).await;
    let dir = tmp("dl");
    let mut o = DownloadOptions::new(q.url("dosya.bin"), dir.path());
    o.trusted_certs = vec![fp(&q.cert_der)];
    o.http3 = true;
    o.connections = 4;
    // Bu portta TCP sunucusu yok: indirme ancak QUIC'ten olabilir.
    let out = download::run(o.clone(), None, Arc::new(AtomicBool::new(false)))
        .await
        .expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    let r = o.report.lock().unwrap().clone();
    assert_eq!(r.protocol.as_deref(), Some("HTTP/3"));
    assert!(!r.h3_failed, "{:?}", r.h3_error);
    assert!(
        r.peak.unwrap_or(0) >= 2,
        "aralıklar ayrı akışlarda inmeli: {:?}",
        r.peak
    );
    // RFC 9114 §3.3: aynı sunucuya tek QUIC bağlantısı, bağlantılar akış.
    assert_eq!(q.connections.load(Ordering::SeqCst), 1);
    assert!(q.requests.load(Ordering::SeqCst) >= 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn falls_back_to_tcp_when_quic_does_not_answer() {
    let body = content(MB);
    let t = start_tls(body.clone(), Faults::default()).await;
    let dir = tmp("fallback");
    let mut o = DownloadOptions::new(t.url("a.bin"), dir.path());
    o.trusted_certs = vec![fp(&t.cert_der)];
    o.http3 = true;
    let out = download::run(o.clone(), None, Arc::new(AtomicBool::new(false)))
        .await
        .expect("TCP'ye düşmeli");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    let r = o.report.lock().unwrap().clone();
    assert_eq!(r.protocol.as_deref(), Some("HTTP/1.1"));
    assert!(r.h3_failed, "HTTP/3 hatası rapora yazılmalı");
}

#[tokio::test(flavor = "multi_thread")]
async fn quic_is_never_used_through_a_proxy() {
    let body = content(MB);
    let (q, t) = pair(&body, 0).await;
    let proxy = socks5_proxy().await;
    let dir = tmp("proxy");
    let mut o = DownloadOptions::new(t.url("p.bin"), dir.path());
    o.trusted_certs = vec![fp(&q.cert_der), fp(&t.cert_der)];
    o.http3 = true;
    o.network = Network::new(NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("socks5://{}", proxy.addr),
        },
        ..Default::default()
    })
    .unwrap();
    let out = download::run(o.clone(), None, Arc::new(AtomicBool::new(false)))
        .await
        .expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert_eq!(
        q.connections.load(Ordering::SeqCst),
        0,
        "QUIC proxy'yi atlardı"
    );
    assert!(proxy.connections.load(Ordering::SeqCst) >= 1);
    assert!(!o.report.lock().unwrap().h3_failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn manager_learns_alt_svc_then_switches_to_http3() {
    let body = content(2 * MB);
    let (q, t) = pair(&body, 0).await;
    let dir = tmp("manager");
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        dir.path().to_path_buf(),
    )
    .unwrap();
    m.set_site_rules(vec![akis_core::SiteRule {
        site: "127.0.0.1".into(),
        trusted_certs: vec![fp(&q.cert_der), fp(&t.cert_der)],
        ..Default::default()
    }])
    .unwrap();
    let mut rx = m.subscribe();
    let mut fetch = async |name: &str| {
        let rec = m
            .add(AddRequest {
                url: t.url(name),
                ..Default::default()
            })
            .expect("ekleme");
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if let Ok(Event::Updated { record }) = rx.recv().await
                    && record.id == rec.id
                    && matches!(record.status, Status::Done | Status::Failed)
                {
                    return record;
                }
            }
        })
        .await
        .expect("zaman aşımı")
    };

    // İlk indirme TCP'den; sunucu `Alt-Svc: h3` bildirir.
    let first = fetch("bir.bin").await;
    assert_eq!(first.status, Status::Done, "{:?}", first.error);
    assert_eq!(q.requests.load(Ordering::SeqCst), 0);
    let prof = m.host_protocols().remove("127.0.0.1").expect("profil");
    assert_eq!(prof.preferred, HttpProtocol::Http3);

    // İkincisi doğrudan HTTP/3'ten.
    let second = fetch("iki.bin").await;
    assert_eq!(second.status, Status::Done, "{:?}", second.error);
    assert_eq!(std::fs::read(dir.path().join("iki.bin")).unwrap(), body);
    assert!(
        q.requests.load(Ordering::SeqCst) >= 1,
        "HTTP/3 kullanılmadı"
    );
    let prof = m.host_protocols().remove("127.0.0.1").expect("profil");
    assert_eq!(prof.negotiated, HttpProtocol::Http3);
    assert_eq!(prof.h3_failures, 0);
}

#[test]
fn http3_only_for_same_host_and_port_while_fresh() {
    use akis_core::manager::protocol_cache::{AltSvcEntry, HostProtocolProfile};
    let now = 1_000_000_000_000i64;
    let entry = |host: Option<&str>, port: u16| AltSvcEntry {
        alpn: "h3".into(),
        host: host.map(str::to_string),
        port,
        max_age_secs: 3600,
    };
    let prof = |alt: Vec<AltSvcEntry>| HostProtocolProfile {
        host: "ornek.com".into(),
        negotiated: HttpProtocol::Http2,
        preferred: HttpProtocol::Http3,
        alt_svc: alt,
        h3_failures: 0,
        updated_at: now,
        h3_failed_at: None,
    };
    let url = url::Url::parse("https://ornek.com/a.bin").unwrap();
    assert!(prof(vec![entry(None, 443)]).http3_for(&url, now));
    assert!(prof(vec![entry(Some("ORNEK.com"), 443)]).http3_for(&url, now));
    // Başka port ya da başka sunucuya işaret eden bildirim kullanılmaz.
    assert!(!prof(vec![entry(None, 8443)]).http3_for(&url, now));
    assert!(!prof(vec![entry(Some("cdn.baska.net"), 443)]).http3_for(&url, now));
    // Şifresiz adres ve süresi dolan bildirim.
    let plain = url::Url::parse("http://ornek.com/a.bin").unwrap();
    assert!(!prof(vec![entry(None, 80)]).http3_for(&plain, now));
    assert!(!prof(vec![entry(None, 443)]).http3_for(&url, now + 3_601_000));
    // Son 24 saatte hata: bekle; sonra yeniden dene.
    let mut p = prof(vec![entry(None, 443)]);
    p.h3_failed_at = Some(now - 60_000);
    assert!(!p.http3_for(&url, now));
    p.h3_failed_at = Some(now - 25 * 3_600_000);
    p.updated_at = now;
    assert!(p.http3_for(&url, now));
}
