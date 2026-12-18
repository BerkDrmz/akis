//! Sadeleştirme Aşama 5: "Gelişmiş özellikleri göster" bir tercih. Varsayılan kapalı, kalıcı;
//! alanı olmayan eski tercih kayıtları kapalı okunur.

use std::sync::Arc;

use akis_core::{Manager, Preferences, Store};

struct TempDir(std::path::PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("akis-advpref-{tag}-{}", std::process::id()));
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

#[test]
fn advanced_features_are_hidden_by_default() {
    assert!(!Preferences::default().show_advanced);
    // Bu alan eklenmeden önce kaydedilmiş tercihler.
    let old: Preferences = serde_json::from_str(r#"{"connections":4,"file_info":false}"#).unwrap();
    assert!(!old.show_advanced);
    assert!(!old.file_info, "öteki alanlar yerinde okunur");
}

#[test]
fn the_choice_persists() {
    let dir = TempDir::new("persist");
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Manager::new(store.clone(), dir.0.clone()).unwrap();
    assert!(!m.preferences().show_advanced);
    m.set_preferences(Preferences {
        show_advanced: true,
        ..m.preferences()
    })
    .unwrap();
    drop(m);

    let again = Manager::new(store, dir.0.clone()).unwrap();
    assert!(
        again.preferences().show_advanced,
        "yeniden açılınca da açık"
    );
}
