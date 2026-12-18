//! #29: içe aktarıcı ve işlem hattı eklentileri (site çözücü dışındaki türler). Eklentiler
//! imzalı paketle kurulur, sanal alanda çalışır; dosyaya ve ağa erişimleri yoktur.

use std::sync::Arc;

use akis_core::manager::pipeline::{PipelineAction, PipelineCondition, PipelineRule};
use akis_core::manager::plugins::{
    PluginKind, PluginManifest, example_lowercase_pipeline_wasm, example_semicolon_importer_wasm,
    generate_signing_key, sign_plugin_bundle, signing_key_public_hex,
};
use akis_core::{DownloadSettings, Manager, Record, Status, Store};

fn tmp(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("akis-p29-{tag}-"))
        .tempdir()
        .unwrap()
}

fn manifest(id: &str, kind: PluginKind, entry: &str, extensions: &[&str]) -> PluginManifest {
    PluginManifest {
        id: id.into(),
        name: id.into(),
        version: "1.0.0".into(),
        kind,
        capabilities: Vec::new(),
        wasm_sha256: String::new(),
        entry_export: entry.into(),
        description: String::new(),
        extensions: extensions.iter().map(|e| e.to_string()).collect(),
    }
}

fn bundle(m: PluginManifest, wasm: &[u8], key: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&sign_plugin_bundle(m, wasm, key).unwrap()).unwrap()
}

/// Güvenilen anahtarla yönetici.
fn setup(dir: &std::path::Path) -> (Arc<Manager>, Vec<u8>) {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    let key = generate_signing_key().unwrap();
    m.trust_plugin_key(&signing_key_public_hex(&key).unwrap(), "test")
        .unwrap();
    (m, key)
}

#[test]
fn importer_plugin_reads_its_own_list_format() {
    let d = tmp("import");
    let (m, key) = setup(d.path());
    let list = d.path().join("liste.semi");
    std::fs::write(
        &list,
        "https://a.example/bir.bin;https://b.example/iki.iso;javascript:alert(1)",
    )
    .unwrap();
    let urls = |l: &akis_core::ImportedList| -> Vec<String> {
        l.entries.iter().map(|e| e.url.clone()).collect()
    };

    // Eklentisiz: yerleşik okuyucu noktalı virgülü ayırmaz.
    let before = m.read_list_file(&list).unwrap();
    assert_ne!(
        urls(&before),
        ["https://a.example/bir.bin", "https://b.example/iki.iso"]
    );

    m.install_plugin_bundle(&bundle(
        manifest("liste.semi", PluginKind::Importer, "import_list", &["semi"]),
        &example_semicolon_importer_wasm(),
        &key,
    ))
    .expect("kurulum");
    assert_eq!(m.importer_extensions(), ["semi"]);
    let got = m.read_list_file(&list).unwrap();
    // Eklentinin çıktısı da ayıklanır: desteklenmeyen şema listeye girmez.
    assert_eq!(
        urls(&got),
        ["https://a.example/bir.bin", "https://b.example/iki.iso"]
    );

    // Başka uzantı eklentiye gitmez.
    let txt = d.path().join("liste.txt");
    std::fs::write(&txt, "https://c.example/uc.zip").unwrap();
    assert_eq!(
        urls(&m.read_list_file(&txt).unwrap()),
        ["https://c.example/uc.zip"]
    );

    // Kapalı eklenti ya da artık güvenilmeyen imzacı: yerleşik okuyucu.
    m.set_plugin_enabled("liste.semi", false).unwrap();
    assert_eq!(urls(&m.read_list_file(&list).unwrap()), urls(&before));
    assert!(m.importer_extensions().is_empty());
    m.set_plugin_enabled("liste.semi", true).unwrap();
    m.untrust_plugin_key(&signing_key_public_hex(&key).unwrap())
        .unwrap();
    assert_eq!(urls(&m.read_list_file(&list).unwrap()), urls(&before));
}

#[test]
fn only_runnable_plugin_kinds_install() {
    let d = tmp("kinds");
    let (m, key) = setup(d.path());
    let wasm = example_semicolon_importer_wasm();
    // Uzantı bildirmeyen içe aktarıcı.
    let e = m
        .install_plugin_bundle(&bundle(
            manifest("uzantisiz", PluginKind::Importer, "import_list", &[]),
            &wasm,
            &key,
        ))
        .unwrap_err();
    assert!(e.to_string().contains("uzantı"), "{e}");
    // Bildirim eklentisi ağa erişemez: desteklenmez.
    let e = m
        .install_plugin_bundle(&bundle(
            manifest("bildirim", PluginKind::NotifyChannel, "import_list", &[]),
            &wasm,
            &key,
        ))
        .unwrap_err();
    assert!(e.to_string().contains("bildirim"), "{e}");
    // Geçersiz uzantı biçimi paket hazırlanırken reddedilir.
    for bad in [".csv", "CSV", "a/b", ""] {
        let r = sign_plugin_bundle(
            manifest("kotu", PluginKind::Importer, "import_list", &[bad]),
            &wasm,
            &key,
        );
        assert!(r.is_err(), "{bad:?} kabul edildi");
    }
    assert!(m.installed_plugins().is_empty());
}

