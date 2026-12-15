//! Kural hattı güvenliği: antivirüs tehdit bulunca ya da tarayamayınca sonraki adımlar çalışmaz,
//! karantina dosyayı çöpe atar, tarayıcı çıkış kodları doğru okunur; webhook düz HTTP'si yalnızca
//! gerçek yerel adrese gider; SMTP yanıt kodları denetlenir ve komut / gövde sızması olmaz.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akis_core::manager::pipeline::{
    AntivirusConfig, AvVerdict, NotifyChannel, NotifyChannelKind, PipelineAction,
    PipelineCondition, PipelineRule, is_loopback_http, scan_file_antivirus,
};
use akis_core::{DownloadSettings, Manager, Record, Status, Store};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpListener;

fn tmp_dir(tag: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-pipe-safety-{tag}-{stamp}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn record(dir: &std::path::Path, path: PathBuf) -> Record {
    Record {
        id: 7,
        url: "https://example.com/dosya.zip".into(),
        dir: dir.to_path_buf(),
        name: Some("dosya.zip".into()),
        status: Status::Done,
        size: Some(4),
        downloaded: 4,
        connections: 1,
        expected_sha256: None,
        sha256: None,
        path: Some(path),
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
    }
}

/// Gelen HTTP isteklerini sayan alıcı.
async fn http_sink() -> (String, Arc<Mutex<usize>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let hits = Arc::new(Mutex::new(0usize));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            *h.lock().unwrap() += 1;
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        }
    });
    (format!("http://{addr}"), hits)
}

#[cfg(unix)]
fn script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    p
}

