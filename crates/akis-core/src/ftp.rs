//! FTP / FTPS indirme (A14).
//!
//! - `ftp://`: önce `AUTH TLS` denenir; sunucu desteklemezse yalnızca şifresiz bağlantıya
//!   izin verildiyse şifresiz sürer (parola açık gider; HTTP ile aynı ayar).
//! - `ftpes://`: `AUTH TLS` zorunlu. `ftps://`: bağlanır bağlanmaz TLS (990).
//! - Kimlik: adresteki `kullanıcı:parola`, yoksa site girişi (`Authorization: Basic`), yoksa
//!   anonim. Parola günlüğe, devam bilgisine ve "Nereden" işaretine yazılmaz.
//! - Yol: RFC 1738; `/a/b` giriş klasörüne göre `a/b`, `/%2Fa/b` kökten `/a/b`.
//! - Veri bağlantısı: EPSV, olmazsa PASV (sunucunun bildirdiği IP değil, denetim bağlantısının
//!   adresi kullanılır: NAT arkasındaki sunucu ve FTP sıçratma saldırısına karşı). PASV kapalıysa
//!   etkin kip (EPRT / PORT; proxy üzerinden olmaz).
//! - Çok bağlantı: her bağlantı ayrı oturum, `REST` + `RETR`; segment bitince `ABOR`. Sunucu
//!   fazla oturumu `421` ile reddederse açık olanlarla sürer.
//! - Devam: boyut (`SIZE`) ve değişiklik zamanı (`MDTM`) önceki çalışmayla aynı olmalı.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use rustls::pki_types::ServerName;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_rustls::TlsConnector;

use crate::checksum;
use crate::download::{
    Checkpoint, DownloadError, DownloadOptions, LinkInfo, LiveConn, LiveDetail, Outcome, Progress,
    ResumeState, claim_part, save_resume, state_path,
};
use crate::explain::Code;
use crate::name;
use crate::net::Network;
use crate::planner::{Assignment, PlanConfig, Planner, SegId};
use crate::storage::{self, PartFile};
use crate::tcp::Route;

/// FTP sunucuları çoğunlukla IP başına 2–5 oturuma izin verir.
pub const MAX_SESSIONS: usize = 4;
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
/// Veri bağlantısı bu kadar susarsa bırakılıp yeniden açılır.
const IDLE: Duration = Duration::from_secs(45);
const RETRIES: usize = 4;
const BUF: usize = 256 << 10;

pub fn is_ftp(scheme: &str) -> bool {
    matches!(scheme, "ftp" | "ftps" | "ftpes")
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> Io for T {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `ftp://`: TLS varsa kullan.
    Auto,
    /// `ftpes://`: AUTH TLS zorunlu.
    Explicit,
    /// `ftps://`: baştan TLS.
    Implicit,
}

#[derive(Debug, Clone)]
struct Target {
    mode: Mode,
    host: String,
    port: u16,
    user: String,
    pass: String,
    path: String,
    /// Parolasız adres (işaret, devam bilgisi, günlük).
    public: String,
    name: Option<String>,
}

fn decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

impl Target {
    fn parse(raw: &str, headers: &[(String, String)]) -> Result<Self, DownloadError> {
        Self::parse_inner(raw, headers, false)
    }

    fn parse_dir(raw: &str, headers: &[(String, String)]) -> Result<Self, DownloadError> {
        Self::parse_inner(raw, headers, true)
    }

    fn parse_inner(
        raw: &str,
        headers: &[(String, String)],
        allow_dir: bool,
    ) -> Result<Self, DownloadError> {
        let url = url::Url::parse(raw).map_err(|e| DownloadError::BadUrl(e.to_string()))?;
        let (mode, default_port) = match url.scheme() {
            "ftp" => (Mode::Auto, 21),
            "ftpes" => (Mode::Explicit, 21),
            "ftps" => (Mode::Implicit, 990),
            s => return Err(DownloadError::BadUrl(format!("desteklenmeyen şema: {s}"))),
        };
        let host = url
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| DownloadError::BadUrl("sunucu adı eksik".into()))?
            .trim_matches(['[', ']'])
            .to_string();
        // RFC 1738: bölümler ayrı ayrı çözülür; `%2F` ile başlayan yol köktendir.
        let path = url
            .path()
            .trim_start_matches('/')
            .split('/')
            .map(decode)
            .collect::<Vec<_>>()
            .join("/");
        if !allow_dir && (path.is_empty() || path.ends_with('/')) {
            return Err(DownloadError::BadUrl("adres bir dosya göstermiyor".into()));
        }
        if path.contains(['\r', '\n']) {
            return Err(DownloadError::BadUrl("yolda satır sonu olamaz".into()));
        }
        let (mut user, mut pass) = (decode(url.username()), url.password().map(decode));
        if user.is_empty()
            && let Some((u, p)) = basic_from(headers)
        {
            (user, pass) = (u, Some(p));
        }
        if user.is_empty() {
            (user, pass) = ("anonymous".into(), Some("anonymous@".into()));
        }
        if user.contains(['\r', '\n']) || pass.as_deref().is_some_and(|p| p.contains(['\r', '\n']))
        {
            return Err(DownloadError::BadUrl(
                "kullanıcı adında ya da parolada satır sonu".into(),
            ));
        }
        let mut public = url.clone();
        let _ = public.set_password(None);
        public.set_fragment(None);
        Ok(Target {
            mode,
            host,
            port: url.port().unwrap_or(default_port),
            user,
            pass: pass.unwrap_or_default(),
            name: path.rsplit('/').next().and_then(name::sanitize),
            path,
            public: public.into(),
        })
    }
}

/// Site girişinden gelen `Authorization: Basic …` değeri.
fn basic_from(headers: &[(String, String)]) -> Option<(String, String)> {
    let v = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))?
        .1
        .trim();
    let b = v
        .strip_prefix("Basic ")
        .or_else(|| v.strip_prefix("basic "))?;
    let text = String::from_utf8(crate::links::base64_decode(b.trim())?).ok()?;
    let (u, p) = text.split_once(':')?;
    Some((u.to_string(), p.to_string()))
}

