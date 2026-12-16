//! ETag ve Last-Modified göndermeyen sunucuda duraklat/sürdür (uçtan uca deneme 2026-12-16):
//! eskiden aynı dosya bile "sunucuda değişmiş" sayılıyordu. Artık inmiş kısmın başı ve sonu
//! sunucudakiyle karşılaştırılır; aynıysa sürer, farklıysa durur.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use akis_core::{DownloadError, DownloadOptions, download};
use akis_lab::{Faults, Lab, content, start};
use sha2::{Digest, Sha256};

const MB: u64 = 1 << 20;
const NAME: &str = "dogrulayicisiz.bin";

/// Test sonunda silinen geçici klasör.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("akis-novalid-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn no_validators(rate: u64) -> Faults {
    Faults {
        rate,
        no_etag: true,
        last_modified: None,
        ..Default::default()
    }
}

fn opts(lab: &Lab, dir: &Path, sum: Option<String>) -> DownloadOptions {
    let mut o = DownloadOptions::new(lab.url(NAME), dir);
    o.allow_insecure_http = true;
    o.connections = 4;
    o.expected_sha256 = sum;
    o
}

/// Yavaş sunucudan yarıya kadar indirip duraklatır; devam bilgisindeki inmiş aralıkları döndürür.
async fn half_download(body: &[u8], dir: &Path) -> Vec<(u64, u64)> {
    let lab = start(body.to_vec(), no_validators(4 * MB)).await;
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(600)).await;
        c.store(true, Ordering::SeqCst);
    });
    let err = download::run(opts(&lab, dir, None), None, cancel)
        .await
        .unwrap_err();
    assert!(matches!(err, DownloadError::Paused), "{err:?}");
    let state = std::fs::read_to_string(download::state_path(dir, NAME)).expect("devam bilgisi");
    let v: serde_json::Value = serde_json::from_str(&state).unwrap();
    assert!(v["etag"].is_null() && v["last_modified"].is_null(), "{v}");
    let done: Vec<(u64, u64)> = serde_json::from_value(v["done"].clone()).unwrap();
    assert!(
        done.iter().any(|(a, b)| a < b),
        "bir şey inmiş olmalı: {done:?}"
    );
    done
}

#[tokio::test]
async fn unchanged_file_resumes_without_validators() {
    let size = 24 * MB;
    let body = content(size);
    let dir = TempDir::new("same");
    half_download(&body, &dir.0).await;

    // Aynı içerik, yeni sunucu (yeniden başlatılmış gibi): kaldığı yerden sürer.
    let lab = start(body.clone(), no_validators(0)).await;
    let sum = hex::encode(Sha256::digest(&body));
    let out = download::run(
        opts(&lab, &dir.0, Some(sum)),
        None,
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .expect("aynı dosya sürmeli");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(
        out.received < size,
        "yalnızca eksikler inmeli: {}",
        out.received
    );
}

/// Sunucudaki dosyada `at` konumundaki baytı değiştirip sürdürmeyi dener.
async fn resume_after_mutation(tag: &str, pick: fn(&[(u64, u64)]) -> u64) {
    let size = 24 * MB;
    let body = content(size);
    let dir = TempDir::new(tag);
    let done = half_download(&body, &dir.0).await;

    let mut changed = body.clone();
    let at = pick(&done) as usize;
    changed[at] ^= 0xff;
    let lab = start(changed, no_validators(0)).await;
    let err = download::run(
        opts(&lab, &dir.0, None),
        None,
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, DownloadError::Changed), "{tag}: {err:?}");
    // Eldeki kısım silinmez.
    assert!(
        download::state_path(&dir.0, NAME).exists(),
        "{tag}: devam bilgisi kalmalı"
    );
}

#[tokio::test]
async fn change_at_end_of_downloaded_part_stops_resume() {
    // İnmiş kısmın en son baytı.
    resume_after_mutation("tail", |done| {
        done.iter()
            .filter(|(a, b)| a < b)
            .map(|(_, b)| *b)
            .max()
            .unwrap()
            - 1
    })
    .await;
}

#[tokio::test]
async fn change_at_start_stops_resume() {
    resume_after_mutation("head", |done| {
        done.iter()
            .filter(|(a, b)| a < b)
            .map(|(a, _)| *a)
            .min()
            .unwrap()
    })
    .await;
}
