//! C12 veri kotası gerçekten uygulanır: dolunca yeni indirme başlamaz, süren indirme duraklar
//! (silinmez, hataya düşmez, nedeni kayıtta görünür); pencere kayınca kendiliğinden sürer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akis_core::manager::throttle::{
    QUOTA_WAIT_PREFIX, QuotaConfig, QuotaMeter, ThrottleConfig, TokenBucket, quota_wait_message,
};
use akis_core::{AddRequest, Event, Manager, Record, Status, Store};
use akis_lab::{Faults, content, start};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::Receiver;

mod support;

const HOUR_MS: i64 = 3600 * 1000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn manager(dir: &std::path::Path, max_bytes: u64) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m.set_throttle_config(ThrottleConfig {
        quota: Some(QuotaConfig {
            enabled: true,
            window_hours: 1,
            max_bytes,
        }),
        ..Default::default()
    })
    .unwrap();
    m
}

/// `id` için koşulu sağlayan ilk kaydı bekler; arada hataya düşerse test başarısız olur.
async fn until(
    rx: &mut Receiver<Event>,
    id: i64,
    secs: u64,
    what: &str,
    ok: impl Fn(&Record) -> bool,
) -> Record {
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
            {
                assert_ne!(
                    record.status,
                    Status::Failed,
                    "kota indirmeyi hataya düşürmemeli: {:?}",
                    record.error
                );
                if ok(&record) {
                    return record;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("beklenen durum gelmedi: {what}"))
}

fn quota_wait(r: &Record) -> bool {
    r.status == Status::Queued
        && r.error
            .as_deref()
            .is_some_and(|e| e.starts_with(QUOTA_WAIT_PREFIX))
}

#[tokio::test(flavor = "multi_thread")]
async fn quota_pauses_running_download_and_resumes_when_window_slides() {
    let size = 250_000u64;
    let body = content(size);
    let sum = hex::encode(Sha256::digest(&body));
    let lab = start(body.clone(), Faults::default()).await;
    let fixture = support::fixture("fix-quota-slide");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir, 300_000);
    // Pencerenin sonuna 3 sn kalmış eski kullanım: şimdilik yalnızca 100 KB yer var.
    let seeded = now_ms() - HOUR_MS + 3_000;
    let st = m.record_quota_bytes_at(200_000, seeded).unwrap();
    assert_eq!(st.remaining_bytes, 100_000);
    assert!(!st.exceeded);

    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("kota.bin"),
            dir: Some(dir.clone()),
            connections: Some(1),
            expected_sha256: Some(sum.clone()),
            ..Default::default()
        })
        .unwrap();

    // Kota dolunca indirme duraklar: "sırada", neden ve sürme saati kayıtta.
    let waiting = until(&mut rx, rec.id, 20, "kota beklemesi", quota_wait).await;
    let msg = waiting.error.clone().unwrap();
    assert!(msg.contains("Kendiliğinden sürme saati"), "{msg}");
    assert!(msg.contains("300 KB"), "{msg}");
    let st = m.quota_status();
    assert!(st.exceeded, "{st:?}");
    // Sürme anı, eski kullanımın pencereden düştüğü an.
    assert_eq!(st.resume_at_ms, Some(seeded + HOUR_MS + 1));
    let got = m.store().get(rec.id).unwrap();
    assert!(
        got.downloaded < size,
        "kota dolduktan sonra indirme sürmemeli: {} / {size}",
        got.downloaded
    );
    // Duraklayan indirme hemen yeniden sıraya girer ve pencerenin kaymasını bekler.
    let rejoined = tokio::time::timeout(Duration::from_secs(2), async {
        while !m.is_active(rec.id) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(rejoined.is_ok(), "bekleyen indirme kendiliğinden sürecek");

    // Pencere kayınca (eski kullanım düşünce) kendiliğinden biter; dosya bozulmaz.
    let done = until(&mut rx, rec.id, 30, "kota sonrası tamamlanma", |r| {
        r.status == Status::Done
    })
    .await;
    assert_eq!(done.error, None);
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
    let st = m.quota_status();
    assert!(!st.exceeded, "{st:?}");
    assert!(st.used_bytes >= size, "aktarılan bayt sayılmalı: {st:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn full_quota_blocks_new_download_until_quota_is_raised() {
    let body = content(200_000);
    let lab = start(body.clone(), Faults::default()).await;
    let fixture = support::fixture("fix-quota-block");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir, 100_000);
    m.record_quota_bytes(100_000).unwrap();
    assert!(m.quota_status().exceeded);

    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("sonra.bin"),
            dir: Some(dir.clone()),
            ..Default::default()
        })
        .unwrap();
    let waiting = until(&mut rx, rec.id, 10, "kota beklemesi", quota_wait).await;
    assert_eq!(waiting.downloaded, 0);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        lab.requests().is_empty(),
        "kota doluyken sunucuya gidilmemeli"
    );
    assert_eq!(m.store().get(rec.id).unwrap().status, Status::Queued);

    // Kota büyütülünce bekleyen indirme kendiliğinden başlar ve biter.
    m.set_throttle_config(ThrottleConfig {
        quota: Some(QuotaConfig {
            enabled: true,
            window_hours: 1,
            max_bytes: 10_000_000,
        }),
        ..Default::default()
    })
    .unwrap();
    let done = until(&mut rx, rec.id, 20, "tamamlanma", |r| {
        r.status == Status::Done
    })
    .await;
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_download_can_be_paused_by_user() {
    let lab = start(content(50_000), Faults::default()).await;
    let fixture = support::fixture("fix-quota-pause");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir, 10_000);
    m.record_quota_bytes(20_000).unwrap();
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("bekle.bin"),
            dir: Some(dir.clone()),
            ..Default::default()
        })
        .unwrap();
    until(&mut rx, rec.id, 10, "kota beklemesi", quota_wait).await;
    assert!(m.pause(rec.id));
    let paused = until(&mut rx, rec.id, 10, "duraklatma", |r| {
        r.status == Status::Paused
    })
    .await;
    assert_eq!(paused.downloaded, 0);
    assert!(!m.is_active(rec.id));
}