#[cfg(unix)]
#[tokio::test]
async fn infected_file_stops_the_pipeline_and_is_quarantined() {
    let tmp = tmp_dir("av");
    let file = tmp.join("dosya.zip");
    std::fs::write(&file, b"EICR").unwrap();
    let scanner = script(
        &tmp,
        "clamscan",
        "echo \"$1: Eicar-Signature FOUND\"; exit 1",
    );

    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();
    let trashed: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let t = trashed.clone();
    m.set_trash(
        Arc::new(move |p: &std::path::Path| {
            t.lock().unwrap().push(p.to_path_buf());
            std::fs::remove_file(p)
        }),
        Duration::from_secs(1),
    );
    m.set_antivirus_config(AntivirusConfig {
        enabled: true,
        custom_scanner_path: Some(scanner.to_string_lossy().into_owned()),
        extra_args: Vec::new(),
        quarantine_infected: true,
    })
    .unwrap();
    let (sink, hits) = http_sink().await;
    m.save_notify_channel(
        NotifyChannel {
            id: "wh".into(),
            name: "Webhook".into(),
            kind: NotifyChannelKind::Webhook,
            endpoint: sink,
            target: None,
            has_secret: false,
            sender: None,
        },
        None,
    )
    .unwrap();
    let step_rule = |id: &str, actions| PipelineRule {
        id: id.into(),
        name: id.into(),
        enabled: true,
        condition: PipelineCondition::default(),
        actions,
    };
    m.set_pipeline_rules(vec![
        step_rule(
            "tara",
            vec![
                PipelineAction::ScanAntivirus,
                PipelineAction::RenameMove {
                    dest_dir: "{dir}/Temiz".into(),
                    name_template: None,
                },
                PipelineAction::Notify {
                    channel_id: "wh".into(),
                    message_template: None,
                },
            ],
        ),
        step_rule(
            "sonraki",
            vec![PipelineAction::Notify {
                channel_id: "wh".into(),
                message_template: None,
            }],
        ),
    ])
    .unwrap();

    let rep = m
        .run_pipeline_for_record(&record(&tmp, file.clone()), false, Some(12))
        .await;
    assert_eq!(
        rep.len(),
        1,
        "tehditten sonra başka kural çalışmamalı: {rep:?}"
    );
    assert_eq!(
        rep[0].steps.len(),
        1,
        "tehditten sonra adım çalışmamalı: {rep:?}"
    );
    let s = &rep[0].steps[0];
    assert!(!s.ok);
    assert!(
        s.detail.contains("Infected") && s.detail.contains("çöpe taşındı"),
        "{}",
        s.detail
    );
    assert_eq!(*trashed.lock().unwrap(), vec![file.clone()]);
    assert!(!file.exists());
    assert!(!tmp.join("Temiz").exists());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(*hits.lock().unwrap(), 0, "\"temiz\" bildirimi gitmemeli");

    // Karantina kapalıyken dosya yerinde kalır, hat yine durur.
    std::fs::write(&file, b"EICR").unwrap();
    let mut cfg = m.antivirus_config();
    cfg.quarantine_infected = false;
    m.set_antivirus_config(cfg).unwrap();
    let rep = m
        .run_pipeline_for_record(&record(&tmp, file.clone()), false, Some(12))
        .await;
    assert_eq!(rep[0].steps.len(), 1);
    assert!(file.exists());
    assert_eq!(trashed.lock().unwrap().len(), 1);

    // Tarayıcı hata verirse (ClamAV kodu 2) de sonraki adımlar çalışmaz.
    let broken = script(
        &tmp,
        "clamscan-bozuk",
        "echo 'LibClamAV Error: database not found'; exit 2",
    );
    let mut cfg = m.antivirus_config();
    cfg.custom_scanner_path = Some(broken.to_string_lossy().into_owned());
    m.set_antivirus_config(cfg).unwrap();
    let rep = m
        .run_pipeline_for_record(&record(&tmp, file.clone()), false, Some(12))
        .await;
    assert_eq!(rep[0].steps.len(), 1);
    assert!(
        rep[0].steps[0].detail.contains("[Error]"),
        "{}",
        rep[0].steps[0].detail
    );
    assert!(file.exists());
    assert_eq!(*hits.lock().unwrap(), 0);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn scanner_exit_codes_are_read_per_scanner() {
    let tmp = tmp_dir("codes");
    let file = tmp.join("x.bin");
    std::fs::write(&file, b"x").unwrap();
    let cfg = |p: &PathBuf| AntivirusConfig {
        enabled: true,
        custom_scanner_path: Some(p.to_string_lossy().into_owned()),
        ..Default::default()
    };
    // ClamAV: 2 = hata, "not found" içerse bile virüs sayılmaz.
    let clam = script(&tmp, "clamscan", "echo 'ERROR: database not found'; exit 2");
    assert_eq!(
        scan_file_antivirus(&file, &cfg(&clam)).verdict,
        AvVerdict::Error
    );
    let clam1 = script(&tmp, "clamdscan", "echo 'x: Win.Test FOUND'; exit 1");
    assert_eq!(
        scan_file_antivirus(&file, &cfg(&clam1)).verdict,
        AvVerdict::Infected
    );
    // Windows Defender (MpCmdRun): 2 = tehdit bulundu.
    let def = script(
        &tmp,
        "MpCmdRun.exe",
        "echo 'Threat Virus:DOS/EICAR_Test_File'; exit 2",
    );
    assert_eq!(
        scan_file_antivirus(&file, &cfg(&def)).verdict,
        AvVerdict::Infected
    );
    let def0 = script(&tmp, "mpcmdrun", "exit 0");
    assert_eq!(
        scan_file_antivirus(&file, &cfg(&def0)).verdict,
        AvVerdict::Clean
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn plain_http_webhook_only_for_real_loopback() {
    for ok in [
        "http://127.0.0.1:8080/hook",
        "http://localhost/hook",
        "http://LOCALHOST:9/x",
        "http://[::1]:80/",
        "http://127.8.9.10/",
    ] {
        assert!(is_loopback_http(ok), "{ok}");
    }
    for bad in [
        "http://127.0.0.1.ornek.com/hook",
        "http://localhost.ornek.com/",
        "http://127.0.0.1@ornek.com/",
        "http://ornek.com/?u=http://127.0.0.1",
        "https://127.0.0.1/",
        "http://10.0.0.5/",
        "bozuk",
    ] {
        assert!(!is_loopback_http(bad), "{bad}");
    }
}

/// Basit SMTP sunucusu: `reject` verilen komut 550 alır. Gelen her şeyi kaydeder.
async fn smtp_server(reject: Option<&'static str>) -> (String, Arc<Mutex<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let log = Arc::new(Mutex::new(String::new()));
    let lg = log.clone();
    tokio::spawn(async move {
        let Ok((s, _)) = l.accept().await else { return };
        let (r, mut w) = s.into_split();
        let mut r = BufReader::new(r);
        w.write_all(b"220 deneme ESMTP\r\n").await.unwrap();
        let mut in_data = false;
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).await.unwrap_or(0) == 0 {
                break;
            }
            lg.lock().unwrap().push_str(&line);
            if in_data {
                if line == ".\r\n" {
                    in_data = false;
                    w.write_all(b"250 kabul\r\n").await.unwrap();
                }
                continue;
            }
            let up = line.to_ascii_uppercase();
            let reply: &[u8] = if reject.is_some_and(|c| up.starts_with(c)) {
                b"550 olmaz\r\n"
            } else if up.starts_with("EHLO") {
                b"250-deneme\r\n250-8BITMIME\r\n250 SIZE 1000\r\n"
            } else if up.starts_with("DATA") {
                in_data = true;
                b"354 devam\r\n"
            } else if up.starts_with("QUIT") {
                b"221 hosca kal\r\n"
            } else {
                b"250 tamam\r\n"
            };
            w.write_all(reply).await.unwrap();
        }
    });
    (addr.to_string(), log)
}

async fn smtp_manager(endpoint: String, to: &str) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), std::env::temp_dir()).unwrap();
    m.save_notify_channel(
        NotifyChannel {
            id: "mail".into(),
            name: "Posta".into(),
            kind: NotifyChannelKind::Smtp,
            endpoint,
            target: Some(to.into()),
            has_secret: false,
            sender: None,
        },
        None,
    )
    .unwrap();
    m
}

