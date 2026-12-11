//! §13 #32: Cihazlar arası uçtan uca şifreli ayar eşitleme testleri.

use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::metered::{MeteredConfig, MeteredPolicy};
use akis_core::manager::pipeline::{PipelineAction, PipelineCondition, PipelineRule};
use akis_core::manager::priority::TimeBandProfile;
use akis_core::{Manager, SiteRule, Store};

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-p2-sync-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn encrypted_sync_roundtrip_zero_secrets_and_conflict_guard() {
    let root = tmp_dir("roundtrip");
    let sync_file = root.join("icloud-folder/akis.akis-sync");

    // 1. Cihaz A: tercih, site kuralı (gizli başlık dahil), ölçülü ağ, öncelik profili ve onaylı betik kuralı.
    let a = Manager::new(Arc::new(Store::in_memory().unwrap()), root.join("a")).unwrap();
    let mut prefs = a.preferences();
    prefs.connections = 12;
    prefs.watch_clipboard = true; // İçe aktarmada güvenlik gereği kapalı kalmalı.
    a.set_preferences(prefs).unwrap();

    a.set_site_rules(vec![SiteRule {
        site: "cdn.ornek.test".into(),
        connections: Some(6),
        headers: vec![
            ("X-Public".into(), "merhaba".into()),
            (
                "Authorization".into(),
                "Bearer super-secret-token-xyz".into(),
            ),
        ],
        ..Default::default()
    }])
    .unwrap();

    a.set_metered_config(MeteredConfig {
        policy: MeteredPolicy::SmallFilesOnly { max_mb: 42 },
        skip_helper_updates: true,
        manual_override: Some(true),
    })
    .unwrap();

    a.set_priority_profiles(vec![TimeBandProfile {
        name: "Gece".into(),
        start_hour: 23,
        end_hour: 7,
        max_active_downloads: 6,
        background_weight: 2,
    }])
    .unwrap();

    a.set_pipeline_rules(vec![PipelineRule {
        id: "r1".into(),
        name: "Betik kuralı".into(),
        enabled: true,
        condition: PipelineCondition {
            host: Some("cdn.ornek.test".into()),
            ..Default::default()
        },
        actions: vec![PipelineAction::RunScript {
            program: "/bin/echo".into(),
            args: vec!["{path}".into()],
            approved: true,
            timeout_secs: 10,
        }],
    }])
    .unwrap();

    let exported = a
        .export_encrypted_sync(&sync_file, "cok-guclu-parola-2026")
        .unwrap();
    assert_eq!(exported.version, 1);
    assert_eq!(exported.pipeline_rules, 1);
    assert_eq!(exported.priority_profiles, 1);
    assert!(sync_file.is_file());

    // Dosya şifreli olmalı: düz metin anahtar/değer veya gizli jeton sızmamalı!
    let raw = fs::read(&sync_file).unwrap();
    let raw_str = String::from_utf8_lossy(&raw);
    assert!(&raw[..9] == b"AKISSYNC\x01");
    assert!(!raw_str.contains("cdn.ornek.test"));
    assert!(!raw_str.contains("super-secret-token-xyz"));
    assert!(!raw_str.contains("X-Public"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&sync_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "Eşitleme dosyası 0600 izniyle yazılmalı");
    }

    // 2. Cihaz B: yanlış parola reddedilir.
    let b = Manager::new(Arc::new(Store::in_memory().unwrap()), root.join("b")).unwrap();
    assert!(
        b.inspect_encrypted_sync(&sync_file, "yanlis-parola-123")
            .is_err()
    );
    assert!(
        b.import_encrypted_sync(&sync_file, "yanlis-parola-123", false)
            .is_err()
    );

    // Önizleme başarılı olmalı.
    let preview = b
        .inspect_encrypted_sync(&sync_file, "cok-guclu-parola-2026")
        .unwrap();
    assert_eq!(preview.device_id, exported.device_id);
    assert_eq!(preview.pipeline_rules, 1);

    // 3. Cihaz B: gerçek içe aktarma.
    let imported = b
        .import_encrypted_sync(&sync_file, "cok-guclu-parola-2026", false)
        .unwrap();
    assert_eq!(b.preferences().connections, 12);
    // Gizlilik kuralı: watch_clipboard dosyadan kendiliğinden açılamaz.
    assert!(!b.preferences().watch_clipboard);
    // Gizli başlık dışarıda kaldı, açık başlık taşındı.
    let rules = b.site_rules();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].site, "cdn.ornek.test");
    assert_eq!(rules[0].headers.len(), 1);
    assert_eq!(rules[0].headers[0].0, "X-Public");
    // Ölçülü ağ ve öncelik profilleri geri geldi.
    assert_eq!(
        b.metered_config().policy,
        MeteredPolicy::SmallFilesOnly { max_mb: 42 }
    );
    assert_eq!(b.priority_profiles().len(), 1);
    // Güvenlik kuralı: betik kuralı geldi ama `approved` false'a sıfırlandı!
    let p_rules = b.pipeline_rules();
    assert_eq!(p_rules.len(), 1);
    match &p_rules[0].actions[0] {
        PipelineAction::RunScript { approved, .. } => assert!(!*approved),
        other => panic!("RunScript bekleniyordu: {other:?}"),
    }
    assert!(imported.notes.iter().any(|n| n.contains("betik kuralının")));

    // 4. Aynı eski dosyanın `force = false` ile tekrar uygulanması çakışma korumasıyla reddedilir.
    assert!(
        b.import_encrypted_sync(&sync_file, "cok-guclu-parola-2026", false)
            .is_err()
    );
    // `force = true` ile bilinçli olarak uygulanabilir.
    assert!(
        b.import_encrypted_sync(&sync_file, "cok-guclu-parola-2026", true)
            .is_ok()
    );

    let _ = fs::remove_dir_all(&root);
}
