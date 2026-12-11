//! §13 #15 (ölçülü bağlantı farkındalığı), #23 (HLS indirilirken önizleme & yalnız altyazı),
//! ve #30 (aria2, JDownloader .crawljob, Motrix JSON, tarayıcı geçmişi içe aktarımı) testleri.

use akis_core::manager::importers::{ImportSourceKind, import_from_manager_text};
use akis_core::manager::metered::{
    MeteredConfig, MeteredDecision, MeteredPolicy, detect_metered_connection,
    evaluate_metered_download, should_skip_helper_update,
};
use akis_core::manager::streams::preview_hls_segments;
use akis_core::manager::video::write_subtitles_only_srt;

#[test]
fn p1_metered_network_policies_and_helper_skip() {
    let cfg = MeteredConfig {
        policy: MeteredPolicy::SmallFilesOnly { max_mb: 25 },
        skip_helper_updates: true,
        manual_override: Some(true),
    };
    let status = detect_metered_connection(&cfg);
    assert!(status.is_metered);
    assert!(should_skip_helper_update(&status, &cfg));
    assert_eq!(
        evaluate_metered_download(&status, &cfg, Some(10 * 1024 * 1024)),
        MeteredDecision::Allow
    );
    assert_eq!(
        evaluate_metered_download(&status, &cfg, Some(60 * 1024 * 1024)),
        MeteredDecision::BlockTooLargeForMetered
    );

    let pause_cfg = MeteredConfig {
        policy: MeteredPolicy::PauseAll,
        ..cfg.clone()
    };
    assert_eq!(
        evaluate_metered_download(&status, &pause_cfg, Some(1024)),
        MeteredDecision::PauseDueToMetered
    );

    let unmetered_cfg = MeteredConfig {
        manual_override: Some(false),
        ..pause_cfg
    };
    let unmetered = detect_metered_connection(&unmetered_cfg);
    assert!(!unmetered.is_metered);
    assert!(!should_skip_helper_update(&unmetered, &unmetered_cfg));
    assert_eq!(
        evaluate_metered_download(&unmetered, &unmetered_cfg, None),
        MeteredDecision::Allow
    );
}

#[test]
fn p1_hls_preview_while_downloading_and_subtitles_only_srt() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("akis-p1-media-{stamp}"));
    let out_ts = tmp.join("film.ts");
    let seg_dir = out_ts.with_extension("akis.segs");
    std::fs::create_dir_all(&seg_dir).unwrap();

    // Parça 1, 2 indi; 3 henüz inmedi; 4 indi → önizleme yalnızca kesintisiz 1+2'yi birleştirmeli!
    std::fs::write(seg_dir.join("00000001.seg"), b"PARCA1-").unwrap();
    std::fs::write(seg_dir.join("00000002.seg"), b"PARCA2").unwrap();
    std::fs::write(seg_dir.join("00000004.seg"), b"-ATLANMALI").unwrap();

    let preview_file = tmp.join("onizleme.ts");
    let n = preview_hls_segments(&out_ts, &preview_file).unwrap();
    assert_eq!(n, 13);
    assert_eq!(std::fs::read(&preview_file).unwrap(), b"PARCA1-PARCA2");

    // Yalnızca altyazı VTT → SRT
    let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.500\nMerhaba Akış\n";
    let written = write_subtitles_only_srt("Belgesel", &[("tr", vtt)], &tmp).unwrap();
    assert_eq!(written.len(), 1);
    let srt = std::fs::read_to_string(&written[0]).unwrap();
    assert!(srt.contains("00:00:01,000 --> 00:00:03,500"));
    assert!(srt.contains("Merhaba Akış"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn p1_importers_parse_aria2_jdownloader_motrix_and_browser_history() {
    // 1. aria2 session
    let aria2 = "\
# aria2 session
https://cdn.example.org/ubuntu.iso\thttps://mirror.example.org/ubuntu.iso
  dir=/data/isos
  out=ubuntu-24.04.iso
  referer=https://ubuntu.com/
  header=X-Test: ok
";
    let b1 = import_from_manager_text("aria2.session", aria2).unwrap();
    assert_eq!(b1.source, ImportSourceKind::Aria2Session);
    assert_eq!(b1.tasks.len(), 1);
    assert_eq!(b1.tasks[0].name.as_deref(), Some("ubuntu-24.04.iso"));
    assert_eq!(b1.tasks[0].dir.as_deref(), Some("/data/isos"));
    assert_eq!(b1.tasks[0].headers.len(), 2);

    // 2. JDownloader .crawljob
    let jd = "\
text=https://files.example.org/pack.part1.rar https://files.example.org/pack.part2.rar
packageName=Oyun Arşivi
downloadFolder=/tmp/oyun
extractPasswords=[\"sifre1\", \"sifre2\"]
";
    let b2 = import_from_manager_text("paket.crawljob", jd).unwrap();
    assert_eq!(b2.source, ImportSourceKind::JDownloaderCrawljob);
    assert_eq!(b2.tasks.len(), 2);
    assert_eq!(b2.tasks[0].package.as_deref(), Some("Oyun Arşivi"));
    assert_eq!(b2.tasks[0].archive_passwords, vec!["sifre1", "sifre2"]);

    // 3. Motrix JSON
    let motrix =
        r#"{"tasks":[{"uris":["https://motrix.example/a.zip"],"dir":"/dl","out":"a.zip"}]}"#;
    let b3 = import_from_manager_text("motrix.json", motrix).unwrap();
    assert_eq!(b3.source, ImportSourceKind::MotrixJson);
    assert_eq!(b3.tasks.len(), 1);
    assert_eq!(b3.tasks[0].name.as_deref(), Some("a.zip"));

    // 4. Tarayıcı indirme geçmişi JSON
    let browser = r#"[{"url":"https://dl.example/report.pdf","target_path":"/Users/x/Downloads/report.pdf","tab_url":"https://portal.example"}]"#;
    let b4 = import_from_manager_text("history.json", browser).unwrap();
    assert_eq!(b4.source, ImportSourceKind::BrowserHistory);
    assert_eq!(b4.tasks.len(), 1);
    assert_eq!(b4.tasks[0].name.as_deref(), Some("report.pdf"));
}
