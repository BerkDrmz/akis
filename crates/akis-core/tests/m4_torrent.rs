use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use akis_core::manager::torrent::{
    IpBlocklist, MAX_TORRENT_BYTES, MIN_UPLOAD_LIMIT_KIB, OpenFilePool, TorrentAddOptions,
    TorrentSettings, TorrentState, build_magnet_uri, create_torrent, is_allowed_peer,
    is_allowed_tracker_url, parse_magnet, parse_torrent, validate_torrent_rel_path,
};
use akis_core::manager::torrent_rss::{
    MatchMode, RssItem, RssRule, matches_episode_filter, parse_episode, parse_rss_xml,
    rule_matches_item,
};
use akis_core::{Manager, Store};

#[test]
fn torrent_create_parse_magnet_recheck_and_k08_file_safety() {
    let tmp = std::env::temp_dir().join(format!("akis-m4-tor-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let src_dir = tmp.join("source/paket");
    let dl_dir = tmp.join("downloads");
    fs::create_dir_all(src_dir.join("alt")).unwrap();
    fs::create_dir_all(&dl_dir).unwrap();

    fs::write(src_dir.join("a.bin"), vec![0x41u8; 20_000]).unwrap();
    fs::write(src_dir.join("alt/b.txt"), b"Merhaba BitTorrent Akis!").unwrap();

    // K07: .torrent oluşturma ve geri ayrıştırma
    let (tor_bytes, meta) = create_torrent(
        &src_dir,
        &["https://tracker.example.org/announce".into()],
        Some(16 * 1024),
        false,
        Some("test yorumu"),
    )
    .unwrap();
    assert_eq!(meta.name, "paket");
    assert_eq!(meta.files.len(), 2);
    assert_eq!(meta.piece_length, 16 * 1024);
    assert!(meta.piece_count >= 2);
    assert_eq!(meta.comment.as_deref(), Some("test yorumu"));

    // Magnet URI oluşturma ve ayrıştırma (K01, K03)
    let mag_uri = build_magnet_uri(&meta.info_hash, &meta.name, &meta.trackers);
    let mag = parse_magnet(&mag_uri).unwrap();
    assert_eq!(mag.info_hash, meta.info_hash);
    assert_eq!(mag.name.as_deref(), Some("paket"));
    assert_eq!(mag.trackers.len(), 1);

    // Base32 magnet desteği
    let b32 = parse_magnet("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&dn=Demo").unwrap();
    assert_eq!(b32.info_hash.len(), 40);

    // K08: Var olan kullanıcı dosyasının üzerine ASLA yazılmaz + silerken yalnızca Akış'ın
    // oluşturdukları silinir.
    let existing_file = dl_dir.join("paket/a.bin");
    fs::create_dir_all(existing_file.parent().unwrap()).unwrap();
    fs::write(&existing_file, b"KULLANICININ-ONEMLI-DOSYASI").unwrap();

    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, dl_dir.clone()).unwrap();

    // use_existing_files = false iken çakışan a.bin benzersiz ada çevrilir; eski dosya korunur!
    let rec = mgr
        .add_torrent_bytes(
            &tor_bytes,
            TorrentAddOptions {
                save_dir: Some(dl_dir.clone()),
                no_outer_folder: false,
                use_existing_files: false,
                start_paused: true,
                sequential: true,
                selected_files: None,
            },
        )
        .unwrap();
    assert_ne!(rec.files[0].display_name, "a.bin");
    assert_eq!(
        fs::read(&existing_file).unwrap(),
        b"KULLANICININ-ONEMLI-DOSYASI"
    );

    // K03: Sıralı indirme önce ilk (0) ve son parçayı seçer!
    let order = rec.next_sequential_pieces(3);
    assert_eq!(order[0], 0);
    if rec.piece_count > 1 {
        assert_eq!(order[1], rec.piece_count - 1);
    }

    // K01: Sonradan dosya seçimi ve ad/uzantı ayrı yeniden adlandırma
    let updated = mgr.set_torrent_files(rec.id, &[1]).unwrap();
    assert!(!updated.files[0].selected);
    assert!(updated.files[1].selected);
    let renamed = mgr.rename_torrent_file(rec.id, 1, "notlar", "md").unwrap();
    assert_eq!(renamed.files[1].display_name, "notlar.md");

    // Akış yalnızca kendi yazdığı dosyayı sahiplenir ve silmede yalnız onu siler
    let written = mgr
        .write_torrent_file_safely(rec.id, 1, b"yeni-icerik")
        .unwrap();
    assert!(written.exists());
    let deleted = mgr.delete_torrent(rec.id, true).unwrap();
    assert_eq!(deleted, 1);
    assert!(!written.exists());
    assert_eq!(
        fs::read(&existing_file).unwrap(),
        b"KULLANICININ-ONEMLI-DOSYASI"
    );

    // K01 + K03: Var olan dosyaları kullan + gerçek SHA-1 yeniden denetleme!
    let rec2 = mgr
        .add_torrent_bytes(
            &tor_bytes,
            TorrentAddOptions {
                save_dir: Some(tmp.join("source")),
                use_existing_files: true,
                ..Default::default()
            },
        )
        .unwrap();
    let checked = mgr.recheck_torrent(rec2.id).unwrap();
    assert_eq!(checked.state, TorrentState::Done);
    assert!(checked.pieces_have.iter().all(|&h| h));
    assert_eq!(checked.downloaded_bytes, meta.total_size);
    // Var olan dosyalar owned_by_akis == false olduğundan silmede kullanıcı dosyasına dokunulmaz!
    assert_eq!(mgr.delete_torrent(rec2.id, true).unwrap(), 0);
    assert!(src_dir.join("a.bin").exists());

    // K08: OpenFilePool açık dosya bütçesini aşmaz
    let mut pool = OpenFilePool::new(1);
    pool.open_read(&src_dir.join("a.bin")).unwrap();
    pool.open_read(&src_dir.join("alt/b.txt")).unwrap();
    assert_eq!(pool.open_count(), 1);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn k05_k06_security_blocklist_ssrf_and_10mb_limit() {
    // K05: Gönderme sınırı en az 16 KB/s
    let cfg = TorrentSettings {
        global_upload_limit_kib: Some(4),
        ..Default::default()
    }
    .normalize();
    assert_eq!(cfg.global_upload_limit_kib, Some(MIN_UPLOAD_LIMIT_KIB));

    // K06: 10 MB üstü .torrent reddedilir
    let huge = vec![b'd'; MAX_TORRENT_BYTES + 1];
    assert!(parse_torrent(&huge).is_err());

    // K06: Güvensiz dosya adları reddedilir
    assert!(validate_torrent_rel_path(&["..".into(), "evil".into()]).is_err());
    assert!(validate_torrent_rel_path(&["bad\nname.txt".into()]).is_err());
    assert!(validate_torrent_rel_path(&["CON".into()]).is_err());

    // K06: IP Blocklist (P2P + CIDR) ve SSRF koruması
    let bl = IpBlocklist::parse(
        "# Yorum\nKötü Aralık:198.51.100.10-198.51.100.20\n203.0.113.0/24\n1.2.3.4\n",
    );
    assert!(bl.is_blocked(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 15))));
    assert!(bl.is_blocked(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 99))));
    assert!(bl.is_blocked(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4))));
    assert!(!bl.is_blocked(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));

    // Yerel / özel ağ eşleri LPD kapalıyken reddedilir
    assert!(!is_allowed_peer(
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        &bl,
        false
    ));
    assert!(!is_allowed_peer(
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 5)),
        &bl,
        false
    ));
    assert!(is_allowed_peer(
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 5)),
        &bl,
        true
    ));
    assert!(is_allowed_peer(
        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
        &bl,
        false
    ));
    assert!(!is_allowed_peer(
        IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)),
        &bl,
        false
    ));

    // Yerel tracker SSRF reddedilir
    assert!(!is_allowed_tracker_url("http://127.0.0.1:6969/announce"));
    assert!(!is_allowed_tracker_url("http://192.168.0.1/announce"));
    assert!(!is_allowed_tracker_url("http://localhost/announce"));
    assert!(is_allowed_tracker_url(
        "udp://tracker.opentrackr.org:1337/announce"
    ));
}