/// Oturum açılırken ya da aktarımda olan; `TooMany` fazla oturum reddidir (421).
#[derive(Debug)]
enum Fail {
    TooMany(String),
    Error(DownloadError),
}

impl From<DownloadError> for Fail {
    fn from(e: DownloadError) -> Self {
        Fail::Error(e)
    }
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Fail::Error(net_io(e))
    }
}

impl Fail {
    fn into_error(self) -> DownloadError {
        match self {
            Fail::TooMany(t) => DownloadError::Network(
                Code::RateLimited,
                format!("FTP sunucusu yeni oturum kabul etmiyor (421 {t})"),
            ),
            Fail::Error(e) => e,
        }
    }
}

/// Ağ (denetim / veri bağlantısı) hatası: disk hatası sayılmaz.
fn net_io(e: io::Error) -> DownloadError {
    use io::ErrorKind as K;
    let code = match e.kind() {
        K::TimedOut => Code::Timeout,
        K::ConnectionRefused => Code::ConnRefused,
        K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof => {
            Code::ConnReset
        }
        _ => Code::Network,
    };
    let msg = e.to_string();
    if msg.contains("proxy") || msg.contains("SOCKS") {
        DownloadError::Unreachable(Code::Proxy, msg)
    } else if msg.contains("bağdaştırıcı") {
        DownloadError::Unreachable(Code::Interface, msg)
    } else if msg.contains("ad çözülemedi") {
        DownloadError::Unreachable(Code::Dns, msg)
    } else {
        DownloadError::Network(code, msg)
    }
}

fn tls_error(e: io::Error) -> DownloadError {
    let msg = e.to_string();
    let code = if msg.contains("Expired") || msg.contains("NotValidYet") {
        Code::CertTime
    } else {
        Code::Cert
    };
    DownloadError::Unreachable(
        code,
        format!("FTP sunucusunun sertifikası doğrulanamadı ({msg})"),
    )
}

/// Sunucu yanıtından hata.
fn reply_error(code: u16, text: &str) -> Fail {
    let t = text.trim();
    match code {
        421 => Fail::TooMany(t.to_string()),
        530 => Fail::Error(DownloadError::Status(401)),
        550 => Fail::Error(DownloadError::Status(404)),
        400..=499 => Fail::Error(DownloadError::Network(
            Code::Server,
            format!("FTP {code}: {t}"),
        )),
        _ => Fail::Error(DownloadError::Unreachable(
            Code::Http,
            format!("FTP {code}: {t}"),
        )),
    }
}

struct Session {
    r: BufReader<Box<dyn Io>>,
    t: Arc<Target>,
    net: Network,
    tls: Option<(TlsConnector, ServerName<'static>)>,
    local_ip: IpAddr,
    proxied: bool,
    passive: bool,
}

/// Oturumun ortak ayarları.
#[derive(Clone)]
struct Setup {
    t: Arc<Target>,
    net: Network,
    tls: Arc<rustls::ClientConfig>,
    allow_plain: bool,
    passive: bool,
}

impl Setup {
    fn server_name(&self) -> Result<ServerName<'static>, DownloadError> {
        ServerName::try_from(self.t.host.clone())
            .map_err(|_| DownloadError::BadUrl("sunucu adı geçersiz".into()))
    }

    async fn open(&self) -> Result<Session, Fail> {
        let mut s = self.secure().await?;
        if s.tls.is_some() {
            s.expect("PBSZ 0", &[200]).await?;
            s.expect("PROT P", &[200]).await?;
        }
        let user = format!("USER {}", self.t.user);
        match s.cmd(&user).await? {
            (230, _) => {}
            (331 | 332, _) => {
                let pass = format!("PASS {}", self.t.pass);
                match s.cmd(&pass).await? {
                    (230 | 202, _) => {}
                    (code, text) => return Err(reply_error(code, &text)),
                }
            }
            (code, text) => return Err(reply_error(code, &text)),
        }
        s.expect("TYPE I", &[200]).await?;
        Ok(s)
    }

    /// Bağlanır, karşılamayı okur, TLS'e geçer (girişten önceki kısım).
    async fn secure(&self) -> Result<Session, Fail> {
        let (sock, route) = self.net.connect_tcp(&self.t.host, self.t.port).await?;
        let local_ip = sock.local_addr()?.ip();
        let connector = TlsConnector::from(self.tls.clone());
        let name = self.server_name()?;
        let ctl: Box<dyn Io> = if self.t.mode == Mode::Implicit {
            Box::new(
                connector
                    .connect(name.clone(), sock)
                    .await
                    .map_err(tls_error)?,
            )
        } else {
            Box::new(sock)
        };
        let mut s = Session {
            r: BufReader::new(ctl),
            t: self.t.clone(),
            net: self.net.clone(),
            tls: None,
            local_ip,
            proxied: route != Route::Direct,
            passive: self.passive,
        };
        let (code, text) = s.reply().await?;
        if code != 220 {
            return Err(reply_error(code, &text));
        }
        if self.t.mode == Mode::Implicit {
            s.tls = Some((connector, name));
        } else {
            let (code, text) = s.cmd("AUTH TLS").await?;
            if code == 234 {
                let inner = std::mem::replace(&mut s.r, BufReader::new(Box::new(empty::EmptyRw)));
                let tls = connector
                    .connect(name.clone(), inner.into_inner())
                    .await
                    .map_err(tls_error)?;
                s.r = BufReader::new(Box::new(tls));
                s.tls = Some((connector, name));
            } else if self.t.mode == Mode::Explicit {
                return Err(Fail::Error(DownloadError::Unreachable(
                    Code::Insecure,
                    format!(
                        "sunucu şifreli FTP (AUTH TLS) desteklemiyor ({code} {})",
                        text.trim()
                    ),
                )));
            } else if !self.allow_plain {
                return Err(Fail::Error(DownloadError::InsecureRefused));
            }
        }
        Ok(s)
    }
}

