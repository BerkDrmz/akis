//! Uçtan uca deneme (2026-12-16): ilerleme penceresi sunucu konumunu sorunca (C03) süren
//! indirmenin hız sınırlayıcısı tablodan düşüyordu; sonra verilen indirme başına sınır (C04)
//! boştaki bir kovaya gidiyor, indirme sınırsız sürüyordu.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use akis_core::manager::AddRequest;
use akis_core::{Event, Manager, Store};
use akis_lab::{Faults, content, start};

const LIMIT: u64 = 200 * 1024;

#[tokio::test(flavor = "multi_thread")]
async fn per_download_limit_applies_after_server_location_was_asked() {
    // Bağlantı başına 2 MB/sn, 2 bağlantı: sınırsız ~4 MB/sn.
    let lab = start(
        content(64 << 20),
        Faults {
            rate: 2 << 20,
            ..Default::default()
        },
    )
    .await;
    let dir = std::env::temp_dir().join(format!("akis-locate-limit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);

    // İndiren tarafta ölçülür (sunucunun gönderdiği bayt TCP tamponlarıyla şişer).
    let got = Arc::new(AtomicU64::new(0));
    let mut rx = m.subscribe();
    let g = got.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let Event::Progress { downloaded, .. } = ev {
                g.fetch_max(downloaded, Ordering::Relaxed);
            }
        }
    });
    let rec = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            dir: Some(dir.clone()),
            connections: Some(2),
            ..Default::default()
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;

    // İlerleme penceresi açılınca olduğu gibi: önce konum, sonra "Uygula".
    let _ = m.server_location(rec.id).await;
    m.set_download_speed_limit(rec.id, LIMIT).unwrap();

    tokio::time::sleep(Duration::from_millis(1500)).await;
    let a = got.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let b = got.load(Ordering::Relaxed);
    let _ = m.pause(rec.id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _ = std::fs::remove_dir_all(&dir);

    let rate = (b - a) as f64 / 4.0;
    // Sınırsızken ~4 MB/sn; hata varken 4 MB/sn sürüyordu. ab0bdd3'ten beri sonradan verilen sınır
    // da tutuyor (~200 KB/sn); pay ölçüm gürültüsü için 1,5 kat.
    assert!(
        rate < 1.5 * LIMIT as f64,
        "sınır uygulanmadı ya da aşıldı: {:.0} KB/sn (hedef {} KB/sn)",
        rate / 1024.0,
        LIMIT / 1024
    );
    assert!(b > a, "indirme durmamalı");
}
