//! FTP / FTPS indirme (MDM A14): yerel test sunucusuna karşı uçtan uca.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use akis_core::net::{NetworkConfig, Proxy};
use akis_core::{
    AddRequest, DownloadError, DownloadOptions, Event, Manager, Network, Status, Store, download,
};
use akis_lab::ftp::{FtpFaults, FtpLab, HOME, Tls, start};
use akis_lab::{content, socks5_proxy};
use sha2::{Digest, Sha256};

const MB: u64 = 1 << 20;

/// Test bitince (başarısız olsa da) silinen geçici klasör. Eskiden her çalıştırma
/// `akis-ftp-*-<pid>` klasörlerini bırakıyordu (sınır testi 32 MB).
fn tmp(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("akis-ftp-{tag}-"))
        .tempdir()
        .unwrap()
}

fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn opts(lab: &FtpLab, url: String, dir: &std::path::Path) -> DownloadOptions {
    let mut o = DownloadOptions::new(url, dir.to_path_buf());
    o.trusted_certs = vec![fingerprint(&lab.cert_der)];
    o
}

async fn run(o: DownloadOptions) -> Result<akis_core::Outcome, DownloadError> {
    download::run(o, None, Arc::new(AtomicBool::new(false))).await
}

fn login() -> Option<(String, String)> {
    Some(("ayse".into(), "p@ss:w0rd".into()))
}

