//! Tıklama anında başlayan indirme: tarayıcı onaylamadan dosya ortaya çıkmaz.
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering};
use std::time::{Duration, Instant};

use akis_core::{AddRequest, DuplicatePolicy, Manager, Preferences, Record, Status, Store};
use akis_lab::{Faults, Lab, content, start};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-hold-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("in")).unwrap();
    d
}

fn open(d: &Path) -> Arc<Manager> {
    let store = Arc::new(Store::open(&d.join("akis.db")).unwrap());
    let m = Manager::new(store, d.join("in")).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

fn click(m: &Arc<Manager>, lab: &Lab) -> Record {
    m.add(AddRequest {
        url: lab.url("a.zip"),
        hold: true,
        ..Default::default()
    })
    .unwrap()
}

fn files(d: &Path) -> Vec<String> {
    let mut l: Vec<String> = std::fs::read_dir(d.join("in"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    l.sort();
    l
}

async fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_appears_only_after_approval_and_under_the_browser_name() {
    let (d, body) = (dir("onay"), content(300_000));
    let lab = start(body.clone(), Faults::default()).await;
    let m = open(&d);
    let r = click(&m, &lab);
    until("gövde", || {
        m.live_bytes(r.id).is_some_and(|l| l.0 == 300_000)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        files(&d).iter().all(|f| f.contains(".akis.")),
        "{:?}",
        files(&d)
    );
    assert!(m.is_held(r.id));
    assert!(m.release(r.id, Some("../rapor.zip")));
    assert!(!m.release(r.id, None), "ikinci onay");
    until("bitiş", || {
        m.store().get(r.id).unwrap().status == Status::Done
    })
    .await;
    let rec = m.store().get(r.id).unwrap();
    // Tarayıcıdan gelen ad da temizlenir: klasörün dışına çıkamaz.
    let path = rec.path.unwrap();
    assert_eq!(path.parent().unwrap(), d.join("in"));
    assert!(
        path.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("rapor.zip")
    );
    assert_eq!(std::fs::read(&path).unwrap(), body);
    // Onaylanmış indirme artık atılamaz.
    assert!(!m.drop_held(r.id).await);
    assert!(path.exists());
    assert_eq!(lab.requests().len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_download_leaves_nothing_behind() {
    let d = dir("ret");
    for rate in [0, 200_000] {
        // Biri onay beklerken bitmiş, öbürü hâlâ iniyor.
        let faults = Faults {
            rate,
            ..Default::default()
        };
        let lab = start(content(400_000), faults).await;
        let m = open(&d);
        let r = click(&m, &lab);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(m.drop_held(r.id).await);
        assert!(m.store().get(r.id).is_err());
        assert_eq!(files(&d), Vec::<String>::new());
        assert!(!m.release(r.id, None));
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_does_not_approve_the_file() {
    let d = dir("acilis");
    let lab = start(content(300_000), Faults::default()).await;
    let id = {
        let m = open(&d);
        let r = click(&m, &lab);
        until("gövde", || {
            m.live_bytes(r.id).is_some_and(|l| l.0 == 300_000)
        })
        .await;
        // Akış kapanıyor: süren indirme durdurulur, kayıt listede kalır.
        m.pause_all();
        m.wait_idle(Duration::from_secs(5)).await;
        r.id
    };
    // Kapanan yöneticinin süre sayacı hâlâ onu tutuyor: kilidi bırakmayan süreç gibi. Yeni
    // yönetici kopya veritabanıyla açılır.
    let e = dir("acilis2");
    std::fs::remove_dir_all(e.join("in")).unwrap();
    copy(&d, &e);
    let store = Arc::new(Store::open(&e.join("akis.db")).unwrap());
    let m = Manager::new(store, e.join("in")).unwrap();
    assert!(m.store().get(id).is_err(), "onaysız kayıt silinmeliydi");
    assert_eq!(files(&d), Vec::<String>::new());
    for x in [d, e] {
        let _ = std::fs::remove_dir_all(x);
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    // macOS'ta veritabanı klasörü yalnız sahibine açık olmalı.
    std::fs::set_permissions(to, std::fs::metadata(from).unwrap().permissions()).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.path().is_dir() {
            copy(&e.path(), &to.join(e.file_name()));
        } else if !e.file_name().to_string_lossy().ends_with(".lock") {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn replacing_an_old_file_waits_for_the_ordinary_path() {
    let d = dir("degistir");
    let lab = start(content(1000), Faults::default()).await;
    let m = open(&d);
    m.set_preferences(Preferences {
        duplicates: DuplicatePolicy::Replace,
        ..m.preferences()
    })
    .unwrap();
    let held = m.add(AddRequest {
        url: lab.url("a.zip"),
        hold: true,
        ..Default::default()
    });
    assert!(held.is_err());
    let _ = std::fs::remove_dir_all(&d);
}
