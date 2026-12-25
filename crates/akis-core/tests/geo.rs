//! Sunucu konumu (C03): yerel ağ, CDN ve proxy, gerçek indirmeden sonra.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::geo::Distance;
use akis_core::{AddRequest, DownloadSettings, Event, Manager, Record, RuleProxy, Status, Store};
use akis_lab::{Faults, content, start};
use tokio::sync::broadcast::Receiver;

fn tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("akis-geo-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn settle(rx: &mut Receiver<Event>, id: i64) -> Record {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
                && record.status != Status::Running
            {
                return record;
            }
        }
    })
    .await
    .expect("sonuç gelmedi")
}

fn manager(dir: &std::path::Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

#[tokio::test(flavor = "multi_thread")]
async fn local_server_cdn_is_learned_from_the_download() {
    let lab = start(
        content(200_000),
        Faults {
            extra_headers: vec![("cf-ray".into(), "8a1b2c3d4e-IST".into())],
            // "İndirmeden önce" sorusu, küçük dosya bitmeden yetişsin.
            latency: Duration::from_millis(500),
            ..Default::default()
        },
    )
    .await;
    let dir = tmp("cdn");
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            ..Default::default()
        })
        .unwrap();
    // İndirmeden önce: yer ölçülür ama CDN henüz bilinmez.
    let before = m.server_location(rec.id).await.unwrap();
    assert_eq!(before.cdn, None);
    let done = settle(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let requests = lab.requests().len();

    let loc = m.server_location(rec.id).await.unwrap();
    assert_eq!(loc.host, "127.0.0.1");
    assert_eq!(loc.ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(loc.country, None, "yerel ağın ülkesi olmaz");
    assert_eq!(loc.distance, Some(Distance::Local));
    assert!(loc.rtt_ms.is_some());
    assert_eq!(loc.proxy, None);
    assert_eq!(loc.cdn.as_deref(), Some("Cloudflare"));
    assert!(loc.source.starts_with("dbip-country-lite-"));
    // Ölçüm sunucuya HTTP isteği göndermez (tek kullanımlık bağlantılar bozulmasın).
    assert_eq!(lab.requests().len(), requests);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_is_located_instead_of_the_server() {
    // Kapısı kapalı bir proxy: konum proxy'nin, süre ölçülemez; asıl sunucuya hiç gidilmez.
    let dir = tmp("proxy");
    let m = manager(&dir);
    let rec = m
        .add(AddRequest {
            url: "https://dosya.example/a.bin".into(),
            queue: true,
            settings: DownloadSettings {
                proxy: Some(RuleProxy::Manual {
                    url: "socks5h://kullanici:gizli@127.0.0.1:9".into(),
                }),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    let loc = m.server_location(rec.id).await.unwrap();
    assert_eq!(loc.host, "dosya.example");
    assert_eq!(
        loc.proxy.as_deref(),
        Some("socks5h://127.0.0.1:9"),
        "parola gösterilmez"
    );
    assert_eq!(loc.ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(loc.distance, Some(Distance::Local));
    assert_eq!(loc.rtt_ms, None);
    let _ = std::fs::remove_dir_all(&dir);
}