#[tokio::test(flavor = "multi_thread")]
async fn explicit_tls_login_and_four_sessions() {
    let body = content(12 * MB);
    let lab = start(
        vec![(&format!("{HOME}/pub/büyük dosya.bin"), body.clone())],
        FtpFaults {
            login: login(),
            tls: Tls::Required,
            rate: 2 * MB,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("explicit");
    let dir = tmp_dir.path().to_path_buf();
    let url = lab.url("ftpes", "pub/b%C3%BCy%C3%BCk%20dosya.bin");
    let url = url.replace("ftpes://", "ftpes://ayse:p%40ss%3Aw0rd@");
    let mut o = opts(&lab, url, &dir);
    o.connections = 4;
    o.expected_sha256 = Some(sha(&body));
    let report = o.report.clone();
    let out = run(o).await.expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert_eq!(out.path.file_name().unwrap(), "büyük dosya.bin");
    let peak = lab.peak.load(Ordering::SeqCst);
    assert!(peak >= 2, "çok oturum açılmalı: {peak}");
    assert!(peak <= 4, "en çok 4 oturum: {peak}");
    let cmds = lab.commands();
    assert!(cmds.iter().any(|c| c == "AUTH TLS"));
    assert!(cmds.iter().any(|c| c == "PROT P"));
    assert!(cmds.iter().any(|c| c.starts_with("REST ")));
    assert!(!cmds.iter().any(|c| c.contains("w0rd")));
    assert_eq!(report.lock().unwrap().protocol.as_deref(), Some("FTPS"));
    // Parola işarete ve devam dosyasına yazılmaz.
    let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(leftovers.len(), 1, "yalnızca dosya kalmalı");
}

#[tokio::test(flavor = "multi_thread")]
async fn implicit_tls_and_root_path() {
    let body = content(3 * MB);
    let lab = start(
        vec![("/srv/kok.bin", body.clone())],
        FtpFaults {
            tls: Tls::Implicit,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("implicit");
    let dir = tmp_dir.path().to_path_buf();
    // `%2F` ile başlayan yol kökten: giriş klasörüne göre değil.
    let out = run(opts(&lab, lab.url("ftps", "%2Fsrv/kok.bin"), &dir))
        .await
        .expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    // Aynı yol `%2F`'siz giriş klasöründe aranır: yok.
    let err = run(opts(&lab, lab.url("ftps", "srv/kok.bin"), &dir))
        .await
        .unwrap_err();
    assert!(matches!(err, DownloadError::Status(404)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_server_needs_permission() {
    let body = content(MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults::default(),
    )
    .await;
    let tmp_dir = tmp("plain");
    let dir = tmp_dir.path().to_path_buf();
    let err = run(opts(&lab, lab.url("ftp", "a.bin"), &dir))
        .await
        .unwrap_err();
    assert!(matches!(err, DownloadError::InsecureRefused), "{err:?}");
    let err = run(opts(&lab, lab.url("ftpes", "a.bin"), &dir))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("AUTH TLS"), "{err}");
    let mut o = opts(&lab, lab.url("ftp", "a.bin"), &dir);
    o.allow_insecure_http = true;
    let report = o.report.clone();
    let out = run(o).await.expect("izinle şifresiz");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert_eq!(report.lock().unwrap().protocol.as_deref(), Some("FTP"));
    // Kullanıcı adı verilmeyince anonim giriş.
    assert!(lab.commands().iter().any(|c| c == "USER anonymous"));
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_is_auth_error() {
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), content(MB))],
        FtpFaults {
            login: login(),
            tls: Tls::Explicit,
            ..Default::default()
        },
    )
    .await;
    let url = lab
        .url("ftp", "a.bin")
        .replace("ftp://", "ftp://ayse:yanlis@");
    let err = run(opts(&lab, url, tmp("auth").path())).await.unwrap_err();
    assert!(matches!(err, DownloadError::Status(401)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn pasv_ignores_announced_ip_and_active_mode_works() {
    let body = content(6 * MB);
    // EPSV yok: PASV yanıtı 10.9.8.7 bildiriyor; istemci denetim bağlantısının adresini kullanmalı.
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            tls: Tls::Explicit,
            no_epsv: true,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("pasv");
    let dir = tmp_dir.path().to_path_buf();
    let mut o = opts(&lab, lab.url("ftp", "a.bin"), &dir);
    o.connections = 2;
    let out = run(o).await.expect("PASV");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(lab.commands().iter().any(|c| c == "PASV"));

    // Pasif kip kapalı sunucu: etkin kip (EPRT/PORT) ile iner, pasifle iner değil.
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            tls: Tls::Explicit,
            no_passive: true,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("active");
    let dir = tmp_dir.path().to_path_buf();
    assert!(
        run(opts(&lab, lab.url("ftp", "a.bin"), &dir))
            .await
            .is_err()
    );
    let mut o = opts(&lab, lab.url("ftp", "a.bin"), &dir);
    o.ftp_active = true;
    o.connections = 2;
    let out = run(o).await.expect("etkin kip");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(lab.commands().iter().any(|c| c.starts_with("PORT ")));
}

#[tokio::test(flavor = "multi_thread")]
async fn session_limit_is_respected() {
    let body = content(32 * MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            tls: Tls::Explicit,
            max_sessions: 2,
            rate: 4 * MB,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("limit");
    let mut o = opts(&lab, lab.url("ftp", "a.bin"), tmp_dir.path());
    o.connections = 4;
    let report = o.report.clone();
    let out = run(o).await.expect("421'e rağmen inmeli");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert_eq!(report.lock().unwrap().limit, Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_data_connection_is_retried() {
    let body = content(4 * MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            tls: Tls::Explicit,
            drop_first_after: Some(MB),
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("drop");
    let mut o = opts(&lab, lab.url("ftp", "a.bin"), tmp_dir.path());
    o.connections = 1;
    o.expected_sha256 = Some(sha(&body));
    let out = run(o).await.expect("kopan bağlantı yeniden açılmalı");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_checks_size_and_mtime() {
    let body = content(8 * MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            tls: Tls::Explicit,
            rate: 2 * MB,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("resume");
    let dir = tmp_dir.path().to_path_buf();
    let stop = |secs: u64| {
        let c = Arc::new(AtomicBool::new(false));
        let c2 = c.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            c2.store(true, Ordering::SeqCst);
        });
        c
    };
    let mut o = opts(&lab, lab.url("ftp", "a.bin"), &dir);
    o.connections = 2;
    let err = download::run(o.clone(), None, stop(1)).await.unwrap_err();
    assert!(matches!(err, DownloadError::Paused), "{err:?}");

    let mut o2 = o.clone();
    o2.report = Default::default();
    let out = run(o2).await.expect("devam");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(
        out.received < 8 * MB - MB,
        "kaldığı yerden sürmeli: {} bayt",
        out.received
    );

    // Dosya sunucuda değişmiş (MDTM farklı): eldeki kısım korunur, hata verilir.
    std::fs::remove_file(&out.path).unwrap();
    let err = download::run(o.clone(), None, stop(1)).await.unwrap_err();
    assert!(matches!(err, DownloadError::Paused), "{err:?}");
    lab.set_mtime("20260101000000");
    let err = run(o).await.unwrap_err();
    assert!(matches!(err, DownloadError::Changed), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn socks5h_carries_control_and_data() {
    let body = content(3 * MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults::default(),
    )
    .await;
    let proxy = socks5_proxy().await;
    // Bu ad yerelde çözülemez; yalnızca proxy çözerse iner.
    let url = format!("ftp://akis-lab.invalid:{}/a.bin", lab.port);
    let tmp_dir = tmp("socks");
    let mut o = opts(&lab, url, tmp_dir.path());
    o.allow_insecure_http = true;
    o.connections = 2;
    o.network = Network::new(NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("socks5h://{}", proxy.addr),
        },
        ..Default::default()
    })
    .unwrap();
    let out = run(o.clone()).await.expect("SOCKS üzerinden");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    // Denetim + en az bir veri bağlantısı proxy'den geçti.
    assert!(proxy.connections.load(Ordering::SeqCst) >= 2);
    // Etkin kip proxy ile kurulamaz: açık bir hata.
    o.ftp_active = true;
    let err = run(o).await.unwrap_err();
    assert!(err.to_string().contains("proxy"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn manager_keeps_password_out_of_the_list() {
    let body = content(2 * MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            login: login(),
            tls: Tls::Explicit,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("manager");
    let dir = tmp_dir.path().to_path_buf();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    m.set_site_rules(vec![akis_core::SiteRule {
        site: "127.0.0.1".into(),
        trusted_certs: vec![fingerprint(&lab.cert_der)],
        ..Default::default()
    }])
    .unwrap();
    let mut rx = m.subscribe();
    let url = lab
        .url("ftp", "a.bin")
        .replace("ftp://", "ftp://ayse:p%40ss%3Aw0rd@");
    let rec = m
        .add(AddRequest {
            url,
            ..Default::default()
        })
        .expect("ekleme");
    assert!(!rec.url.contains("w0rd"), "parola listede: {}", rec.url);
    assert!(!rec.url.contains("ayse"));
    assert_eq!(m.login_for(&rec.url).as_deref(), Some("ayse"));
    let done = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == rec.id
                && matches!(record.status, Status::Done | Status::Failed)
            {
                return record;
            }
        }
    })
    .await
    .expect("zaman aşımı");
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn untrusted_certificate_can_be_pinned() {
    let body = content(MB);
    let lab = start(
        vec![(&format!("{HOME}/a.bin"), body.clone())],
        FtpFaults {
            tls: Tls::Implicit,
            ..Default::default()
        },
    )
    .await;
    let tmp_dir = tmp("pin");
    let dir = tmp_dir.path().to_path_buf();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    let mut rx = m.subscribe();
    let wait = |rx: &mut tokio::sync::broadcast::Receiver<Event>, id: i64| {
        let mut rx = rx.resubscribe();
        async move {
            tokio::time::timeout(Duration::from_secs(60), async {
                loop {
                    if let Ok(Event::Updated { record }) = rx.recv().await
                        && record.id == id
                        && matches!(record.status, Status::Done | Status::Failed)
                    {
                        return record;
                    }
                }
            })
            .await
            .expect("zaman aşımı")
        }
    };
    let url = lab.url("ftps", "a.bin");
    let w = wait(&mut rx, 1);
    let rec = m
        .add(AddRequest {
            url: url.clone(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rec.id, 1);
    let failed = w.await;
    assert_eq!(failed.status, Status::Failed);
    assert!(
        failed.error.as_deref().unwrap_or("").contains("sertifika"),
        "{:?}",
        failed.error
    );

    // Onay penceresinin gördüğü: parmak izi sunucununki, doğrulama geçmiyor.
    let check = akis_core::net::certificate(&m.network(), &url)
        .await
        .unwrap();
    assert!(!check.valid);
    assert_eq!(check.sha256, fingerprint(&lab.cert_der));
    assert_eq!(check.host, "127.0.0.1");
    m.trust_certificate(&check.host, &check.sha256).unwrap();

    let w = wait(&mut rx, 1);
    m.resume(1).unwrap();
    let done = w.await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), body);
}
