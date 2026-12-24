//! Uçtan uca motor testleri: yerel test sunucusuna karşı gerçek indirme.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use akis_core::{DownloadOptions, download};
use akis_lab::{Faults, content, start};
use sha2::{Digest, Sha256};

const MB: u64 = 1 << 20;

mod support;

async fn get(
    dir: &std::path::Path,
    size: u64,
    faults: Faults,
    conns: usize,
) -> (akis_core::Outcome, u64, Vec<u8>) {
    let body = content(size);
    let lab = start(body.clone(), faults).await;
    let mut o = DownloadOptions::new(lab.url("dosya.bin"), dir);
    o.allow_insecure_http = true;
    o.connections = conns;
    o.expected_sha256 = Some(hex::encode(Sha256::digest(&body)));
    let out = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .expect("indirme");
    let sent = lab.sent.load(std::sync::atomic::Ordering::Relaxed);
    (out, sent, body)
}

fn overfetch(sent: u64, size: u64) -> f64 {
    (sent as f64 - size as f64) / size as f64
}

#[tokio::test(flavor = "multi_thread")]
async fn fast_link_is_exact_and_verified() {
    let fixture = support::fixture("engine-fast");
    let (out, sent, body) = get(fixture.path(), 64 * MB, Faults::default(), 8).await;
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(
        overfetch(sent, 64 * MB) <= 0.01,
        "fazla indirme {}",
        overfetch(sent, 64 * MB)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn uneven_speeds_stay_within_overfetch_budget() {
    // MDM senaryosu: her üç bağlantıdan biri çok yavaş.
    let f = Faults {
        rate: 4 * MB,
        slow_every: 3,
        slow_rate: 128 * 1024,
        ..Default::default()
    };
    let fixture = support::fixture("engine-slow");
    let (out, sent, _) = get(fixture.path(), 32 * MB, f, 8).await;
    assert_eq!(out.size, 32 * MB);
    assert!(
        overfetch(sent, 32 * MB) <= 0.01,
        "fazla indirme {}",
        overfetch(sent, 32 * MB)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn recovers_from_dropped_connections() {
    // MDM senaryosu: her ikinci bağlantı 2 MiB sonra kopuyor.
    let f = Faults {
        rate: 16 * MB,
        drop_every: 2,
        drop_after: 2 * MB,
        ..Default::default()
    };
    let fixture = support::fixture("engine-drops");
    let (out, _, body) = get(fixture.path(), 24 * MB, f, 8).await;
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn latency_with_rate_cap() {
    // MDM senaryosu: 150 ms gecikme, bağlantı başına 4 MB/s.
    let f = Faults {
        rate: 4 * MB,
        latency: Duration::from_millis(150),
        ..Default::default()
    };
    let fixture = support::fixture("engine-latency");
    let (out, sent, _) = get(fixture.path(), 32 * MB, f, 8).await;
    assert_eq!(out.size, 32 * MB);
    assert!(
        overfetch(sent, 32 * MB) <= 0.01,
        "fazla indirme {}",
        overfetch(sent, 32 * MB)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn server_without_ranges_falls_back_to_one_stream() {
    let f = Faults {
        ignore_ranges: true,
        ..Default::default()
    };
    let fixture = support::fixture("engine-noranges");
    let (out, sent, body) = get(fixture.path(), 3 * MB, f, 8).await;
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    // Yoklama yanıtı atılmaz, dosya ondan okunur: ikinci istek yok.
    assert_eq!(sent, 3 * MB);
}

/// Sürdürme desteklemeyen sunucu yarıda kopar ya da susarsa indirme hata verip durmaz: baştan
/// istenir ve biter.
#[tokio::test(flavor = "multi_thread")]
async fn one_stream_survives_a_drop_and_a_silent_server() {
    let hurt = |stall: bool| Faults {
        ignore_ranges: true,
        drop_every: usize::from(!stall),
        drop_after: MB,
        stall_every: usize::from(stall),
        stall_after: MB,
        faults_first: 1,
        ..Default::default()
    };
    let (a, b) = (
        support::fixture("engine-one-drop"),
        support::fixture("engine-one-stall"),
    );
    let t = std::time::Instant::now();
    let (dropped, silent) = tokio::join!(
        get(a.path(), 3 * MB, hurt(false), 8),
        get(b.path(), 3 * MB, hurt(true), 8)
    );
    for (out, _, body) in [dropped, silent] {
        assert_eq!(std::fs::read(&out.path).unwrap(), body);
    }
    assert!(t.elapsed().as_secs() < 45, "{:?}", t.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn small_file() {
    let fixture = support::fixture("engine-small");
    let (out, _, body) = get(fixture.path(), 256 * 1024, Faults::default(), 8).await;
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_checksum_is_rejected_and_not_published() {
    let body = content(MB);
    let lab = start(body, Faults::default()).await;
    let fixture = support::fixture("engine-badsum");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(lab.url("x.bin"), &dir);
    o.allow_insecure_http = true;
    o.expected_sha256 = Some("00".repeat(32));
    let err = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap_err();
    assert!(matches!(err, akis_core::DownloadError::Checksum { .. }));
    assert!(!dir.join("x.bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_http_is_refused_by_default() {
    let fixture = support::fixture("engine-insecure");
    let o = DownloadOptions::new("http://127.0.0.1:9/x", fixture.path());
    let err = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap_err();
    assert!(matches!(err, akis_core::DownloadError::InsecureRefused));
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_then_resume_continues_where_it_left() {
    let size = 32 * MB;
    let body = content(size);
    let lab = start(
        body.clone(),
        Faults {
            rate: 4 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("engine-resume");
    let dir = fixture.path().to_path_buf();
    let sum = hex::encode(Sha256::digest(&body));
    let opts = || {
        let mut o = DownloadOptions::new(lab.url("devam.bin"), &dir);
        o.allow_insecure_http = true;
        o.expected_sha256 = Some(sum.clone());
        o
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        c.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let err = download::run(opts(), None, cancel).await.unwrap_err();
    assert!(matches!(err, akis_core::DownloadError::Paused), "{err:?}");
    assert!(
        dir.join("devam.bin.akis.part.json").exists(),
        "devam durumu yazılmalı"
    );
    assert!(!dir.join("devam.bin").exists());

    let out = download::run(opts(), None, Arc::new(AtomicBool::new(false)))
        .await
        .expect("devam");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(
        out.received < size,
        "ikinci tur yalnızca eksikleri almalı: {}",
        out.received
    );
    assert!(!dir.join("devam.bin.akis.part.json").exists());
}

/// Wikimedia ETag'i tırnaksız gönderir. O değer `If-Range` olarak geri giderse sunucu tüm dosyayı
/// yollar ve indirme "dosya değişti" diye dururdu; tarihle sorulunca parçalar gelir.
#[tokio::test(flavor = "multi_thread")]
async fn unquoted_etag_does_not_look_like_a_changed_file() {
    for last_modified in [Some("Fri, 04 Oct 2013 23:20:24 GMT".to_string()), None] {
        let f = Faults {
            etag: Some("ebd50fbf1bfef599ed3e37b9a51750e0".into()),
            last_modified,
            ..Default::default()
        };
        let fixture = support::fixture("engine-bare-etag");
        let (out, sent, body) = get(fixture.path(), 16 * MB, f, 8).await;
        assert_eq!(std::fs::read(&out.path).unwrap(), body);
        assert!(overfetch(sent, 16 * MB) <= 0.01);
    }
}
