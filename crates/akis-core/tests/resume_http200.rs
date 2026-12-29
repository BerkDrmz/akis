//! Sunucu yalnızca 127.0.0.1 üzerinde çalışır. İndirme geçici bir dizine yazılır.
//! Her iki durumda da ilk açık uçlu isteğin yanıtı 200. Sonraki sınırlı isteklere
//! bir sunucu 206 verirken diğeri aralıkları tümüyle yok sayar.

use akis_core::download::{self, DownloadOptions, Progress};
use akis_lab::{Faults, content, start_tls};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

async fn check(supports_bounded: bool) {
    let total = 2800 * 1024;
    let body = content(total);
    let lab = start_tls(
        body.clone(),
        Faults {
            ignore_open_range: true,
            ignore_ranges: !supports_bounded,
            rate: 1100 * 1024,
            latency: Duration::from_millis(200),
            accept_delay: Duration::from_millis(400),
            ..Default::default()
        },
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut opts = DownloadOptions::new(lab.url("test.bin"), dir.path());
    opts.name = Some("test.bin".into());
    opts.trusted_certs = vec![hex::encode(Sha256::digest(&lab.cert_der))];
    opts.connections = download::DEFAULT_CONNECTIONS;
    opts.auto_max = Some(16);
    opts.ramp = true;

    let (tx, mut rx) = tokio::sync::watch::channel(Progress::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    let observer = tokio::spawn(async move {
        let mut seen = Vec::new();
        while rx.changed().await.is_ok() {
            let p = rx.borrow_and_update().clone();
            if let Some(d) = p.detail {
                seen.push((p.downloaded, d.resumable));
            }
            if p.downloaded > 400 * 1024 {
                signal.store(true, Ordering::SeqCst);
                break;
            }
        }
        seen
    });
    let first = download::run(opts.clone(), Some(tx), cancel).await;
    let progress = observer.await.unwrap();
    assert!(
        matches!(first, Err(akis_core::DownloadError::Paused)),
        "{first:?}"
    );
    let ranges = opts.report.lock().unwrap().ranges;
    let last = progress.last().copied().expect("Canlı durum gelmedi");
    assert!(last.0 > 0 && last.0 < total);
    let out = download::run(opts, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    assert_eq!(out.sha256, hex::encode(Sha256::digest(&body)));
    assert!(std::fs::read(out.path).unwrap() == body);
    println!(
        "Sınırlı aralık desteği={supports_bounded}, ilerleme={progress:?}, rapor={ranges:?}, sürdürünce alınan={}/{total} bayt",
        out.received
    );
    if supports_bounded {
        assert!(out.received < total, "Kayıtlı parçalar kullanılmadı");
        assert!(
            last.1,
            "Parça isteği kabul edildiği halde durum güncellenmedi"
        );
    } else {
        assert!(
            !progress.iter().any(|&(_, resume)| resume),
            "Aralıkları yok sayan sunucu için Devam edebilir gösterildi"
        );
        assert_ne!(ranges, Some(true), "Aralık desteği yanlış kaydedildi");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn whole_only_server_must_not_promise_resume() {
    tokio::time::timeout(Duration::from_secs(30), check(false))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn bounded_range_server_resumes_from_saved_parts() {
    tokio::time::timeout(Duration::from_secs(30), check(true))
        .await
        .unwrap();
}