#[test]
fn k04_rss_episodes_wildcard_regex_and_dedupe() {
    assert_eq!(parse_episode("Belgesel.S01E05.1080p"), Some((1, 5)));
    assert_eq!(parse_episode("Dizi 2x07 WEB-DL"), Some((2, 7)));
    assert!(matches_episode_filter((1, 6), "1x5-8"));
    assert!(!matches_episode_filter((1, 9), "1x5-8"));
    assert!(matches_episode_filter((1, 5), "S01E05"));
    assert!(matches_episode_filter((1, 10), "S01E05-E12"));

    let xml = r#"
        <rss><channel>
            <item><title>Uzay.S01E05.1080p</title><link>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567</link></item>
            <item><title>Uzay.S01E05.CAM</title><link>magnet:?xt=urn:btih:1111111111111111111111111111111111111111</link></item>
            <item><title>Uzay.S01E05.720p</title><link>magnet:?xt=urn:btih:2222222222222222222222222222222222222222</link></item>
            <item><title>Uzay.S01E09.1080p</title><link>magnet:?xt=urn:btih:3333333333333333333333333333333333333333</link></item>
        </channel></rss>
    "#;
    let items = parse_rss_xml(xml);
    assert_eq!(items.len(), 4);

    let mut rule = RssRule {
        id: "r1".into(),
        name: "Uzay".into(),
        enabled: true,
        include: "Uzay*".into(),
        exclude: "*CAM*".into(),
        mode: MatchMode::Wildcard,
        episode_filter: Some("1x5-8".into()),
        dedupe_episodes: true,
        save_dir: None,
        add_paused: false,
        feed_ids: Vec::new(),
        seen_keys: Vec::new(),
    };

    // İlk S01E05 (1080p) eşleşir; CAM hariç tutulur; ikinci S01E05 (720p) tekilleştirmeden atlanır; S01E09 aralık dışı!
    let k0 = rule_matches_item(&rule, &items[0]).unwrap();
    assert_eq!(k0, "S01E05");
    rule.seen_keys.push(k0);
    assert!(rule_matches_item(&rule, &items[1]).is_none()); // CAM excluded
    assert!(rule_matches_item(&rule, &items[2]).is_none()); // S01E05 already seen!
    assert!(rule_matches_item(&rule, &items[3]).is_none()); // S01E09 out of 1x5-8

    // Regex kipi sınaması
    let rx_rule = RssRule {
        mode: MatchMode::Regex,
        include: r"^uzay\.s01e\d+".into(),
        exclude: r"cam|ts".into(),
        episode_filter: None,
        seen_keys: Vec::new(),
        ..rule
    };
    assert!(rule_matches_item(&rx_rule, &items[0]).is_some());
    assert!(rule_matches_item(&rx_rule, &items[1]).is_none());
    let other = RssItem {
        title: "Baska.S01E01".into(),
        link: "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        guid: "g".into(),
    };
    assert!(rule_matches_item(&rx_rule, &other).is_none());
}