/// FTPS sunucusunun uç sertifikası (C08 onay penceresi için). Giriş yapılmaz.
pub(crate) async fn certificate(
    network: &Network,
    url: &str,
) -> Result<crate::net::CertCheck, String> {
    let t = Target::parse(url, &[]).map_err(|e| e.to_string())?;
    let seen: crate::net::Seen = Arc::new(Mutex::new(None));
    let st = Setup {
        tls: crate::net::ftp_tls_seen(seen.clone()).map_err(|e| e.to_string())?,
        t: Arc::new(t),
        net: network.clone(),
        allow_plain: false,
        passive: true,
    };
    let res = ::tokio::time::timeout(Duration::from_secs(20), st.secure())
        .await
        .map_err(|_| "20 saniyede yanıt gelmedi".to_string())?;
    let sha = seen
        .lock()
        .unwrap()
        .as_deref()
        .map(|der| hex::encode(<sha2::Sha256 as sha2::Digest>::digest(der)));
    let host = st.t.host.clone();
    let res = match res {
        Ok(mut s) => {
            let _ = s.send("QUIT").await;
            Ok(())
        }
        Err(e) => Err(e.into_error().to_string()),
    };
    match (sha, res) {
        (Some(sha256), Ok(())) => Ok(crate::net::CertCheck {
            host,
            sha256,
            valid: true,
            error: None,
        }),
        (Some(sha256), Err(e)) => Ok(crate::net::CertCheck {
            host,
            sha256,
            valid: false,
            error: Some(e),
        }),
        (None, Err(e)) => Err(e),
        (None, Ok(())) => Err("sunucu şifreli FTP (AUTH TLS) desteklemiyor".into()),
    }
}

/// Denetim akışı TLS'e taşınırken yerinde duran boş akış.
mod empty {
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    pub struct EmptyRw;
    impl AsyncRead for EmptyRw {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    impl AsyncWrite for EmptyRw {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            b: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Poll::Ready(Ok(b.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
}

enum Pending {
    Connected(Box<dyn Io>),
    Listening(TcpListener),
}

impl Session {
    async fn reply(&mut self) -> Result<(u16, String), Fail> {
        let read = async {
            let mut first = String::new();
            if self.r.read_line(&mut first).await? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "FTP sunucusu bağlantıyı kapattı",
                ));
            }
            let code: u16 = first.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| {
                io::Error::other(format!("FTP yanıtı anlaşılmadı: {}", first.trim()))
            })?;
            let mut text = first.get(4..).unwrap_or("").to_string();
            if first.as_bytes().get(3) == Some(&b'-') {
                let end = format!("{code} ");
                loop {
                    let mut line = String::new();
                    if self.r.read_line(&mut line).await? == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "FTP yanıtı yarım kaldı",
                        ));
                    }
                    if text.len() < 16 << 10 {
                        text.push_str(&line);
                    }
                    if line.starts_with(&end) {
                        break;
                    }
                }
            }
            Ok((code, text))
        };
        Ok(::tokio::time::timeout(REPLY_TIMEOUT, read)
            .await
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "FTP sunucusu 30 saniyede yanıt vermedi",
                )
            })??)
    }

    async fn send(&mut self, line: &str) -> Result<(), Fail> {
        let w = self.r.get_mut();
        w.write_all(format!("{line}\r\n").as_bytes()).await?;
        w.flush().await?;
        Ok(())
    }

    async fn cmd(&mut self, line: &str) -> Result<(u16, String), Fail> {
        self.send(line).await?;
        self.reply().await
    }

    async fn expect(&mut self, line: &str, ok: &[u16]) -> Result<String, Fail> {
        let (code, text) = self.cmd(line).await?;
        if ok.contains(&code) {
            Ok(text)
        } else {
            Err(reply_error(code, &text))
        }
    }

    async fn size(&mut self) -> Result<Option<u64>, Fail> {
        let path = self.t.path.clone();
        match self.cmd(&format!("SIZE {path}")).await? {
            (213, t) => Ok(t.trim().parse().ok()),
            (550, t) if !t.to_ascii_lowercase().contains("ascii") => {
                Err(Fail::Error(DownloadError::Status(404)))
            }
            _ => Ok(None),
        }
    }

    async fn mdtm(&mut self) -> Result<Option<String>, Fail> {
        let path = self.t.path.clone();
        match self.cmd(&format!("MDTM {path}")).await? {
            (213, t) => Ok(Some(t.trim().to_string()).filter(|t| t.len() >= 14)),
            _ => Ok(None),
        }
    }

    async fn data(&mut self) -> Result<Pending, Fail> {
        if self.passive {
            let port = match self.cmd("EPSV").await? {
                (229, t) => t.split('|').nth(3).and_then(|p| p.parse::<u16>().ok()),
                _ => None,
            };
            let port = match port {
                Some(p) => p,
                None => {
                    let t = self.expect("PASV", &[227]).await?;
                    let nums: Vec<u16> = t
                        .split(|c: char| !c.is_ascii_digit())
                        .filter_map(|x| x.parse().ok())
                        .collect();
                    // Yanıttaki son altı sayı: h1,h2,h3,h4,p1,p2. IP kullanılmaz.
                    let n = nums.len();
                    if n < 6 || nums[n - 2] > 255 || nums[n - 1] > 255 {
                        return Err(Fail::Error(DownloadError::Network(
                            Code::Network,
                            "FTP PASV yanıtı anlaşılmadı".into(),
                        )));
                    }
                    nums[n - 2] * 256 + nums[n - 1]
                }
            };
            let (s, _) = self.net.connect_tcp(&self.t.host, port).await?;
            Ok(Pending::Connected(Box::new(s)))
        } else {
            if self.proxied {
                return Err(Fail::Error(DownloadError::Unreachable(
                    Code::Proxy,
                    "etkin kip (PASV kapalı) proxy üzerinden çalışmaz".into(),
                )));
            }
            let l = TcpListener::bind((self.local_ip, 0)).await?;
            let p = l.local_addr()?.port();
            match self.local_ip {
                IpAddr::V4(ip) => {
                    let o = ip.octets();
                    let line = format!(
                        "PORT {},{},{},{},{},{}",
                        o[0],
                        o[1],
                        o[2],
                        o[3],
                        p >> 8,
                        p & 255
                    );
                    self.expect(&line, &[200]).await?;
                }
                IpAddr::V6(ip) => {
                    self.expect(&format!("EPRT |2|{ip}|{p}|"), &[200]).await?;
                }
            }
            Ok(Pending::Listening(l))
        }
    }

    /// `offset`'ten başlayan veri akışı.
    async fn retr(&mut self, offset: u64) -> Result<Box<dyn Io>, Fail> {
        let pending = self.data().await?;
        if offset > 0 {
            self.expect(&format!("REST {offset}"), &[350]).await?;
        }
        let path = self.t.path.clone();
        let (code, text) = self.cmd(&format!("RETR {path}")).await?;
        if !(code == 125 || code == 150) {
            return Err(reply_error(code, &text));
        }
        let raw: Box<dyn Io> = match pending {
            Pending::Connected(s) => s,
            Pending::Listening(l) => {
                let (s, peer) = ::tokio::time::timeout(Duration::from_secs(20), l.accept())
                    .await
                    .map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::TimedOut,
                            "sunucu veri bağlantısı açmadı (etkin kip)",
                        )
                    })??;
                // Etkin kipte yalnızca sunucunun kendisi bağlanabilir.
                if !self.net_ip_matches(peer.ip()).await {
                    return Err(Fail::Error(DownloadError::Network(
                        Code::Network,
                        "veri bağlantısı başka bir adresten geldi; reddedildi".into(),
                    )));
                }
                Box::new(s)
            }
        };
        Ok(match &self.tls {
            Some((c, name)) => Box::new(c.connect(name.clone(), raw).await.map_err(tls_error)?),
            None => raw,
        })
    }

    async fn net_ip_matches(&self, ip: IpAddr) -> bool {
        if let Ok(h) = self.t.host.parse::<IpAddr>() {
            return h == ip;
        }
        self.net
            .resolve(&self.t.host)
            .await
            .map(|ips| ips.contains(&ip))
            .unwrap_or(false)
    }

    /// Aktarım sonu yanıtı (226).
    async fn done(&mut self) -> Result<(), Fail> {
        match self.reply().await? {
            (code, _) if (200..300).contains(&code) => Ok(()),
            (code, text) => Err(reply_error(code, &text)),
        }
    }

    /// Yarım aktarımı keser; oturum yeniden kullanılabilir kalır. ABOR'un yanıtları sunucuya
    /// göre değişir (426 + 226, yalnızca 225 …): ardından gönderilen NOOP'un yanıtına kadar okunur.
    async fn abort(&mut self) -> Result<(), Fail> {
        self.send("ABOR").await?;
        self.send("NOOP").await?;
        loop {
            let (code, _) = self.reply().await?;
            if code == 200 {
                return Ok(());
            }
        }
    }
}

