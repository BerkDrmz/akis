//! C11 (hız sınırlayıcı: genel, indirme başına, kuyruk başına, odak, saat penceresi) ve
//! C12 (dönen saat penceresinde veri kotası) entegrasyon testleri.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akis_core::manager::throttle::{
    QuotaConfig, ThrottleConfig, ThrottleWindow, TokenBucket, effective_limit_bps,
};
use akis_core::{Manager, Store};

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-c11-thr-{tag}-{n}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn c11_token_bucket_paces_accurately_and_hierarchy_resolves() {
    // 1. TokenBucket gerçek zamanlı hız kısıtlaması (200 KiB/s üzerinde 80 KiB aktarım).
    let bucket = TokenBucket::new(200 * 1024);
    // İlk patlamayı (50 KiB) boşaltalım.
    let _ = bucket.reserve(50 * 1024);
    let t0 = Instant::now();
    bucket.pace(40 * 1024).await; // ~200 ms sürmeli
    let dt = t0.elapsed();
    assert!(
        dt >= Duration::from_millis(140) && dt < Duration::from_millis(700),
        "TokenBucket bekleme süresi beklenti dışında: {dt:?}"
    );

    // 2. Hiyerarşik sınır çözümleme: indirme başı, genel, kuyruk, gece penceresi ve "yalnızca bu indirme".
    let mut cfg = ThrottleConfig {
        enabled: true,
        global_bps: 5_000_000,
        only_this_download: Some(10),
        windows: vec![ThrottleWindow {
            name: "Mesai".into(),
            start_hour: 9,
            end_hour: 18,
            limit_bps: 1_500_000,
        }],
        ..Default::default()
    };
    cfg.per_download_bps.insert(10, 2_000_000);
    cfg.per_queue_bps.insert(1, 3_000_000);

    // Saat 12'de (mesai): pencere (1.5M) indirme başından (2M) sıkı → 1.5M kazanır.
    assert_eq!(effective_limit_bps(&cfg, 10, Some(1), 12), 1_500_000);
    // Saat 22'de (mesai dışı): indirme başı (2M) kazanır.
    assert_eq!(effective_limit_bps(&cfg, 10, Some(1), 22), 2_000_000);
    // Odak dışındaki indirme #11 arka plan hızına (64 KiB/s) kısılır.
    assert_eq!(effective_limit_bps(&cfg, 11, Some(1), 22), 64 * 1024);
}

#[test]
fn c12_rolling_window_quota_tracks_and_expires_old_usage() {
    let dir = tmp_dir("quota");
    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();

    let mut cfg = mgr.throttle_config();
    cfg.quota = Some(QuotaConfig {
        enabled: true,
        window_hours: 6,
        max_bytes: 1_000_000,
    });
    mgr.set_throttle_config(cfg).unwrap();

    let t0: i64 = 1_700_000_000_000;
    let st1 = mgr.record_quota_bytes_at(600_000, t0).unwrap();
    assert!(!st1.exceeded);
    assert_eq!(st1.used_bytes, 600_000);
    assert_eq!(st1.remaining_bytes, 400_000);

    // 2 saat sonra 500 KB daha → toplam 1.1 MB → kota aşıldı!
    let st2 = mgr
        .record_quota_bytes_at(500_000, t0 + 2 * 3600 * 1000)
        .unwrap();
    assert!(st2.exceeded);
    assert_eq!(st2.used_bytes, 1_100_000);
    assert_eq!(st2.remaining_bytes, 0);

    // 7 saat sonra ilk 600 KB pencereden düşer → kalan kullanım 500 KB → tekrar açık!
    let st3 = mgr.quota_status_at(t0 + 7 * 3600 * 1000);
    assert!(!st3.exceeded);
    assert_eq!(st3.used_bytes, 500_000);
    assert_eq!(st3.remaining_bytes, 500_000);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn c11_c12_live_http_download_enforces_token_bucket_and_records_quota() {
    use akis_core::{AddRequest, Event, Status};
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    let dir = tmp_dir("live-http");
    let payload: Vec<u8> = (0..(256 * 1024)).map(|i| (i & 0xFF) as u8).collect();
    let payload_arc = Arc::new(payload.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        // Tek akışlı (Accept-Ranges yok) sunucu — tüm 256 KiB tek bağlantıda TokenBucket'tan geçer.
        if let Ok((mut s, _)) = listener.accept().await {
            let mut req = [0u8; 1024];
            let _ = s.read(&mut req).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_arc.len()
            );
            let _ = s.write_all(hdr.as_bytes()).await;
            for chunk in payload_arc.chunks(32 * 1024) {
                let _ = s.write_all(chunk).await;
            }
        }
    });

    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);
    mgr.set_throttle_config(ThrottleConfig {
        enabled: true,
        // 320 KiB/sn sınırı → 256 KiB dosya ~0,55 sn (patlama sonrası) sürmeli.
        global_bps: 320 * 1024,
        quota: Some(QuotaConfig {
            enabled: true,
            window_hours: 1,
            max_bytes: 1_000_000,
        }),
        ..Default::default()
    })
    .unwrap();

    let mut rx = mgr.subscribe();
    let t0 = Instant::now();
    let rec = mgr
        .add(AddRequest {
            url: format!("http://{addr}/throttled.bin"),
            dir: Some(dir.clone()),
            name: Some("throttled.bin".into()),
            connections: Some(1),
            ..Default::default()
        })
        .unwrap();

    loop {
        if let Ok(Event::Updated { record }) = rx.recv().await
            && record.id == rec.id
            && record.status != Status::Running
        {
            assert_eq!(record.status, Status::Done);
            break;
        }
    }
    let dt = t0.elapsed();
    assert!(
        dt >= Duration::from_millis(350),
        "Canlı HTTP indirmesi TokenBucket tarafından yavaşlatılmalıydı, geçen süre: {dt:?}"
    );
    let q = mgr.quota_status();
    assert_eq!(q.used_bytes, 256 * 1024);
    assert!(!q.exceeded);

    let _ = std::fs::remove_dir_all(&dir);
}
