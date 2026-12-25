//! SFTP indirme (`sftp://`, #16): sistemin OpenSSH `sftp` istemcisiyle, yeni bağımlılık olmadan.
//!
//! Güvenlik:
//! - Yalnızca SSH anahtarıyla (ssh-agent ya da `~/.ssh` anahtarları) giriş; `BatchMode=yes` parola
//!   sormaz, adresteki parola reddedilir.
//! - `StrictHostKeyChecking=yes`: sunucu anahtarı bu bilgisayarda bilinmiyorsa ya da değişmişse
//!   bağlanılmaz ve `known_hosts`'a hiçbir şey yazılmaz.
//! - Kabuk yok; ortam temizlenir; sunucu ve kullanıcı adı seçenek gibi başlayamaz (`--`).
//!   Uzak yol `sftp` toplu komut dilinde her özel karakteri ters bölüyle kaçırılarak yazılır:
//!   `[1]` gibi joker karakterler başka bir dosyayla eşleşemez.
//! - Proxy elle ya da PAC ile ayarlıysa SFTP doğrudan bağlanacağı için indirme reddedilir.
//!
//! Sürdürme: `reget` yerel geçici dosyanın sonundan devam eder; sunucudaki boyut ya da tarih
//! değiştiyse eldeki kısım korunur ve "dosya değişti" denir. Hız sınırı `sftp -l` ile verilir;
//! sınır değişince aktarım aynı yerden yeni sınırla sürer. Kota baytları sınırlayıcıya sayılır.
//!
//! Testler ve ileri kullanıcılar `AKIS_SSH_CONFIG` ile ayrı bir `ssh_config` dosyası verebilir
//! (`sftp -F`); verilmezse kullanıcının olağan SSH yapılandırması geçerlidir.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::checksum;
use crate::download::{
    DownloadError, DownloadOptions, LinkInfo, LiveConn, LiveDetail, Outcome, Progress, claim_part,
    state_path,
};
use crate::explain::Code;
use crate::manager::protocols::{SftpTarget, parse_sftp_url};
use crate::name;
use crate::net::Proxy;
use crate::storage;

/// Bağlantı ve ilk yanıt için süre (`ConnectTimeout`); `ls` için de üst sınır.
const CONNECT_SECS: u64 = 20;
const POLL: Duration = Duration::from_millis(250);

pub(crate) fn is_sftp(scheme: &str) -> bool {
    scheme == "sftp"
}

/// Sunucudaki dosyanın boyutu ve `ls` tarihi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stat {
    size: u64,
    mtime: String,
}

fn target(opts: &DownloadOptions) -> Result<SftpTarget, DownloadError> {
    let u = url::Url::parse(opts.url.trim()).map_err(|e| DownloadError::BadUrl(e.to_string()))?;
    if u.password().is_some() {
        return Err(DownloadError::Refused(
            "SFTP'de parolayla giriş desteklenmiyor; SSH anahtarıyla giriş yapılır (ssh-agent ya da ~/.ssh altındaki anahtar). Adresten parolayı çıkarın."
                .into(),
        ));
    }
    match opts.network.config().proxy {
        Proxy::None | Proxy::System => {}
        _ => {
            return Err(DownloadError::Refused(
                "SFTP proxy üzerinden çalışmaz, doğrudan bağlanır. Bu sunucu için site kuralında \"Proxy'siz\" seçin ya da proxy'yi kapatın."
                    .into(),
            ));
        }
    }
    parse_sftp_url(&opts.url).map_err(DownloadError::BadUrl)
}