/// `YYYYMMDDHHMMSS` (UTC) → zaman.
fn mdtm_time(m: &str) -> Option<SystemTime> {
    let d = |a: usize, b: usize| m.get(a..b)?.parse::<i32>().ok();
    let ts = jiff::civil::date(d(0, 4)? as i16, d(4, 6)? as i8, d(6, 8)? as i8)
        .at(d(8, 10)? as i8, d(10, 12)? as i8, d(12, 14)? as i8, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp();
    let secs = u64::try_from(ts.as_second()).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
}

fn setup(opts: &DownloadOptions) -> Result<Setup, DownloadError> {
    let t = Target::parse(&opts.url, &opts.headers)?;
    let tls = crate::net::ftp_tls(&opts.trusted_certs).map_err(crate::download::net_error)?;
    Ok(Setup {
        t: Arc::new(t),
        net: opts.network.clone(),
        tls,
        allow_plain: opts.allow_insecure_http,
        passive: !opts.ftp_active,
    })
}

/// Bilgi sorgusu: boyut ve sürdürülebilirlik.
pub(crate) async fn inspect(opts: &DownloadOptions) -> Result<LinkInfo, DownloadError> {
    let st = setup(opts)?;
    let t0 = Instant::now();
    let mut s = st.open().await.map_err(Fail::into_error)?;
    let size = s.size().await.map_err(Fail::into_error)?;
    let ttfb_ms = t0.elapsed().as_millis() as u64;
    let resumable = match size {
        Some(_) => matches!(s.cmd("REST 0").await, Ok((350, _))),
        None => false,
    };
    let _ = s.send("QUIT").await;
    let name = opts
        .name
        .as_deref()
        .and_then(name::sanitize)
        .or_else(|| st.t.name.clone())
        .unwrap_or_else(|| "indirme".into());
    Ok(LinkInfo {
        url: st.t.public.clone(),
        name,
        size,
        content_type: None,
        resumable,
        protocol: if s.tls.is_some() { "FTPS" } else { "FTP" }.into(),
        ttfb_ms,
        html: false,
    })
}

struct Shared {
    st: Setup,
    planner: Arc<Mutex<Planner>>,
    part: Arc<PartFile>,
    received: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    rates: Mutex<HashMap<SegId, (Instant, u64)>>,
    live: AtomicUsize,
    peak: AtomicUsize,
    limit: Mutex<Option<usize>>,
    last_error: Mutex<Option<DownloadError>>,
}

impl Shared {
    fn rate(&self, seg: SegId) -> f64 {
        self.rates
            .lock()
            .unwrap()
            .get(&seg)
            .map(|(t, n)| *n as f64 / t.elapsed().as_secs_f64().max(1e-3))
            .unwrap_or(0.0)
    }
}

enum Opened {
    Ok(Box<Session>),
    Retry,
    Stop,
}

/// Yeni oturum. Sunucu fazla oturumu reddederse (421) sınır kaydedilir, açık olanlarla sürülür.
async fn open_for(sh: &Shared, first: bool, failures: &mut usize) -> Opened {
    match sh.st.open().await {
        Ok(s) => Opened::Ok(Box::new(s)),
        Err(Fail::TooMany(_)) if !first || sh.live.load(Ordering::SeqCst) > 0 => {
            let live = sh.live.load(Ordering::SeqCst).max(1);
            sh.limit.lock().unwrap().get_or_insert(live);
            Opened::Stop
        }
        Err(e) => {
            *failures += 1;
            let e = e.into_error();
            let permanent = matches!(
                e,
                DownloadError::Status(_)
                    | DownloadError::Unreachable(..)
                    | DownloadError::InsecureRefused
                    | DownloadError::BadUrl(_)
            );
            *sh.last_error.lock().unwrap() = Some(e);
            if permanent || *failures > RETRIES {
                return Opened::Stop;
            }
            ::tokio::time::sleep(Duration::from_millis(500 * *failures as u64)).await;
            Opened::Retry
        }
    }
}

/// Bir bağlantının döngüsü: iş al, aktar, bitince yenisini al. İşi olmayan yeni bağlantı
/// önce oturum açar, sonra iş ister: giriş sürerken başkasının payı boşta beklemesin.
async fn worker(
    sh: Arc<Shared>,
    mut sess: Option<Session>,
    mut next: Option<Assignment>,
    first: bool,
) {
    let mut failures = 0;
    let mut counted = false;
    loop {
        if sh.cancel.load(Ordering::Relaxed) {
            if let Some(a) = next {
                sh.planner.lock().unwrap().abort(a.seg);
            }
            break;
        }
        if sess.is_none() && next.is_none() {
            match open_for(&sh, first, &mut failures).await {
                Opened::Ok(s) => sess = Some(*s),
                Opened::Retry => continue,
                Opened::Stop => break,
            }
        }
        let asg = match next.take() {
            Some(a) => a,
            None => {
                let pick = { sh.planner.lock().unwrap().next(|s| sh.rate(s)) };
                match pick {
                    Some(a) => a,
                    None => break,
                }
            }
        };
        let mut s = match sess.take() {
            Some(s) => s,
            None => match open_for(&sh, first, &mut failures).await {
                Opened::Ok(s) => *s,
                Opened::Retry => {
                    sh.planner.lock().unwrap().abort(asg.seg);
                    continue;
                }
                Opened::Stop => {
                    sh.planner.lock().unwrap().abort(asg.seg);
                    break;
                }
            },
        };
        if !counted {
            counted = true;
            let n = sh.live.fetch_add(1, Ordering::SeqCst) + 1;
            sh.peak.fetch_max(n, Ordering::SeqCst);
        }
        sh.rates
            .lock()
            .unwrap()
            .insert(asg.seg, (Instant::now(), 0));
        match transfer(&sh, &mut s, asg).await {
            Ok(keep) => {
                failures = 0;
                if keep {
                    sess = Some(s);
                }
            }
            Err(e) => {
                sh.planner.lock().unwrap().abort(asg.seg);
                failures += 1;
                let e = e.into_error();
                let permanent = matches!(
                    e,
                    DownloadError::Status(_) | DownloadError::Changed | DownloadError::Io(_)
                );
                *sh.last_error.lock().unwrap() = Some(e);
                if permanent || failures > RETRIES {
                    break;
                }
                ::tokio::time::sleep(Duration::from_millis(500 * failures as u64)).await;
            }
        }
        sh.rates.lock().unwrap().remove(&asg.seg);
    }
    if counted {
        sh.live.fetch_sub(1, Ordering::SeqCst);
    }
    if let Some(mut s) = sess {
        let _ = s.send("QUIT").await;
    }
}

/// Oturumları kademeli açar. Birçok FTP sunucusu hızı IP başına paylaştırır: yeni oturum
/// toplam hızı en az %20 artırmadıysa daha fazlası açılmaz. Hepsi bitince döner.
async fn ramp(sh: &Arc<Shared>, first: Session, conns: usize, round: usize) {
    let mut handles = Vec::new();
    let a = sh.planner.lock().unwrap().initial(1).into_iter().next();
    handles.push(::tokio::spawn(worker(
        sh.clone(),
        Some(first),
        a,
        round == 0,
    )));
    const STEP: Duration = Duration::from_millis(250);
    let mut samples: std::collections::VecDeque<(Instant, u64)> = Default::default();
    let mut grow = conns > 1;
    let mut last_add = Instant::now();
    let mut before: Option<f64> = None;
    loop {
        ::tokio::time::sleep(STEP).await;
        if handles.iter().all(|h| h.is_finished()) {
            break;
        }
        let now = Instant::now();
        samples.push_back((now, sh.received.load(Ordering::Relaxed)));
        while samples.len() > 40 {
            samples.pop_front();
        }
        if !grow || now.duration_since(last_add) < Duration::from_millis(1500) {
            continue;
        }
        // Son bir saniyenin hızı (yeni bağlantının ilk yarım saniyesi sayılmaz).
        let rate = {
            let from = now - Duration::from_secs(1);
            let old = samples.iter().find(|(t, _)| *t >= from).copied();
            match old {
                Some((t, n)) if now > t => {
                    (samples.back().unwrap().1 - n) as f64 / now.duration_since(t).as_secs_f64()
                }
                _ => continue,
            }
        };
        if let Some(b) = before
            && rate < b * 1.2
        {
            grow = false;
            continue;
        }
        let running = handles.iter().filter(|h| !h.is_finished()).count();
        let (left, active) = {
            let p = sh.planner.lock().unwrap();
            (p.size() - p.done_bytes(), p.active_segments())
        };
        // Kalan iş 2 saniyeden kısaysa giriş için harcanan süre geri gelmez.
        let worth = rate > 0.0 && left as f64 / rate > 2.0;
        if running >= conns || active == 0 || !worth || sh.limit.lock().unwrap().is_some() {
            if running >= conns || sh.limit.lock().unwrap().is_some() {
                grow = false;
            }
            continue;
        }
        before = Some(rate);
        last_add = now;
        handles.push(::tokio::spawn(worker(sh.clone(), None, None, false)));
    }
    for h in handles {
        let _ = h.await;
    }
}

/// Veri bağlantısından okur. Birçok FTPS sunucusu veri bağlantısını TLS kapanış bildirimi
/// göndermeden kapatır: bu akış sonu sayılır; eksik veri `226` yanıtı ve boyutla yakalanır.
async fn read_data(data: &mut Box<dyn Io>, buf: &mut [u8]) -> io::Result<usize> {
    match data.read(buf).await {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
        r => r,
    }
}

/// Bir segmenti aktarır. `Ok(true)`: oturum yeniden kullanılabilir.
async fn transfer(sh: &Shared, s: &mut Session, asg: Assignment) -> Result<bool, Fail> {
    let mut data = s.retr(asg.start).await?;
    let mut buf = vec![0u8; BUF];
    loop {
        if sh.cancel.load(Ordering::Relaxed) {
            drop(data);
            sh.planner.lock().unwrap().abort(asg.seg);
            return Ok(s.abort().await.is_ok());
        }
        let n = ::tokio::time::timeout(IDLE, read_data(&mut data, &mut buf))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "FTP veri bağlantısı sustu"))??;
        if n == 0 {
            drop(data);
            s.done().await?;
            let left = sh.planner.lock().unwrap().remaining(asg.seg);
            if left.is_some() {
                // Dosya beklenenden kısa bitti.
                return Err(Fail::Error(DownloadError::Changed));
            }
            return Ok(true);
        }
        let acc = sh.planner.lock().unwrap().accept(asg.seg, n as u64);
        if acc.len > 0 {
            sh.part
                .write_at(&buf[..acc.len as usize], acc.offset)
                .map_err(|e| Fail::Error(DownloadError::Io(e)))?;
        }
        sh.received.fetch_add(n as u64, Ordering::Relaxed);
        if let Some(r) = sh.rates.lock().unwrap().get_mut(&asg.seg) {
            r.1 += acc.len;
        }
        if acc.stop {
            drop(data);
            return Ok(s.abort().await.is_ok());
        }
    }
}

