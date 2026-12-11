//! Küçük sessiz hatalar: protokol yoklaması kullanıcının güvendiği sertifikayı kullanır; kural
//! hattındaki `{date}` yerel tarihtir.

use std::sync::Arc;

use akis_core::manager::pipeline::{PipelineAction, PipelineCondition, PipelineRule};
use akis_core::{DownloadSettings, Manager, Record, Status, Store};
use akis_lab::{Faults, content, start_tls};
use sha2::{Digest, Sha256};

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-fix-small-{tag}-{stamp}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test(flavor = "multi_thread")]
async fn protocol_probe_uses_trusted_certificate() {
    let lab = start_tls(content(1024), Faults::default()).await;
    let url = lab.url("a.bin");
    let fp = hex::encode(Sha256::digest(&lab.cert_der));
    let tmp = tmp_dir("probe");
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();

    let e = m.probe_host_protocol(&url).await.unwrap_err();
    assert!(e.to_string().contains("yoklaması başarısız"), "{e}");

    m.trust_certificate("127.0.0.1", &fp).unwrap();
    let prof = m.probe_host_protocol(&url).await.unwrap();
    assert_eq!(prof.host, "127.0.0.1");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn date_template_is_local_date() {
    let tmp = tmp_dir("date");
    let file = tmp.join("a.zip");
    std::fs::write(&file, b"x").unwrap();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();
    m.set_pipeline_rules(vec![PipelineRule {
        id: "r".into(),
        name: "r".into(),
        enabled: true,
        condition: PipelineCondition::default(),
        actions: vec![PipelineAction::RenameMove {
            dest_dir: "{dir}/{date}".into(),
            name_template: None,
        }],
    }])
    .unwrap();
    let rec = Record {
        id: 1,
        url: "https://example.com/a.zip".into(),
        dir: tmp.clone(),
        name: Some("a.zip".into()),
        status: Status::Done,
        size: Some(1),
        downloaded: 1,
        connections: 1,
        expected_sha256: None,
        sha256: None,
        path: Some(file.clone()),
        error: None,
        error_code: None,
        created_at: 0,
        updated_at: 0,
        finished_at: Some(0),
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
        started_at: Some(0),
        active_ms: 0,
    };
    let before = jiff::ZonedDateTime::now();
    let rep = m.run_pipeline_for_record(&rec, false, Some(12)).await;
    let after = jiff::ZonedDateTime::now();
    let day = |d: &jiff::ZonedDateTime| format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
    let moved = [day(&before), day(&after)]
        .iter()
        .any(|d| tmp.join(d).join("a.zip").exists());
    assert!(moved, "yerel tarihli klasöre taşınmalı: {rep:?}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn pure_v2_torrent_lists_files_and_uses_v2_hash() {
    use akis_core::manager::bencode::{BValue, encode_bencode, parse_torrent};
    use akis_core::manager::bt_extra::create_bep52_torrent;
    use std::collections::BTreeMap;

    let tmp = tmp_dir("v2");
    let src = tmp.join("film.mkv");
    std::fs::write(&src, vec![7u8; 100_000]).unwrap();

    // Tek dosyalı saf v2.
    let raw = create_bep52_torrent(&src, &[], &[], 16 * 1024, false).unwrap();
    let m = parse_torrent(&raw).unwrap();
    assert_eq!(m.files.len(), 1);
    assert_eq!(m.files[0].rel_path, "film.mkv");
    assert_eq!(m.files[0].size, 100_000);
    assert_eq!(m.total_size, 100_000);
    assert!(!m.is_multi_file);
    assert_eq!(m.piece_count, 7);
    let v2 = m.info_hash_v2.clone().unwrap();
    assert_eq!(
        m.info_hash,
        v2[..40],
        "saf v2'de kimlik v2 özetinden gelmeli"
    );

    // Melez: v1 kimliği ve listesi korunur.
    let raw = create_bep52_torrent(&src, &[], &[], 16 * 1024, true).unwrap();
    let h = parse_torrent(&raw).unwrap();
    assert_eq!(h.files.len(), 1);
    assert_eq!(h.total_size, 100_000);
    assert_ne!(h.info_hash, h.info_hash_v2.unwrap()[..40]);

    // Çok dosyalı saf v2 (elle kurulmuş `file tree`).
    let leaf = |n: i64| {
        let mut l = BTreeMap::new();
        l.insert(b"length".to_vec(), BValue::Int(n));
        l.insert(b"pieces root".to_vec(), BValue::Bytes(vec![1; 32]));
        let mut f = BTreeMap::new();
        f.insert(Vec::new(), BValue::Dict(l));
        BValue::Dict(f)
    };
    let mut sub = BTreeMap::new();
    sub.insert(b"b.txt".to_vec(), leaf(5));
    let mut tree = BTreeMap::new();
    tree.insert(b"a.txt".to_vec(), leaf(10));
    tree.insert(b"alt".to_vec(), BValue::Dict(sub));
    let mut info = BTreeMap::new();
    info.insert(b"name".to_vec(), BValue::Bytes(b"paket".to_vec()));
    info.insert(b"piece length".to_vec(), BValue::Int(16384));
    info.insert(b"meta version".to_vec(), BValue::Int(2));
    info.insert(b"file tree".to_vec(), BValue::Dict(tree));
    let mut top = BTreeMap::new();
    top.insert(b"info".to_vec(), BValue::Dict(info));
    let m = parse_torrent(&encode_bencode(&BValue::Dict(top))).unwrap();
    let paths: Vec<_> = m
        .files
        .iter()
        .map(|f| (f.rel_path.as_str(), f.size))
        .collect();
    assert_eq!(paths, [("a.txt", 10), ("alt/b.txt", 5)]);
    assert!(m.is_multi_file);
    assert_eq!(m.total_size, 15);
    let _ = std::fs::remove_dir_all(&tmp);
}