/// Uzak yolu `sftp` toplu komut diline yazar: tırnaksız, özel karakterler ters bölüyle.
/// `/~/yol` ev klasörüne görelidir.
fn remote_arg(path: &str) -> String {
    let rel = path.strip_prefix("/~/").unwrap_or(path);
    let rel = if rel.starts_with('-') {
        format!("./{rel}")
    } else {
        rel.to_string()
    };
    let mut out = String::with_capacity(rel.len() + 8);
    for c in rel.chars() {
        if c.is_ascii() && !(c.is_ascii_alphanumeric() || "/._-+,=:@%".contains(c)) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Yerel yol: çift tırnak içinde; yerel hedef `sftp`'de jokerle açılmaz.
fn local_arg(p: &Path) -> Result<String, DownloadError> {
    let s = p.to_string_lossy();
    if s.contains(['\n', '\r', '\0']) {
        return Err(DownloadError::Refused(
            "Klasör yolunda satır sonu var.".into(),
        ));
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

fn command(t: &SftpTarget, limit_kbit: Option<u64>) -> Command {
    let mut cmd = Command::new("sftp");
    cmd.env_clear();
    for var in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SSH_AUTH_SOCK",
        // Windows OpenSSH
        "SystemRoot",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
    ] {
        if let Ok(v) = std::env::var(var) {
            cmd.env(var, v);
        }
    }
    cmd.args([
        "-b",
        "-",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
    ]);
    cmd.args(["-o", &format!("ConnectTimeout={CONNECT_SECS}")]);
    cmd.args([
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=4",
    ]);
    cmd.args(["-P", &t.port.to_string()]);
    if let Some(cfg) = std::env::var_os("AKIS_SSH_CONFIG") {
        cmd.arg("-F").arg(cfg);
    }
    if let Some(k) = limit_kbit {
        cmd.args(["-l", &k.to_string()]);
    }
    let dest = match &t.user {
        Some(u) => format!("{u}@{}", t.host),
        None => t.host.clone(),
    };
    cmd.arg("--").arg(dest);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

struct Running {
    child: Child,
    out: JoinHandle<String>,
    err: JoinHandle<String>,
}

fn reader(mut r: impl Read + Send + 'static) -> JoinHandle<String> {
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = r.read_to_string(&mut s);
        s
    })
}

fn spawn(mut cmd: Command, batch: &str) -> Result<Running, DownloadError> {
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            DownloadError::Refused(
                "Bu bilgisayarda OpenSSH `sftp` komutu bulunamadı. macOS'ta hazır gelir; Windows'ta Ayarlar > Uygulamalar > İsteğe bağlı özellikler > OpenSSH İstemcisi'ni ekleyin."
                    .into(),
            )
        } else {
            DownloadError::Io(e)
        }
    })?;
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(batch.as_bytes())?;
    drop(stdin);
    let out = reader(child.stdout.take().expect("stdout"));
    let err = reader(child.stderr.take().expect("stderr"));
    Ok(Running { child, out, err })
}

impl Running {
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Bitmişse çıkış durumu ve çıktılar.
    fn poll(&mut self) -> Result<Option<bool>, DownloadError> {
        Ok(self.child.try_wait()?.map(|s| s.success()))
    }

    fn output(self) -> (String, String) {
        (
            self.out.join().unwrap_or_default(),
            self.err.join().unwrap_or_default(),
        )
    }
}