#[tokio::test]
async fn smtp_checks_replies_and_escapes_the_message() {
    // Reddedilen alıcı hata olarak döner ("gönderildi" denmez).
    let (ep, _) = smtp_server(Some("RCPT")).await;
    let m = smtp_manager(ep, "kisi@ornek.com").await;
    let e = m
        .send_channel_notification("mail", "Başlık", "ileti")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("550"), "{e}");

    // Başarılı gönderim: konu kodlanır, "." ile başlayan satır ikilenir, gövde erken bitmez.
    let (ep, log) = smtp_server(None).await;
    let m = smtp_manager(ep, "kisi@ornek.com").await;
    let ok = m
        .send_channel_notification("mail", "İndirme bitti\r\nBcc: x@y", "satır 1\n.\nQUIT\nson")
        .await
        .unwrap();
    assert!(ok.contains("kisi@ornek.com"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let got = log.lock().unwrap().clone();
    assert!(got.contains("Subject: =?UTF-8?B?"), "{got}");
    assert!(
        !got.contains("\r\nBcc:"),
        "konudaki satır sonu başlık eklememeli: {got}"
    );
    assert!(got.contains("\r\n..\r\nQUIT\r\nson\r\n.\r\n"), "{got}");

    // Satır sonu veya köşeli ayraç içeren alıcı reddedilir; sunucuya bağlanılmaz.
    for bad in ["a@b.com\r\nRCPT TO:<c@d.com>", "a@b.com>", "<a@b.com"] {
        let m = smtp_manager("127.0.0.1:9".into(), bad).await;
        let e = m
            .send_channel_notification("mail", "t", "m")
            .await
            .unwrap_err();
        assert!(
            e.to_string().contains("alıcı adresi geçersiz"),
            "{bad}: {e}"
        );
    }
}