fn same_file(
    state: &Path,
    size: u64,
    mtime: &Option<String>,
    ignore_mtime: bool,
) -> Option<Result<Vec<(u64, u64)>, ()>> {
    let text = std::fs::read_to_string(state).ok()?;
    let s: ResumeState = serde_json::from_str(&text).ok()?;
    if s.done.iter().all(|(a, b)| a >= b) {
        return None;
    }
    let same = s.size == size && (ignore_mtime || s.last_modified == *mtime);
    Some(if same { Ok(s.done) } else { Err(()) })
}

/// FTP indirmesini baştan sona yürütür (`download::run` ile aynı sözleşme).
pub(crate) async fn run(
    opts: DownloadOptions,
    progress: Option<watch::Sender<Progress>>,
    cancel: Arc<AtomicBool>,
) -> Result<Outcome, DownloadError> {
    let st = setup(&opts)?;
    let t0 = Instant::now();
    let mut first = st.open().await.map_err(Fail::into_error)?;
    let size = first.size().await.map_err(Fail::into_error)?;
    let mtime = first.mdtm().await.map_err(Fail::into_error)?;
    let resumable = match size {
        Some(_) => matches!(
            first.cmd("REST 0").await.map_err(Fail::into_error)?,
            (350, _)
        ),
        None => false,
    };
    {
        let mut r = opts.report.lock().unwrap();
        r.ttfb_ms = Some(t0.elapsed().as_millis() as u64);
        r.ranges = Some(resumable);
        r.endless = size.is_none();
        r.protocol = Some(if first.tls.is_some() { "FTPS" } else { "FTP" }.into());
    }
    let wanted = opts
        .name
        .as_deref()
        .and_then(name::sanitize)
        .or_else(|| st.t.name.clone())
        .unwrap_or_else(|| "indirme".into());
    std::fs::create_dir_all(&opts.dir)?;
    let (file_name, part) = claim_part(&opts.dir, &wanted)?;
    let state = state_path(&opts.dir, &file_name);
    let resume = match (size, resumable) {
        (Some(n), true) => match same_file(&state, n, &mtime, opts.ignore_mtime) {
            Some(Err(())) => return Err(DownloadError::Changed),
            Some(Ok(done)) => done,
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    part.reserve(size)?;
    let part = Arc::new(part);
    let received = Arc::new(AtomicU64::new(0));
    let send = |p: Progress| {
        if let Some(tx) = &progress {
            let _ = tx.send(p);
        }
    };
    let proto = match st.t.mode {
        Mode::Implicit => "ftps",
        Mode::Explicit => "ftpes",
        Mode::Auto => "ftp",
    }
    .to_string();
    send(Progress {
        downloaded: 0,
        total: size,
        bytes_per_sec: 0.0,
        connections: 0,
        name: Some(file_name.clone()),
        detail: Some(LiveDetail {
            items: None,
            stage: None,
            resumable: resumable && size.is_some(),
            protocol: proto.clone(),
            done_ranges: resume.clone(),
            conns: Vec::new(),
        }),
    });

    let size = match (size, resumable) {
        (Some(size), true) => {
            if resume.is_empty() {
                part.set_len(size)?;
            }
            let mut cfg = PlanConfig {
                min_split: 2 << 20,
                ..PlanConfig::default()
            };
            cfg.sequential = opts.plan.sequential;
            let mut planner = Planner::new(size, cfg, &resume);
            planner.cautious();
            let planner = Arc::new(Mutex::new(planner));
            let cap = if opts.allow_more_connections {
                16
            } else {
                MAX_SESSIONS
            };
            let conns = opts.connections.clamp(1, cap);
            let sh = Arc::new(Shared {
                st: st.clone(),
                planner: planner.clone(),
                part: part.clone(),
                received: received.clone(),
                cancel: cancel.clone(),
                rates: Mutex::new(HashMap::new()),
                live: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
                limit: Mutex::new(None),
                last_error: Mutex::new(None),
            });
            let checkpoint = Arc::new(Checkpoint::new(part.clone(), state.clone()));
            let save = || {
                let done = planner.lock().unwrap().done_ranges();
                if part.order_writes().is_ok() {
                    save_resume(
                        &state,
                        &ResumeState {
                            url: st.t.public.clone(),
                            size,
                            etag: None,
                            last_modified: mtime.clone(),
                            done,
                        },
                    )
                }
            };
            let reporter = {
                let (sh, tx, name, protocol) = (
                    sh.clone(),
                    progress.clone(),
                    file_name.clone(),
                    proto.clone(),
                );
                let save_state = (checkpoint.clone(), st.t.public.clone(), mtime.clone());
                ::tokio::spawn(async move {
                    let mut last = (Instant::now(), sh.received.load(Ordering::Relaxed));
                    let mut tick = 0u32;
                    loop {
                        ::tokio::time::sleep(Duration::from_millis(250)).await;
                        let (done, active, ranges, segs) = {
                            let p = sh.planner.lock().unwrap();
                            (
                                p.done_bytes(),
                                p.active_segments(),
                                p.done_ranges(),
                                p.segments(),
                            )
                        };
                        let conns: Vec<LiveConn> = {
                            let r = sh.rates.lock().unwrap();
                            segs.into_iter()
                                .map(|s| LiveConn {
                                    id: s.id,
                                    start: s.start,
                                    pos: s.pos,
                                    end: s.end,
                                    bps: r
                                        .get(&s.id)
                                        .map(|(t, n)| {
                                            *n as f64 / t.elapsed().as_secs_f64().max(1e-3)
                                        })
                                        .unwrap_or(0.0),
                                })
                                .collect()
                        };
                        let now = (Instant::now(), sh.received.load(Ordering::Relaxed));
                        let bps = (now.1 - last.1) as f64
                            / now.0.duration_since(last.0).as_secs_f64().max(1e-3);
                        last = now;
                        if let Some(tx) = &tx {
                            let _ = tx.send(Progress {
                                downloaded: done,
                                total: Some(size),
                                bytes_per_sec: bps,
                                connections: active,
                                name: Some(name.clone()),
                                detail: Some(LiveDetail {
                                    items: None,
                                    stage: None,
                                    resumable: true,
                                    protocol: protocol.clone(),
                                    done_ranges: ranges.clone(),
                                    conns,
                                }),
                            });
                        }
                        tick += 1;
                        if tick.is_multiple_of(8) {
                            save_state.0.start(ResumeState {
                                url: save_state.1.clone(),
                                size,
                                etag: None,
                                last_modified: save_state.2.clone(),
                                done: ranges,
                            });
                        }
                    }
                })
            };
            let mut first = Some(first);
            for round in 0..3 {
                let sess = match first.take() {
                    Some(s) => s,
                    None => match st.open().await {
                        Ok(s) => s,
                        Err(e) => {
                            reporter.abort();
                            checkpoint.finish().await;
                            save();
                            return Err(e.into_error());
                        }
                    },
                };
                ramp(&sh, sess, conns, round).await;
                let complete = planner.lock().unwrap().is_complete();
                if complete || cancel.load(Ordering::Relaxed) {
                    break;
                }
                let err = sh.last_error.lock().unwrap().take();
                if let Some(e) = &err
                    && matches!(
                        e,
                        DownloadError::Status(_)
                            | DownloadError::Changed
                            | DownloadError::Unreachable(..)
                            | DownloadError::InsecureRefused
                            | DownloadError::Io(_)
                    )
                {
                    reporter.abort();
                    checkpoint.finish().await;
                    save();
                    return Err(err.unwrap());
                }
                if round == 2 {
                    reporter.abort();
                    checkpoint.finish().await;
                    save();
                    return Err(err.unwrap_or(DownloadError::Network(
                        Code::Network,
                        "FTP aktarımı tamamlanamadı".into(),
                    )));
                }
                ::tokio::time::sleep(Duration::from_secs(1)).await;
            }
            reporter.abort();
            checkpoint.finish().await;
            {
                let mut r = opts.report.lock().unwrap();
                r.peak = Some(sh.peak.load(Ordering::SeqCst));
                r.limit = *sh.limit.lock().unwrap();
            }
            if cancel.load(Ordering::Relaxed) {
                save();
                return Err(DownloadError::Paused);
            }
            size
        }
        _ => {
            // Boyut bilinmiyor ya da REST yok: tek akış, sürdürülemez.
            let mut data = first.retr(0).await.map_err(Fail::into_error)?;
            let mut buf = vec![0u8; BUF];
            let mut pos = 0u64;
            let mut last = (Instant::now(), 0u64);
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused);
                }
                let n = ::tokio::time::timeout(IDLE, read_data(&mut data, &mut buf))
                    .await
                    .map_err(|_| {
                        net_io(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "FTP veri bağlantısı sustu",
                        ))
                    })?
                    .map_err(net_io)?;
                if n == 0 {
                    break;
                }
                part.write_at(&buf[..n], pos)?;
                pos += n as u64;
                received.fetch_add(n as u64, Ordering::Relaxed);
                if last.0.elapsed() >= Duration::from_millis(250) {
                    let bps = (pos - last.1) as f64 / last.0.elapsed().as_secs_f64();
                    last = (Instant::now(), pos);
                    send(Progress {
                        downloaded: pos,
                        total: size,
                        bytes_per_sec: bps,
                        connections: 1,
                        name: Some(file_name.clone()),
                        detail: Some(LiveDetail {
                            items: None,
                            stage: None,
                            resumable: false,
                            protocol: proto.clone(),
                            done_ranges: if pos > 0 { vec![(0, pos)] } else { Vec::new() },
                            conns: vec![LiveConn {
                                id: 0,
                                start: 0,
                                pos,
                                end: size.unwrap_or(pos),
                                bps,
                            }],
                        }),
                    });
                }
            }
            drop(data);
            first.done().await.map_err(Fail::into_error)?;
            if size.is_some_and(|n| n != pos) {
                return Err(DownloadError::Changed);
            }
            part.set_len(pos)?;
            pos
        }
    };

    {
        let part = part.clone();
        ::tokio::task::spawn_blocking(move || part.finish())
            .await
            .map_err(|e| io::Error::other(e.to_string()))??;
    }
    let path = part.path().to_path_buf();
    let sums = ::tokio::task::spawn_blocking(move || {
        checksum::hash_file(&path, &[checksum::Algo::Sha256], None)
    })
    .await
    .map_err(|e| io::Error::other(e.to_string()))??;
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
        origin: opts.mark_origin.then_some(st.t.public.as_str()),
        time: opts
            .server_time
            .then(|| mtime.as_deref().and_then(mdtm_time))
            .flatten(),
    };
    let out = storage::publish(part.path(), &opts.dir, &file_name, &finish)?;
    let _ = std::fs::remove_file(&state);
    send(Progress {
        downloaded: size,
        total: Some(size),
        bytes_per_sec: 0.0,
        connections: 0,
        name: Some(file_name),
        detail: Some(LiveDetail {
            items: None,
            stage: None,
            resumable,
            protocol: proto,
            done_ranges: if size > 0 {
                vec![(0, size)]
            } else {
                Vec::new()
            },
            conns: Vec::new(),
        }),
    });
    Ok(Outcome {
        path: out,
        size,
        sha256: sha,
        checks: Vec::new(),
        received: received.load(Ordering::Relaxed),
        etag: None,
        last_modified: None,
    })
}