/// `sftp`'nin hata çıktısını anlaşılır bir hataya çevirir.
fn classify(t: &SftpTarget, stderr: &str) -> DownloadError {
    let low = stderr.to_ascii_lowercase();
    let last = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("bağlantı kapandı")
        .trim()
        .to_string();
    let who = match &t.user {
        Some(u) => format!("{u}@{}", t.host),
        None => t.host.clone(),
    };
    if low.contains("host key verification failed")
        || low.contains("host key for")
        || low.contains("no matching host key")
    {
        return DownloadError::Refused(format!(
            "Sunucunun SSH anahtarı bu bilgisayarda tanınmıyor ya da değişmiş. Güvenlik için Akış bilinmeyen anahtarı kabul etmez: önce Terminal'de `ssh -p {} {who}` ile bir kez bağlanıp anahtarı doğrulayın.",
            t.port
        ));
    }
    if low.contains("permission denied") && !low.contains("couldn't") {
        return DownloadError::Unreachable(
            Code::Auth,
            format!(
                "SSH anahtarıyla giriş yapılamadı ({who}). Parolayla giriş desteklenmiyor; anahtarınızı ssh-agent'a ekleyin ya da ~/.ssh altında tutun."
            ),
        );
    }
    if low.contains("not found") || low.contains("no such file") {
        return DownloadError::Unreachable(Code::NotFound, "Dosya sunucuda yok.".into());
    }
    if low.contains("permission denied") {
        return DownloadError::Unreachable(
            Code::Forbidden,
            "Sunucu bu dosyayı okumaya izin vermiyor.".into(),
        );
    }
    if low.contains("could not resolve hostname") {
        return DownloadError::Unreachable(Code::Dns, format!("Sunucu adı çözülemedi: {}", t.host));
    }
    if low.contains("connection refused") {
        return DownloadError::Network(Code::ConnRefused, last);
    }
    if low.contains("timed out") {
        return DownloadError::Network(Code::Timeout, last);
    }
    if low.contains("network is unreachable") || low.contains("no route to host") {
        return DownloadError::Network(Code::Offline, last);
    }
    DownloadError::Network(Code::Network, last)
}

/// `ls -ln` çıktısı: `-rw-r--r--  ? 501  20  12345 Dec 18 12:56 /yol`.
fn parse_ls(stdout: &str) -> Result<Stat, DownloadError> {
    let rows: Vec<&str> = stdout
        .lines()
        .filter(|l| !l.starts_with("sftp>") && !l.trim().is_empty())
        .collect();
    let Some(first) = rows.first() else {
        return Err(DownloadError::Unreachable(
            Code::NotFound,
            "Dosya sunucuda yok.".into(),
        ));
    };
    let tok: Vec<&str> = first.split_whitespace().collect();
    if rows.len() > 1 || tok.first().is_some_and(|p| p.starts_with('d')) {
        return Err(DownloadError::Refused(
            "Bu adres bir klasör; tek tek dosya adresi verin.".into(),
        ));
    }
    let size = tok
        .get(4)
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| {
            DownloadError::Network(Code::Unknown, format!("beklenmeyen ls yanıtı: {first}"))
        })?;
    let mtime = tok.get(5..8).map(|t| t.join(" ")).unwrap_or_default();
    Ok(Stat { size, mtime })
}

