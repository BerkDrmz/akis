use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::{AddRequest, Manager, Preferences, Store};

fn fresh_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-m2-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn remember_category_folder_updates_category_and_reuses_it() {
    let root = fresh_dir("f02");
    let db = root.join("akis.db");
    let default_dir = root.join("default");
    let custom_video = root.join("movies");
    std::fs::create_dir_all(&default_dir).unwrap();
    std::fs::create_dir_all(&custom_video).unwrap();

    let store = Arc::new(Store::open(&db).unwrap());
    let mgr = Manager::new(store, default_dir.clone()).unwrap();

    // Varsayılan kapalı: özel klasör seçmek kategoriyi değiştirmez.
    mgr.add(AddRequest {
        url: "https://example.invalid/a.mp4".into(),
        dir: Some(custom_video.clone()),
        queue: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        mgr.categories()
            .into_iter()
            .find(|c| c.id == "video")
            .unwrap()
            .dir,
        None
    );

    // F02 açılınca seçilen klasör kategorinin yeni klasörü olur.
    mgr.set_preferences(Preferences {
        category_folders: true,
        remember_category_folder: true,
        ..mgr.preferences()
    })
    .unwrap();
    mgr.add(AddRequest {
        url: "https://example.invalid/b.mp4".into(),
        dir: Some(custom_video.clone()),
        queue: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        mgr.categories()
            .into_iter()
            .find(|c| c.id == "video")
            .unwrap()
            .dir
            .as_ref(),
        Some(&custom_video)
    );

    // Sonraki video indirmesi klasör verilmeden doğrudan yeni kategori klasörüne gider.
    let next = mgr
        .add(AddRequest {
            url: "https://example.invalid/c.mp4".into(),
            queue: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(next.dir, custom_video);

    let _ = std::fs::remove_dir_all(&root);
}
