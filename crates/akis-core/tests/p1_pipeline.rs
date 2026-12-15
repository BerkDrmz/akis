//! §13 #11, #12, #13 testleri: bildirime dayalı kural motoru, şablonlu taşıma,
//! deneme kipi (dry-run), onaysız betik reddi, Webhook/ntfy/Discord/Telegram bildirim
//! kanalları ve antivirüs taraması (temiz / enfekte).

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use akis_core::manager::pipeline::{
    AntivirusConfig, AvVerdict, NotifyChannel, NotifyChannelKind, PipelineAction,
    PipelineCondition, PipelineRule, condition_matches, expand_template, scan_file_antivirus,
};
use akis_core::{DownloadSettings, Manager, Record, Status, Store};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

async fn spawn_notify_sink() -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_c = received.clone();
    let h = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let sink = rec_c.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]).into_owned();
                sink.lock().unwrap().push(raw);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (format!("http://{addr}"), received, h)
}

fn sample_record(dir: &std::path::Path, file_path: std::path::PathBuf) -> Record {
    Record {
        id: 42,
        url: "https://huggingface.co/meta-llama/Llama-3/resolve/main/weights.safetensors".into(),
        dir: dir.to_path_buf(),
        name: Some("weights.safetensors".into()),
        status: Status::Done,
        size: Some(2_000_000),
        downloaded: 2_000_000,
        connections: 4,
        expected_sha256: None,
        sha256: None,
        path: Some(file_path),
        error: None,
        error_code: None,
        created_at: 1_700_000_000_000,
        updated_at: 1_700_000_010_000,
        finished_at: Some(1_700_000_010_000),
        settings: DownloadSettings::default(),
        needs_link: false,
        queue_id: Some(1),
        queue_pos: Some(0),
        category: Some("Yapay Zeka".into()),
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
async fn p1_pipeline_conditions_templates_dryrun_notify_channels_and_antivirus() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("akis-p1-pipe-{stamp}"));
    std::fs::create_dir_all(&tmp).unwrap();
    let src_file = tmp.join("weights.safetensors");
    std::fs::write(&src_file, b"SAFETENSORS-DATA").unwrap();

    let rec = sample_record(&tmp, src_file.clone());

    // 1. Koşul eşleştirme (host, uzantı, boyut, regex, gece yarısını aşan saat penceresi 22..6)
    let cond = PipelineCondition {
        host: Some("huggingface.co".into()),
        extensions: vec!["safetensors".into()],
        min_bytes: Some(1_000_000),
        max_bytes: Some(5_000_000),
        category: Some("Yapay Zeka".into()),
        source_contains: None,
        url_regex: Some(r"Llama-\d+.*\.safetensors$".into()),
        start_hour: Some(22),
        end_hour: Some(6),
    };
    assert!(condition_matches(&cond, &rec, Some(23)));
    assert!(condition_matches(&cond, &rec, Some(2)));
    assert!(!condition_matches(&cond, &rec, Some(14)));

    // 2. Şablon açılımı ({repo}, {host}, {title}, {ext})
    let expanded = expand_template("{dir}/Models/{repo}/{title}.{ext}", &rec);
    assert!(expanded.ends_with("Models/meta-llama-Llama-3/weights.safetensors"));

    // 3. Canlı bildirim alıcısı: Webhook + ntfy + Discord + Telegram
    let (sink_url, sink_reqs, srv) = spawn_notify_sink().await;
    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);

    mgr.save_notify_channel(
        NotifyChannel {
            id: "ntfy-1".into(),
            name: "Ev ntfy".into(),
            kind: NotifyChannelKind::Ntfy,
            endpoint: format!("{sink_url}/akis-topic"),
            target: None,
            has_secret: false,
            sender: None,
        },
        Some("gizli-ntfy-tok"),
    )
    .unwrap();
    mgr.save_notify_channel(
        NotifyChannel {
            id: "tg-1".into(),
            name: "Telegram".into(),
            kind: NotifyChannelKind::Telegram,
            endpoint: sink_url.clone(),
            target: Some("123456".into()),
            has_secret: false,
            sender: None,
        },
        Some("999:BOTKEY"),
    )
    .unwrap();

    // 4. Kural tanımla: RenameMove + Notify(ntfy) + Notify(telegram) + Onaysız RunScript (reddedilmeli!)
    let rule = PipelineRule {
        id: "r1".into(),
        name: "HF Modelleri".into(),
        enabled: true,
        condition: PipelineCondition {
            host: Some("huggingface.co".into()),
            extensions: vec!["safetensors".into()],
            ..Default::default()
        },
        actions: vec![
            PipelineAction::RenameMove {
                dest_dir: "{dir}/Models/{repo}".into(),
                name_template: Some("{title}.{ext}".into()),
            },
            PipelineAction::Notify {
                channel_id: "ntfy-1".into(),
                message_template: Some("Model indi: {title}".into()),
            },
            PipelineAction::Notify {
                channel_id: "tg-1".into(),
                message_template: Some("TG: {repo}".into()),
            },
            PipelineAction::RunScript {
                program: "/bin/echo".into(),
                args: vec!["hi".into()],
                approved: false,
                timeout_secs: 5,
            },
        ],
    };
    mgr.set_pipeline_rules(vec![rule]).unwrap();

    // 5. Deneme kipi (dry-run): dosya taşınmaz, ağ isteği atılmaz!
    let dry = mgr.run_pipeline_for_record(&rec, true, Some(23)).await;
    assert_eq!(dry.len(), 1);
    assert!(dry[0].matched);
    assert!(src_file.is_file());
    assert!(sink_reqs.lock().unwrap().is_empty());

    // 6. Gerçek çalıştırma: dosya taşınır, bildirimler ulaşır, onaysız betik reddedilir, günlük yazılır!
    let live = mgr.run_pipeline_for_record(&rec, false, Some(23)).await;
    assert_eq!(live[0].steps.len(), 4);
    assert!(live[0].steps[0].ok); // RenameMove
    assert!(live[0].steps[1].ok); // ntfy
    assert!(live[0].steps[2].ok); // Telegram
    assert!(!live[0].steps[3].ok); // unapproved script refused!
    assert!(
        tmp.join("Models/meta-llama-Llama-3/weights.safetensors")
            .is_file()
    );
    assert!(!src_file.exists());
    assert_eq!(sink_reqs.lock().unwrap().len(), 2);
    assert!(sink_reqs.lock().unwrap().iter().any(|r| {
        r.to_ascii_lowercase()
            .contains("authorization: bearer gizli-ntfy-tok")
    }));
    assert!(
        sink_reqs
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.contains("/bot999:BOTKEY/sendMessage"))
    );
    assert_eq!(mgr.pipeline_logs().len(), 4);

    // 7. §13 #12 Antivirüs taraması (sahte tarayıcı betiğiyle temiz=0 ve enfekte=1)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let clean_bin = tmp.join("mock-clam-clean.sh");
        let virus_bin = tmp.join("mock-clam-virus.sh");
        std::fs::write(&clean_bin, "#!/bin/sh\necho 'OK'\nexit 0\n").unwrap();
        std::fs::write(
            &virus_bin,
            "#!/bin/sh\necho 'Eicar-Signature FOUND'\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&clean_bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&virus_bin, std::fs::Permissions::from_mode(0o700)).unwrap();

        let moved_file = tmp.join("Models/meta-llama-Llama-3/weights.safetensors");
        let rep_clean = scan_file_antivirus(
            &moved_file,
            &AntivirusConfig {
                enabled: true,
                custom_scanner_path: Some(clean_bin.to_string_lossy().into_owned()),
                ..Default::default()
            },
        );
        assert_eq!(rep_clean.verdict, AvVerdict::Clean);

        let rep_inf = scan_file_antivirus(
            &moved_file,
            &AntivirusConfig {
                enabled: true,
                custom_scanner_path: Some(virus_bin.to_string_lossy().into_owned()),
                ..Default::default()
            },
        );
        assert_eq!(rep_inf.verdict, AvVerdict::Infected);
        assert!(rep_inf.detail.contains("FOUND"));
    }

    srv.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}