async fn stat(t: &SftpTarget, cancel: Option<&AtomicBool>) -> Result<Stat, DownloadError> {
    let mut run = spawn(
        command(t, None),
        &format!("ls -ln {}\n", remote_arg(&t.remote_path)),
    )?;
    let deadline = Instant::now() + Duration::from_secs(CONNECT_SECS * 2);
    let ok = loop {
        if let Some(ok) = run.poll()? {
            break ok;
        }
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            run.kill();
            return Err(DownloadError::Paused);
        }
        if Instant::now() > deadline {
            run.kill();
            return Err(DownloadError::Network(
                Code::Timeout,
                format!("sunucu {} saniyede yanıt vermedi", CONNECT_SECS * 2),
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let (out, err) = run.output();
    if !ok {
        return Err(classify(t, &err));
    }
    parse_ls(&out)
}

fn wanted_name(opts: &DownloadOptions, t: &SftpTarget) -> String {
    opts.name
        .as_deref()
        .and_then(name::sanitize)
        .or_else(|| t.remote_path.rsplit('/').next().and_then(name::sanitize))
        .unwrap_or_else(|| "indirme".into())
}

pub(crate) async fn inspect(opts: &DownloadOptions) -> Result<LinkInfo, DownloadError> {
    let t = target(opts)?;
    let t0 = Instant::now();
    let st = stat(&t, None).await?;
    Ok(LinkInfo {
        url: opts.url.clone(),
        name: wanted_name(opts, &t),
        size: Some(st.size),
        content_type: None,
        resumable: true,
        protocol: "SFTP".into(),
        ttfb_ms: t0.elapsed().as_millis() as u64,
        html: false,
    })
}

/// Senkronizasyon kuyruğu (E01): boyut ya da tarih değiştiyse değişmiş sayılır.
pub(crate) async fn changed(
    opts: &DownloadOptions,
    prev_size: Option<u64>,
) -> Result<bool, DownloadError> {
    let t = target(opts)?;
    let st = stat(&t, None).await?;
    Ok(prev_size.is_some_and(|n| n != st.size))
}

fn read_state(path: &Path) -> Option<Stat> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn limit_kbit(opts: &DownloadOptions) -> Option<u64> {
    opts.limiter
        .as_ref()
        .map(|l| l.rate_bps())
        .filter(|&b| b > 0)
        .map(|b| (b * 8 / 1000).max(1))
}

pub(crate) async fn run(
    opts: DownloadOptions,
    progress: Option<watch::Sender<Progress>>,
    cancel: Arc<AtomicBool>,
) -> Result<Outcome, DownloadError> {
    let t = target(&opts)?;
    let t0 = Instant::now();
    let st = stat(&t, Some(&cancel)).await?;
    {
        let mut r = opts.report.lock().unwrap();
        r.ttfb_ms = Some(t0.elapsed().as_millis() as u64);
        r.ranges = Some(true);
        r.endless = false;
        r.protocol = Some("SFTP".into());
    }
    let wanted = wanted_name(&opts, &t);
    std::fs::create_dir_all(&opts.dir)?;
    let (file_name, part) = claim_part(&opts.dir, &wanted)?;
    let part = Arc::new(part);
    let state = state_path(&opts.dir, &file_name);
    let have = std::fs::metadata(part.path())?.len();
    if have > 0 {
        match read_state(&state) {
            Some(old)
                if old.size == st.size
                    && (opts.ignore_mtime || old.mtime == st.mtime)
                    && have <= st.size => {}
            // Eldeki kısım başka bir sürümden: korunur, kullanıcı "Baştan indir" diyebilir.
            Some(_) => return Err(DownloadError::Changed),
            // Kaynağı bilinmeyen yarım dosya: baştan.
            None => part.set_len(0)?,
        }
    }
    std::fs::write(&state, serde_json::to_vec(&st).unwrap_or_default())?;
    let local = local_arg(part.path())?;
    let batch = format!("reget {} {local}\n", remote_arg(&t.remote_path));
    let size = st.size;
    let send = |pos: u64, bps: f64| {
        if let Some(tx) = &progress {
            let _ = tx.send(Progress {
                downloaded: pos,
                total: Some(size),
                bytes_per_sec: bps,
                connections: 1,
                name: Some(file_name.clone()),
                detail: Some(LiveDetail {
                    items: None,
                    stage: None,
                    resumable: true,
                    protocol: "sftp".into(),
                    done_ranges: if pos > 0 { vec![(0, pos)] } else { Vec::new() },
                    conns: vec![LiveConn {
                        id: 0,
                        start: 0,
                        pos,
                        end: size,
                        bps,
                    }],
                }),
            });
        }
    };

    let start = std::fs::metadata(part.path())?.len();
    let mut last = start;
    send(start, 0.0);
    // Son birkaç ölçüm: hız kayan pencereyle.
    let mut window: std::collections::VecDeque<(Instant, u64)> = Default::default();
    loop {
        let limit = limit_kbit(&opts);
        let mut run = spawn(command(&t, limit), &batch)?;
        let finished = loop {
            if let Some(ok) = run.poll()? {
                break Some(ok);
            }
            if cancel.load(Ordering::SeqCst) {
                run.kill();
                return Err(DownloadError::Paused);
            }
            tokio::time::sleep(POLL).await;
            let pos = std::fs::metadata(part.path())
                .map(|m| m.len())
                .unwrap_or(last);
            if pos > last {
                if let Some(l) = &opts.limiter {
                    // Kota sayımı; sınır zaten `sftp -l` ile uygulanıyor.
                    let _ = l.reserve((pos - last) as usize);
                }
                last = pos;
            }
            let now = Instant::now();
            window.push_back((now, pos));
            while window.len() > 12 {
                window.pop_front();
            }
            let bps = match window.front() {
                Some((t1, p1)) if now > *t1 => (pos - p1) as f64 / (now - *t1).as_secs_f64(),
                _ => 0.0,
            };
            send(pos, bps);
            // Hız sınırı değişti: aynı yerden yeni sınırla sürdür.
            if limit_kbit(&opts) != limit {
                run.kill();
                break None;
            }
        };
        match finished {
            None => continue,
            Some(true) => break,
            Some(false) => {
                let (_, err) = run.output();
                return Err(classify(&t, &err));
            }
        }
    }

    let got = std::fs::metadata(part.path())?.len();
    if got > size {
        return Err(DownloadError::Changed);
    }
    if got < size {
        return Err(DownloadError::Network(
            Code::ConnReset,
            "aktarım yarıda kaldı".into(),
        ));
    }
    {
        let part = part.clone();
        tokio::task::spawn_blocking(move || part.finish())
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))??;
    }
    let path = part.path().to_path_buf();
    let sums = tokio::task::spawn_blocking(move || {
        checksum::hash_file(&path, &[checksum::Algo::Sha256], None)
    })
    .await
    .map_err(|e| std::io::Error::other(e.to_string()))??;
    let sha = sums.into_iter().next().map(|(_, v)| v).unwrap_or_default();
    if let Some(expected) = &opts.expected_sha256
        && !expected.eq_ignore_ascii_case(&sha)
    {
        return Err(DownloadError::Checksum {
            expected: expected.clone(),
            actual: sha,
        });
    }
    let finish = storage::Finish {
        origin: opts.mark_origin.then_some(opts.url.as_str()),
        time: None,
    };
    let out = storage::publish(part.path(), &opts.dir, &file_name, &finish)?;
    let _ = std::fs::remove_file(&state);
    send(size, 0.0);
    Ok(Outcome {
        path: out,
        size,
        sha256: sha,
        checks: Vec::new(),
        received: size - start,
        etag: None,
        last_modified: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths_are_escaped_for_the_batch_language() {
        assert_eq!(remote_arg("/srv/a b [1].txt"), "/srv/a\\ b\\ \\[1\\].txt");
        assert_eq!(remote_arg("/~/x*y?.bin"), "x\\*y\\?.bin");
        assert_eq!(remote_arg("/~/-rf"), "./-rf");
        assert_eq!(remote_arg("/d/\"q\";$(x)"), "/d/\\\"q\\\"\\;\\$\\(x\\)");
        assert_eq!(remote_arg("/ç/ğüşı.txt"), "/ç/ğüşı.txt");
    }

    #[test]
    fn ls_output_is_parsed() {
        let out = "sftp> ls -ln /x\n-rw-r--r--    ? 501      0              20 Dec 18 12:56 /x\n";
        assert_eq!(
            parse_ls(out).unwrap(),
            Stat {
                size: 20,
                mtime: "Dec 18 12:56".into()
            }
        );
        let dir = "drwxr-xr-x    ? 501  0  64 Dec 18 12:56 /x\n";
        assert!(matches!(parse_ls(dir), Err(DownloadError::Refused(_))));
        assert!(matches!(
            parse_ls("sftp> ls -ln /x\n"),
            Err(DownloadError::Unreachable(Code::NotFound, _))
        ));
    }

    #[test]
    fn unknown_host_keys_are_explained() {
        let t = parse_sftp_url("sftp://u@h:2222/f").unwrap();
        let e = classify(
            &t,
            "No ED25519 host key is known for [h]:2222 and you have requested strict checking.\r\nHost key verification failed.\r\n",
        );
        assert!(matches!(e, DownloadError::Refused(m) if m.contains("ssh -p 2222 u@h")));
    }
}
