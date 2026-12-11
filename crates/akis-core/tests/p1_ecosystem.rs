//! §13 #24 (macOS Finder etiketleri + Quick Look + akis://), #25 (Windows Jump List),
//! #26 (Linux Flatpak/Wayland/D-Bus) testleri.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::ecosystem::{
    DeepLinkAction, FinderTagColor, apply_origin_with_referrer, build_windows_zone_identifier,
    decode_finder_tags_plist, detect_linux_sandbox, encode_finder_tags_plist,
    linux_dbus_introspection_xml, parse_deep_link, read_macos_finder_tags, sanitize_origin_url,
    set_macos_finder_tags, windows_jump_list_tasks,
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
    let act =
        parse_deep_link("akis://add?url=https%3A%2F%2Fexample.com%2Fa.zip&queue=1&name=a.zip")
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

#[test]
fn p0_origin_tags_referer_sanitization_zone_identifier_and_macos_where_froms() {
    // 1. Kimlik bilgisi, sorgu parametresi ve CRLF enjeksiyonu ayıklanır.
    assert_eq!(
        sanitize_origin_url("https://alice:secret@cdn.example.com/pkg/app.dmg?token=xyz#top"),
        Some("https://cdn.example.com/pkg/app.dmg".into())
    );
    assert_eq!(
        sanitize_origin_url("https://example.com/a\r\nZoneId=0"),
        None
    );
    assert_eq!(sanitize_origin_url("javascript:alert(1)"), None);

    // 2. Windows Zone.Identifier ADS biçimi (ZoneId=3 + ReferrerUrl + HostUrl).
    let zone = build_windows_zone_identifier(
        Some("https://u:p@files.example.org/release.zip?sig=1"),
        Some("https://example.org/downloads?page=2#latest"),
    );
    assert!(zone.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n"));
    assert!(zone.contains("ReferrerUrl=https://example.org/downloads\r\n"));
    assert!(zone.contains("HostUrl=https://files.example.org/release.zip\r\n"));
    assert!(!zone.contains("sig="));
    assert!(!zone.contains("u:p"));

    // 3. Canlı dosya üstverisi: macOS'ta kMDItemWhereFroms ikili plist'i plutil ile doğrulanır!
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fpath = std::env::temp_dir().join(format!("akis-origin-ref-{n}.bin"));
    fs::write(&fpath, b"payload").unwrap();
    apply_origin_with_referrer(
        &fpath,
        Some("https://dl.example.com/tool.tar.gz?token=abc"),
        Some("https://example.com/releases/v1?utm=1"),
    )
    .unwrap();

    #[cfg(target_os = "macos")]
    {
        use akis_core::manager::ecosystem::read_macos_where_froms_raw;
        use std::io::Write as _;
        use std::process::{Command, Stdio};

        let raw = read_macos_where_froms_raw(&fpath).unwrap();
        assert!(raw.starts_with(b"bplist00"), "ikili plist bekleniyordu");
        let mut child = Command::new("/usr/bin/plutil")
            .args(["-convert", "xml1", "-o", "-", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&raw).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let xml = String::from_utf8(out.stdout).unwrap();
        assert!(xml.contains("<string>https://dl.example.com/tool.tar.gz</string>"));
        assert!(xml.contains("<string>https://example.com/releases/v1</string>"));
        assert!(!xml.contains("token=abc"));
        assert!(!xml.contains("utm=1"));
    }

    let _ = fs::remove_file(&fpath);
}
