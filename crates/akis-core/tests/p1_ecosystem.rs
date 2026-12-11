//! §13 #24 (macOS Finder etiketleri + Quick Look + akis://), #25 (Windows Jump List),
//! #26 (Linux Flatpak/Wayland/D-Bus) testleri.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::ecosystem::{
    DeepLinkAction, FinderTagColor, decode_finder_tags_plist, detect_linux_sandbox,
    encode_finder_tags_plist, linux_dbus_introspection_xml, parse_deep_link,
    read_macos_finder_tags, set_macos_finder_tags, windows_jump_list_tasks,
};

#[test]
fn p1_ecosystem_finder_tags_deeplink_jumplist_and_dbus() {
    // 1. Finder etiket plist kodlama/çözümleme + macOS üzerinde canlı xattr yaz/oku!
    let plist = encode_finder_tags_plist(&[
        ("Akış", FinderTagColor::Blue),
        ("Doğrulandı", FinderTagColor::Green),
    ]);
    let decoded = decode_finder_tags_plist(&plist);
    assert_eq!(decoded, vec!["Akış", "Doğrulandı"]);

    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fpath = std::env::temp_dir().join(format!("akis-finder-tag-{n}.bin"));
    fs::write(&fpath, b"test").unwrap();
    set_macos_finder_tags(
        &fpath,
        &[
            ("Akış", FinderTagColor::Blue),
            ("Arşiv", FinderTagColor::Purple),
        ],
    )
    .unwrap();
    #[cfg(target_os = "macos")]
    {
        let read_back = read_macos_finder_tags(&fpath).unwrap();
        assert_eq!(read_back, vec!["Akış", "Arşiv"]);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = read_macos_finder_tags(&fpath).unwrap();
    }
    let _ = fs::remove_file(&fpath);

    // 2. `akis://` derin bağlantı ayrıştırıcı (macOS Share / Shortcuts / Services & XDG).
    let act = parse_deep_link("akis://add?url=https%3A%2F%2Fexample.com%2Fa.zip&queue=1&name=a.zip")
        .unwrap();
    assert_eq!(
        act,
        DeepLinkAction::AddUrl {
            url: "https://example.com/a.zip".into(),
            name: Some("a.zip".into()),
            queue: true,
            category: None,
        }
    );
    let pair = parse_deep_link("akis://pair?host=192.168.1.10&port=8463&code=123456").unwrap();
    assert_eq!(
        pair,
        DeepLinkAction::Pair {
            host: "192.168.1.10".into(),
            port: 8463,
            code: "123456".into(),
        }
    );
    assert!(parse_deep_link("https://example.com").is_err());

    // 3. Windows Jump List ve Linux D-Bus / sandbox şemaları.
    let tasks = windows_jump_list_tasks();
    assert!(tasks.len() >= 4);
    assert!(tasks.iter().any(|t| t.id == "add"));

    let _sb = detect_linux_sandbox();
    let xml = linux_dbus_introspection_xml();
    assert!(xml.contains("com.akis.DownloadManager"));
    assert!(xml.contains("DownloadFinished"));
}
