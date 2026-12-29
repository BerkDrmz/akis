//! Uçtan uca deneme (2026-12-17): hız sınırı altında
//! - süren indirmeye verilen 200 KB/sn sınırı ~1,8 kat aşılıyordu (358 KB/sn),
//! - gösterilen hız 1,7 MB/sn ile "—" arasında zıplıyor, kalan süre kısa görünüyordu.
//!
//! Nedeni: hyper ~400 KB'lık parçalar veriyor; parça sınırdan önce bütün sayılınca her bağlantı
//! 400 KB önden alıyor, 0,25 sn'lik hız penceresi de çoğu zaman boş kalıyordu.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akis_core::manager::AddRequest;
use akis_core::{Event, Manager, Store};
use akis_lab::{Faults, content, start};

const LIMIT: u64 = 200 * 1024;

/// İndirmeyi sınırsız başlatır, 1,5 sn sonra sınır verir; sınırdan 3,5 sn sonra 6 sn ölçer.
/// Dönüş: (alınan bayt hızı, ölçümde gösterilen hızlar: genel ve bağlantı tablosu toplamı).
async fn limited_mid_download(conns: usize) -> (f64, Vec<f64>) {
    // Bağlantı başına 2 MB/sn: sınırsızken 2–16 MB/sn.
    let lab = start(
        content(96 << 20),
        Faults {
            rate: 2 << 20,
            ..Default::default()
        },
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        dir.path().to_path_buf(),
    )
    .unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);

    let got = Arc::new(AtomicU64::new(0));
    let shown: Arc<Mutex<Vec<(Instant, f64, f64)>>> = Arc::default();
    let mut rx = m.subscribe();
    let (g, s) = (got.clone(), shown.clone());
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let Event::Progress {
                downloaded,
                bps,
                detail,
                ..
            } = ev
            {
                g.fetch_max(downloaded, Ordering::Relaxed);
                // İlerleme penceresinin bağlantı tablosu: bağlantı hızlarının toplamı.
                let table = detail.map_or(bps, |d| d.conns.iter().map(|c| c.bps).sum());
                s.lock().unwrap().push((Instant::now(), bps, table));
            }
        }
    });
    let rec = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            dir: Some(dir.path().to_path_buf()),
            connections: Some(conns),
            ..Default::default()
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    m.set_download_speed_limit(rec.id, LIMIT).unwrap();
    // Hız penceresi (2 sn) sınırsız dönemi geride bıraksın.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let t0 = Instant::now();
    let a = got.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(6)).await;
    let b = got.load(Ordering::Relaxed);
    // Duraklatma sırasında bağlantı tablosu boşalabilir. Hız örnekleri
    // de bayt sayacıyla aynı, etkin aktarım aralığından alınmalı.
    let t1 = Instant::now();
    let _ = m.pause(rec.id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let samples = shown
        .lock()
        .unwrap()
        .iter()
        .filter(|x| x.0 >= t0 && x.0 < t1)
        .flat_map(|x| [x.1, x.2])
        .collect();
    (
        b.saturating_sub(a) as f64 / (t1 - t0).as_secs_f64(),
        samples,
    )
}

fn check(conns: usize, (rate, shown): (f64, Vec<f64>)) {
    let kb = |v: f64| (v / 1024.0).round() as i64;
    // Düzeltmeden önce: 8 bağlantıda 389 KB/sn, 1 bağlantıda 400 KB'lık basamaklar.
    assert!(
        (0.85 * LIMIT as f64..1.15 * LIMIT as f64).contains(&rate),
        "{conns} bağlantı: {} KB/sn alındı (sınır {} KB/sn)",
        kb(rate),
        LIMIT / 1024
    );
    assert!(
        shown.len() >= 24,
        "{conns} bağlantı: az ilerleme olayı: {}",
        shown.len()
    );
    // Düzeltmeden önce örneklerin çoğu 0, kalanı ~1,6 MB/sn idi.
    let off: Vec<i64> = shown
        .iter()
        .copied()
        .filter(|v| !(0.6 * LIMIT as f64..1.4 * LIMIT as f64).contains(v))
        .map(kb)
        .collect();
    assert!(
        off.is_empty(),
        "{conns} bağlantı: gösterilen hız zıplıyor (KB/sn): {off:?} / {:?}",
        shown.iter().copied().map(kb).collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn limit_given_mid_download_holds_and_shown_speed_is_steady() {
    let (one, eight) = tokio::join!(limited_mid_download(1), limited_mid_download(8));
    check(1, one);
    check(8, eight);
}
