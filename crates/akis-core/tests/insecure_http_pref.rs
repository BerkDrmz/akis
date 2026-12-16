//! Şifresiz HTTP izni bir tercih (uçtan uca deneme 2026-12-16): masaüstünde açılacak yer yoktu,
//! ileti "ayarlardan açılabilir" diyordu. Varsayılan kapalı; tercih kalıcı; CLI'ın `--allow-http`
//! ile ve testlerin elle açtığı izin başka bir tercih kaydedilince ezilmez.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::{DownloadSettings, Manager, ManagerError, Preferences, Store};
use akis_lab::{Faults, content, start};

struct TempDir(std::path::PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("akis-httppref-{tag}-{}", std::process::id()));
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

#[tokio::test(flavor = "multi_thread")]
async fn plain_http_is_off_by_default_and_the_preference_turns_it_on() {
    let lab = start(content(10_000), Faults::default()).await;
    let dir = TempDir::new("pref");
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Manager::new(store.clone(), dir.0.clone()).unwrap();
    assert!(!m.preferences().allow_insecure_http, "varsayılan kapalı");

    let err = m
        .inspect(&lab.url("a.bin"), DownloadSettings::default(), None)
        .await
        .unwrap_err();
    match err {
        ManagerError::Refused(msg) => {
            assert!(
                msg.contains("Bağlantılar ve site kuralları"),
                "ayarın yeri söylenmeli: {msg}"
            )
        }
        e => panic!("ret beklendi: {e:?}"),
    }

    m.set_preferences(Preferences {
        allow_insecure_http: true,
        ..m.preferences()
    })
    .unwrap();
    let ins = m
        .inspect(&lab.url("a.bin"), DownloadSettings::default(), None)
        .await
        .expect("tercih açıkken HTTP geçmeli");
    assert_eq!(ins.info.size, Some(10_000));

    // Tercih kalıcı: aynı veritabanıyla açılan yönetici izinli başlar.
    drop(m);
    let m2 = Manager::new(store, dir.0.clone()).unwrap();
    assert!(m2.allow_insecure_http.load(Ordering::Relaxed));

    // Kapatınca yine reddeder.
    m2.set_preferences(Preferences {
        allow_insecure_http: false,
        ..m2.preferences()
    })
    .unwrap();
    assert!(!m2.allow_insecure_http.load(Ordering::Relaxed));
}

#[test]
fn saving_other_preferences_keeps_a_cli_or_test_override() {
    let dir = TempDir::new("override");
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.0.clone()).unwrap();
    // `akis --allow-http` ve testler izni doğrudan açar.
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m.set_preferences(Preferences {
        connections: 3,
        ..m.preferences()
    })
    .unwrap();
    assert!(
        m.allow_insecure_http.load(Ordering::Relaxed),
        "başka tercih kaydedilince izin kapanmamalı"
    );
}