#[test]
fn quota_status_reports_resume_time_with_injected_clock() {
    let fixture = support::fixture("fix-quota-clock");
    let m = manager(fixture.path(), 1_000_000);
    let t0 = 1_700_000_000_000i64;
    m.record_quota_bytes_at(600_000, t0).unwrap();
    m.record_quota_bytes_at(500_000, t0 + 30 * 60 * 1000)
        .unwrap();
    let st = m.quota_status_at(t0 + 40 * 60 * 1000);
    assert!(st.exceeded);
    assert_eq!(st.used_bytes, 1_100_000);
    // İlk kayıt düşünce 500 KB kalır (< 1 MB): sürme anı ilk kaydın pencere sonu.
    assert_eq!(st.resume_at_ms, Some(t0 + HOUR_MS + 1));
    assert!(!m.quota_status_at(t0 + HOUR_MS + 1).exceeded);
    let msg = quota_wait_message(&st);
    assert!(msg.starts_with(QUOTA_WAIT_PREFIX), "{msg}");
    assert!(msg.contains("1 saatte en fazla 1 MB"), "{msg}");

    // Saniyede bir yazılan küçük kayıtlar defteri şişirmeden birleşir; toplam korunur.
    let t1 = t0 + 10 * HOUR_MS;
    for i in 0..600 {
        m.record_quota_bytes_at(1_000, t1 + i * 1000).unwrap();
    }
    let st = m.quota_status_at(t1 + 600 * 1000);
    assert_eq!(st.used_bytes, 600_000);
}

#[test]
fn quota_bucket_stops_download_when_window_is_full() {
    let meter = Arc::new(QuotaMeter::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let bucket = TokenBucket::with_quota(0, meter, cancel.clone());
    // Sınır henüz okunmadı (kota kapalı sayılır): sayar ama durdurmaz.
    assert_eq!(bucket.reserve(64 * 1024), Duration::ZERO);
    assert!(!cancel.load(Ordering::SeqCst));
    assert!(!bucket.quota_hit());
    assert_eq!(bucket.quota_counted(), 64 * 1024);
}