fn record(dir: &std::path::Path, path: std::path::PathBuf) -> Record {
    Record {
        id: 7,
        url: "https://ornek.com/indir/Rapor.PDF".into(),
        dir: dir.to_path_buf(),
        name: Some("Rapor.PDF".into()),
        status: Status::Done,
        size: Some(4),
        downloaded: 4,
        connections: 1,
        expected_sha256: None,
        sha256: None,
        path: Some(path),
        error: None,
        error_code: None,
        created_at: 1_700_000_000_000,
        updated_at: 1_700_000_010_000,
        finished_at: Some(1_700_000_010_000),
        settings: DownloadSettings::default(),
        needs_link: false,
        queue_id: Some(1),
        queue_pos: Some(0),
        category: None,
        note: None,
        missing: false,
        checks: Vec::new(),
        pending_name: None,
        replaces: None,
        started_at: Some(1_700_000_000_000),
        active_ms: 10_000,
    }
}

#[tokio::test]
async fn pipeline_plugin_renames_in_place() {
    let d = tmp("pipe");
    let (m, key) = setup(d.path());
    m.install_plugin_bundle(&bundle(
        manifest("ad.kucult", PluginKind::PipelineStep, "rename", &[]),
        &example_lowercase_pipeline_wasm(),
        &key,
    ))
    .expect("kurulum");
    m.set_pipeline_rules(vec![PipelineRule {
        id: "r1".into(),
        name: "Adı küçült".into(),
        enabled: true,
        condition: PipelineCondition::default(),
        actions: vec![PipelineAction::Plugin {
            id: "ad.kucult".into(),
        }],
    }])
    .unwrap();

    let names = || -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        v.sort();
        v
    };
    let src = d.path().join("Rapor.PDF");
    std::fs::write(&src, b"veri").unwrap();
    let rec = record(d.path(), src.clone());

    let dry = m.run_pipeline_for_record(&rec, true, None).await;
    assert!(dry[0].steps[0].ok, "{:?}", dry[0].steps[0]);
    assert!(dry[0].steps[0].detail.contains("rapor.pdf"));
    assert_eq!(names(), ["Rapor.PDF"], "deneme kipinde dosyaya dokunulmaz");

    // Yalnızca harf büyüklüğü değişen ad (büyük/küçük harf ayırmayan dosya sisteminde de).
    let live = m.run_pipeline_for_record(&rec, false, None).await;
    assert!(live[0].steps[0].ok, "{:?}", live[0].steps[0]);
    assert_eq!(names(), ["rapor.pdf"]);
    assert_eq!(std::fs::read(d.path().join("rapor.pdf")).unwrap(), b"veri");

    // Hedef adda başka bir dosya varsa üzerine yazılmaz, numaralı ad seçilir. Noktalı virgülü
    // satır sonuna çeviren eklenti burada ad değiştirici olarak kullanılıyor: `x;y.bin` →
    // `x\ny.bin` → güvenli ad `x_y.bin`.
    m.install_plugin_bundle(&bundle(
        manifest("ad.ayir", PluginKind::PipelineStep, "import_list", &[]),
        &example_semicolon_importer_wasm(),
        &key,
    ))
    .expect("kurulum");
    m.set_pipeline_rules(vec![PipelineRule {
        id: "r3".into(),
        name: "Ayır".into(),
        enabled: true,
        condition: PipelineCondition::default(),
        actions: vec![PipelineAction::Plugin {
            id: "ad.ayir".into(),
        }],
    }])
    .unwrap();
    let alt = d.path().join("ALT");
    std::fs::create_dir_all(&alt).unwrap();
    let src2 = alt.join("x;y.bin");
    std::fs::write(&src2, b"yeni").unwrap();
    std::fs::write(alt.join("x_y.bin"), b"eski").unwrap();
    let live = m
        .run_pipeline_for_record(&record(&alt, src2.clone()), false, None)
        .await;
    assert!(live[0].steps[0].ok, "{:?}", live[0].steps[0]);
    assert!(!src2.exists());
    assert_eq!(std::fs::read(alt.join("x_y.bin")).unwrap(), b"eski");
    let others: Vec<String> = std::fs::read_dir(&alt)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n != "x_y.bin")
        .collect();
    assert_eq!(others.len(), 1, "{others:?}");
    assert!(others[0].starts_with("x_y"), "{others:?}");
    assert_eq!(std::fs::read(alt.join(&others[0])).unwrap(), b"yeni");

    // Kurulu olmayan eklenti: adım başarısız, dosyaya dokunulmaz.
    let other = d.path().join("Belge.TXT");
    std::fs::write(&other, b"x").unwrap();
    m.set_pipeline_rules(vec![PipelineRule {
        id: "r2".into(),
        name: "Yok".into(),
        enabled: true,
        condition: PipelineCondition::default(),
        actions: vec![PipelineAction::Plugin { id: "yok".into() }],
    }])
    .unwrap();
    let r = m
        .run_pipeline_for_record(&record(d.path(), other.clone()), false, None)
        .await;
    assert!(!r[0].steps[0].ok);
    assert!(other.is_file());
}
