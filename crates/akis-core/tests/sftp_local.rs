//! SFTP indirme (#16): bu bilgisayarda kullanıcı yetkisiyle açılan geçici bir `sshd`'ye karşı
//! (yalnızca 127.0.0.1, geçici anahtarlar). Kullanıcının `~/.ssh`'ı okunmaz/yazılmaz: istemci
//! `AKIS_SSH_CONFIG` ile ayrı bir yapılandırma, kimlik ve `known_hosts` kullanır.
//! `sshd` ya da `ssh-keygen` yoksa (ör. Windows CI) test atlanır.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use akis_core::manager::throttle::TokenBucket;
use akis_core::{
    AddRequest, DownloadError, DownloadOptions, Event, Manager, Status, Store, download,
};
use sha2::{Digest, Sha256};

const SSHD: &str = "/usr/sbin/sshd";

struct Sshd {
    child: Child,
}
impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn keygen(path: &Path) -> bool {
    Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", ""])
        .arg("-f")
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start_sshd(dir: &Path, port: u16) -> Option<Sshd> {
    let cfg = dir.join("sshd_config");
    std::fs::write(
        &cfg,
        format!(
            "ListenAddress 127.0.0.1\nPort {port}\nHostKey {d}/host_key\nAuthorizedKeysFile {d}/authorized_keys\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\nPubkeyAuthentication yes\n\
             UsePAM no\nStrictModes no\nPidFile {d}/sshd.pid\nSubsystem sftp internal-sftp\n",
            d = dir.display()
        ),
    )
    .unwrap();
    let child = Command::new(SSHD)
        .arg("-D")
        .arg("-f")
        .arg(&cfg)
        .arg("-E")
        .arg(dir.join("sshd.log"))
        .stdin(Stdio::null())
        .spawn()
        .ok()?;
    let sshd = Sshd { child };
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(sshd);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn client_config(dir: &Path, name: &str, known_hosts: &Path) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(
        &p,
        format!(
            "Host *\n  IdentityFile {d}/user_key\n  IdentitiesOnly yes\n  IdentityAgent none\n  UserKnownHostsFile {k}\n  GlobalKnownHostsFile /dev/null\n",
            d = dir.display(),
            k = known_hosts.display()
        ),
    )
    .unwrap();
    p
}

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn url_for(user: &str, port: u16, path: &Path) -> String {
    let mut u = url::Url::parse(&format!("sftp://{user}@127.0.0.1:{port}/")).unwrap();
    u.set_path(&path.to_string_lossy());
    u.to_string()
}

fn real_known_hosts() -> Option<(u64, std::time::SystemTime)> {
    let home = std::env::var_os("HOME")?;
    let m = std::fs::metadata(Path::new(&home).join(".ssh/known_hosts")).ok()?;
    Some((m.len(), m.modified().ok()?))
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_downloads_resumes_and_refuses_unknown_host_keys() {
    if !Path::new(SSHD).exists() || Command::new("ssh-keygen").arg("-?").output().is_err() {
        eprintln!("sshd ya da ssh-keygen yok; SFTP testi atlandı");
        return;
    }
    let tmp = tempfile::Builder::new()
        .prefix("akis-sftp-")
        .tempdir()
        .unwrap();
    let dir = tmp.path().to_path_buf();
    assert!(keygen(&dir.join("host_key")) && keygen(&dir.join("user_key")));
    std::fs::copy(dir.join("user_key.pub"), dir.join("authorized_keys")).unwrap();
    let port = free_port();
    let Some(_sshd) = start_sshd(&dir, port) else {
        eprintln!("sshd başlatılamadı; SFTP testi atlandı");
        return;
    };
    let before = real_known_hosts();

    let host_pub = std::fs::read_to_string(dir.join("host_key.pub")).unwrap();
    let key: Vec<&str> = host_pub.split_whitespace().take(2).collect();
    let known = dir.join("known_hosts");
    std::fs::write(&known, format!("[127.0.0.1]:{port} {}\n", key.join(" "))).unwrap();
    let empty = dir.join("known_hosts_empty");
    std::fs::write(&empty, "").unwrap();
    let good = client_config(&dir, "client_ok", &known);
    let unknown = client_config(&dir, "client_unknown", &empty);
    // Tek test işlevi: ortam değişkeni başka bir testle yarışmaz.
    unsafe { std::env::set_var("AKIS_SSH_CONFIG", &good) };

    let srv = dir.join("srv");
    std::fs::create_dir_all(&srv).unwrap();
    let body: Vec<u8> = (0..3_000_000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    // Joker karakterli ad ve onunla eşleşebilecek tuzak dosya.
    let target = srv.join("a b [1].bin");
    std::fs::write(&target, &body).unwrap();
    std::fs::write(srv.join("a b 1.bin"), b"yanlis dosya").unwrap();
    let user = std::env::var("USER").unwrap();
    let url = url_for(&user, port, &target);

    // 1) Bilgi: boyut ve ad.
    let out = tempfile::Builder::new()
        .prefix("akis-sftp-dl-")
        .tempdir()
        .unwrap();
    let info = download::inspect(&DownloadOptions::new(url.clone(), out.path().to_path_buf()))
        .await
        .expect("inspect");
    assert_eq!(info.size, Some(body.len() as u64));
    assert_eq!(info.name, "a b [1].bin");
    assert_eq!(info.protocol, "SFTP");

    // 2) Yavaşlatılmış indirme yarıda duraklatılır, sonra kaldığı yerden sürer.
    let cancel = Arc::new(AtomicBool::new(false));
    let mut o = DownloadOptions::new(url.clone(), out.path().to_path_buf());
    o.limiter = Some(Arc::new(TokenBucket::new(400_000)));
    let c2 = cancel.clone();
    let part = out.path().join("a b [1].bin.akis.part");
    let watcher = {
        let part = part.clone();
        tokio::spawn(async move {
            let until = Instant::now() + Duration::from_secs(30);
            while Instant::now() < until {
                if std::fs::metadata(&part).is_ok_and(|m| m.len() > 300_000) {
                    c2.store(true, Ordering::SeqCst);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
    };
    let first = download::run(o, None, cancel.clone()).await;
    watcher.await.unwrap();
    assert!(matches!(first, Err(DownloadError::Paused)), "{first:?}");
    let have = std::fs::metadata(&part).unwrap().len();
    assert!(have > 0 && have < body.len() as u64, "yarım kısım: {have}");

    let second = download::run(
        DownloadOptions::new(url.clone(), out.path().to_path_buf()),
        None,
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .expect("sürdürme");
    assert_eq!(second.path, out.path().join("a b [1].bin"));
    assert_eq!(second.received, body.len() as u64 - have, "baştan inmedi");
    assert_eq!(second.sha256, sha(&body));
    assert_eq!(std::fs::read(&second.path).unwrap(), body);
    assert!(!part.exists());

    // 3) Sunucudaki dosya değişince eldeki kısım korunur, "değişti" denir.
    let changed_dir = tempfile::Builder::new()
        .prefix("akis-sftp-ch-")
        .tempdir()
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut o = DownloadOptions::new(url.clone(), changed_dir.path().to_path_buf());
    o.limiter = Some(Arc::new(TokenBucket::new(400_000)));
    let c3 = cancel.clone();
    let part2 = changed_dir.path().join("a b [1].bin.akis.part");
    let w = {
        let part2 = part2.clone();
        tokio::spawn(async move {
            while !std::fs::metadata(&part2).is_ok_and(|m| m.len() > 100_000) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            c3.store(true, Ordering::SeqCst);
        })
    };
    assert!(matches!(
        download::run(o, None, cancel).await,
        Err(DownloadError::Paused)
    ));
    w.await.unwrap();
    std::fs::write(&target, &body[..body.len() - 10]).unwrap();
    let r = download::run(
        DownloadOptions::new(url.clone(), changed_dir.path().to_path_buf()),
        None,
        Arc::new(AtomicBool::new(false)),
    )
    .await;
    assert!(matches!(r, Err(DownloadError::Changed)), "{r:?}");
    assert!(part2.exists(), "eldeki kısım silinmedi");
    std::fs::write(&target, &body).unwrap();

    // 4) Yönetici üzerinden: ekleme penceresinin yolu.
    let mdir = tempfile::Builder::new()
        .prefix("akis-sftp-m-")
        .tempdir()
        .unwrap();
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        mdir.path().to_path_buf(),
    )
    .unwrap();
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: url.clone(),
            ..Default::default()
        })
        .expect("ekleme");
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
    assert_eq!(
        std::fs::read(mdir.path().join("a b [1].bin")).unwrap(),
        body
    );

    // 5) Bilinmeyen sunucu anahtarı: bağlanılmaz, known_hosts'a yazılmaz.
    unsafe { std::env::set_var("AKIS_SSH_CONFIG", &unknown) };
    let e = download::inspect(&DownloadOptions::new(url.clone(), out.path().to_path_buf()))
        .await
        .unwrap_err();
    assert!(
        matches!(&e, DownloadError::Refused(msg) if msg.contains("tanınmıyor")),
        "{e:?}"
    );
    assert_eq!(std::fs::read_to_string(&empty).unwrap(), "");

    // 6) Adresteki parola reddedilir; olmayan dosya anlaşılır hata.
    unsafe { std::env::set_var("AKIS_SSH_CONFIG", &good) };
    let with_pw = url.replacen(&format!("{user}@"), &format!("{user}:gizli@"), 1);
    let e = download::inspect(&DownloadOptions::new(with_pw, out.path().to_path_buf()))
        .await
        .unwrap_err();
    assert!(
        matches!(&e, DownloadError::Refused(m) if m.contains("parola")),
        "{e:?}"
    );
    let missing = url_for(&user, port, &srv.join("yok.bin"));
    let e = download::inspect(&DownloadOptions::new(missing, out.path().to_path_buf()))
        .await
        .unwrap_err();
    assert!(
        matches!(
            &e,
            DownloadError::Unreachable(akis_core::explain::Code::NotFound, _)
        ),
        "{e:?}"
    );

    unsafe { std::env::remove_var("AKIS_SSH_CONFIG") };
    assert_eq!(
        real_known_hosts(),
        before,
        "kullanıcının known_hosts'u değişti"
    );
}
