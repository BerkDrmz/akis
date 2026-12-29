//! Tarayıcının bitirdiği dosya listeye alınır: ağdan inmez, içi değişmez, başka dosyaya dokunulmaz.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akis_core::manager::adopt::Adopt;
use akis_core::{AddRequest, DuplicatePolicy, Manager, ManagerError, Record, Status, Store};

const URL: &str = "https://ornek.invalid/rapor.zip";

fn open(d: &Path) -> Arc<Manager> {
    std::fs::create_dir_all(d.join("akis")).unwrap();
    std::fs::create_dir_all(d.join("tarayici")).unwrap();
    let store = Arc::new(Store::open(&d.join("akis.db")).unwrap());
    Manager::new(store, d.join("akis")).unwrap()
}

fn take(m: &Arc<Manager>, path: PathBuf, size: u64) -> Result<Record, ManagerError> {
    m.add(AddRequest {
        url: URL.into(),
        on_duplicate: Some(DuplicatePolicy::Number),
        adopt: Some(Adopt { path, size }),
        ..Default::default()
    })
}

async fn done(m: &Arc<Manager>, r: &Record) -> Record {
    let t = Instant::now();
    loop {
        let now = m.store().get(r.id).unwrap();
        if now.status != Status::Running {
            return now;
        }
        assert!(t.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_browser_file_joins_the_list_without_any_request() {
    let d = tempfile::tempdir().unwrap();
    let m = open(d.path());
    let body = akis_lab::content(300_000);
    // Adres çözülemez: ağa çıkılsaydı indirme başarısız olurdu.
    for want in ["rapor.zip", "rapor (1).zip"] {
        let from = d.path().join("tarayici/rapor.zip");
        std::fs::write(&from, &body).unwrap();
        let rec = done(&m, &take(&m, from.clone(), 300_000).unwrap()).await;
        assert_eq!(rec.status, Status::Done, "{:?}", rec.error);
        let path = rec.path.unwrap();
        assert_eq!(path.parent().unwrap(), d.path().join("akis"));
        // Var olan dosyanın üstüne yazılmaz.
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), want);
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(rec.size, Some(300_000));
        assert_eq!(rec.sha256.unwrap().len(), 64);
        assert!(!from.exists());
    }
    // Aynı klasördeyse yerinde ve aynı adla kalır.
    let here = d.path().join("akis/ayni.zip");
    std::fs::write(&here, &body).unwrap();
    let rec = done(&m, &take(&m, here.clone(), 300_000).unwrap()).await;
    assert_eq!(rec.path.unwrap(), here);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn anything_but_the_fresh_complete_file_is_refused_and_untouched() {
    let d = tempfile::tempdir().unwrap();
    let m = open(d.path());
    let file = d.path().join("tarayici/rapor.zip");
    std::fs::write(&file, b"icerik").unwrap();
    let link = d.path().join("tarayici/bag.zip");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    for (path, size) in [
        (file.clone(), 7),
        (file.clone(), 0),
        (link, 6),
        (d.path().join("tarayici"), 6),
        (d.path().join("yok.zip"), 6),
        (
            PathBuf::from("/etc/hosts"),
            std::fs::metadata("/etc/hosts").unwrap().len(),
        ),
    ] {
        assert!(take(&m, path.clone(), size).is_err(), "{path:?}");
    }
    assert_eq!(std::fs::read(&file).unwrap(), b"icerik");
    assert!(m.list().unwrap().is_empty());
}