/// FTP dizin listesi (G03 klasör taraması): `(is_mlsd, text)`.
impl Session {
    async fn list_command(&mut self, cmd_line: &str) -> Result<String, Fail> {
        let pending = self.data().await?;
        let (code, text) = self.cmd(cmd_line).await?;
        if !(code == 125 || code == 150) {
            return Err(reply_error(code, &text));
        }
        let raw: Box<dyn Io> = match pending {
            Pending::Connected(s) => s,
            Pending::Listening(l) => {
                let (s, peer) = ::tokio::time::timeout(Duration::from_secs(20), l.accept())
                    .await
                    .map_err(|_| {
                        io::Error::new(io::ErrorKind::TimedOut, "veri bağlantısı yok")
                    })??;
                if !self.net_ip_matches(peer.ip()).await {
                    return Err(Fail::Error(DownloadError::Network(
                        Code::Network,
                        "veri bağlantısı başka bir adresten geldi; reddedildi".into(),
                    )));
                }
                Box::new(s)
            }
        };
        let mut stream: Box<dyn Io> = match &self.tls {
            Some((c, name)) => Box::new(c.connect(name.clone(), raw).await.map_err(tls_error)?),
            None => raw,
        };
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = ::tokio::time::timeout(IDLE, stream.read(&mut chunk))
                .await
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "dizin listesi zaman aşımı")
                })??;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() >= 2 << 20 {
                break;
            }
        }
        drop(stream);
        let _ = self.done().await;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }
}

/// G03: FTP / FTPS / FTPES dizin listesi ham metni (`(is_mlsd, text)`).
pub(crate) async fn list_dir_raw(
    network: &Network,
    url: &str,
    headers: &[(String, String)],
    allow_plain: bool,
    trusted_certs: &[String],
) -> Result<(bool, String), DownloadError> {
    let t = Target::parse_dir(url, headers)?;
    let tls = crate::net::ftp_tls(trusted_certs).map_err(crate::download::net_error)?;
    let st = Setup {
        t: Arc::new(t),
        net: network.clone(),
        tls,
        allow_plain,
        passive: true,
    };
    let mut s = st.open().await.map_err(Fail::into_error)?;
    let dir_arg = st.t.path.trim_end_matches('/');
    let mlsd_cmd = if dir_arg.is_empty() {
        "MLSD".to_string()
    } else {
        format!("MLSD {dir_arg}")
    };
    let res = match s.list_command(&mlsd_cmd).await {
        Ok(text) => Ok((true, text)),
        Err(_) => {
            let list_cmd = if dir_arg.is_empty() {
                "LIST".to_string()
            } else {
                format!("LIST {dir_arg}")
            };
            s.list_command(&list_cmd)
                .await
                .map(|text| (false, text))
                .map_err(Fail::into_error)
        }
    };
    let _ = s.send("QUIT").await;
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paths_and_logins() {
        let t = Target::parse("ftp://ali:gizli%40parola@ornek.com/pub/a%20b.iso", &[]).unwrap();
        assert_eq!((t.user.as_str(), t.pass.as_str()), ("ali", "gizli@parola"));
        assert_eq!(t.path, "pub/a b.iso");
        assert_eq!(t.port, 21);
        assert!(!t.public.contains("gizli"));
        let t = Target::parse("ftps://ornek.com/%2Fsrv/x.bin", &[]).unwrap();
        assert_eq!(
            (t.path.as_str(), t.port, t.mode),
            ("/srv/x.bin", 990, Mode::Implicit)
        );
        assert_eq!(t.user, "anonymous");
        let auth = vec![(
            "Authorization".into(),
            crate::secrets::basic_auth("veli", "p:q"),
        )];
        let t = Target::parse("ftpes://ornek.com:2121/x", &auth).unwrap();
        assert_eq!(
            (t.user.as_str(), t.pass.as_str(), t.port),
            ("veli", "p:q", 2121)
        );
        assert!(Target::parse("ftp://ornek.com/klasor/", &[]).is_err());
        assert!(Target::parse("ftp://ornek.com/a%0D%0ADELE%20b", &[]).is_err());
    }

    #[test]
    fn mdtm_is_utc() {
        let t = mdtm_time("20250101120000").unwrap();
        assert_eq!(
            t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(),
            1_735_732_800
        );
        assert!(mdtm_time("2025").is_none());
    }
}
