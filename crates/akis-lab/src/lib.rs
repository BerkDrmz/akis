//! Yalnızca 127.0.0.1'e bağlanan, hata enjekte eden HTTP/1.1 Range sunucusu.
//! MDM'in benchmark senaryolarını (hız, gecikme, yavaş bağlantı, bağlantı sınırı, kopma) üretir.

pub mod ftp;
pub mod h3;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// Bağlantı başına hız (bayt/sn). 0 = sınırsız.
    pub rate: u64,
    /// Her yanıt öncesi gecikme.
    pub latency: Duration,
    /// TLS el sıkışması bu kadar geç başlar: uzak sunucunun bağlantı kurma süresi.
    pub accept_delay: Duration,
    /// Her `slow_every`'inci bağlantı `slow_rate` hızında.
    pub slow_every: usize,
    pub slow_rate: u64,
    /// Aynı anda en çok bu kadar bağlantı; fazlası 503 alır. 0 = sınırsız.
    pub max_conns: usize,
    /// Sınırı aşanlara giden durum kodu (boşsa 503).
    pub limit_status: Option<u16>,
    /// Sınırı aşan bağlantının reddi `latency` beklemeden gider; retler kabul edilen
    /// bağlantıların ilk baytından önce gelir (Hetzner hız sunucuları: 2 bağlantı, gerisi 429).
    pub refuse_fast: bool,
    /// Sınırı aşan bağlantı hiç yanıt almaz, istemci kapatana dek asılı kalır (OVH).
    pub hang_over_limit: bool,
    /// Aynı anda veri gönderilen bağlantı bundan fazlaysa her biri `crowd_rate` hızına düşer
    /// (çok bağlantıyı cezalandıran sunucu). 0 = kapalı.
    pub crowd_over: usize,
    pub crowd_rate: u64,
    /// Her `drop_every`'inci bağlantı `drop_after` bayttan sonra kesilir.
    pub drop_every: usize,
    pub drop_after: u64,
    /// Her `stall_every`'inci bağlantı `stall_after` bayttan sonra susar (bağlantı açık kalır).
    pub stall_every: usize,
    pub stall_after: u64,
    /// Bağlantı bu kadar bayttan sonra `collapse_rate` hızına düşer: kayıptan sonra tek paketten
    /// yeniden başlayan gönderici. 0 = kapalı.
    pub collapse_after: u64,
    pub collapse_rate: u64,
    /// Kopma, susma ve çökme yalnızca ilk bu kadar bağlantıda olur. 0 = hepsinde.
    pub faults_first: usize,
    /// Range başlığını yok say (200 ile tamamını gönder).
    pub ignore_ranges: bool,
    /// Yalnız açık uçlu aralığı (`bytes=0-`) yok say: 200 ile tamamı gider (althttpd).
    pub ignore_open_range: bool,
    /// Dosya yerine HTML sayfası döndür (ör. süresi dolmuş bağlantının giriş sayfası).
    pub html: bool,
    /// ETag (boşsa `"lab-1"`); `no_etag` ile hiç gönderilmez.
    pub etag: Option<String>,
    pub no_etag: bool,
    pub last_modified: Option<String>,
    /// 503 yanıtlarındaki Retry-After değeri (boşsa `1`).
    pub retry_after: Option<String>,
    /// İlk bu kadar istek 429 alır (nezaket testleri).
    pub refuse_first: usize,
    /// Bu `Authorization` değeri gelmezse 401 (giriş testleri).
    pub require_auth: Option<String>,
    /// `/go/<ad>` isteği bu köke (ör. `http://127.0.0.1:1234`) `302` ile `/<ad>` olarak yönlendirilir.
    pub redirect_to: Option<String>,
    /// Content-Disposition ile verilen ad.
    pub disposition: Option<String>,
    /// `Content-Type`; yoksa `application/octet-stream`.
    pub content_type: Option<String>,
    /// Her yanıta eklenen başlıklar (ör. `Repr-Digest`).
    pub extra_headers: Vec<(String, String)>,
    /// Sonu olmayan akış (canlı radyo gibi): boyut ve aralık yok, gövde `rate` hızında
    /// durmadan yinelenir; istemci kapatınca biter.
    pub endless: bool,
}

/// Sunucuya gelen bir istek.
#[derive(Debug, Clone)]
pub struct Request {
    pub path: String,
    /// Küçük harfli ad, değer.
    pub headers: Vec<(String, String)>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }
}

pub struct Lab {
    pub addr: std::net::SocketAddr,
    pub sent: Arc<AtomicU64>,
    pub connections: Arc<AtomicUsize>,
    pub requests: Arc<Mutex<Vec<Request>>>,
    /// Bu yollar 403 alır (süresi dolmuş bağlantı).
    pub revoked: Arc<Mutex<HashSet<String>>>,
    /// HTTPS sunucusunun sertifikası (DER); düz HTTP'de boş.
    pub cert_der: Vec<u8>,
    scheme: &'static str,
}

impl Lab {
    pub fn url(&self, name: &str) -> String {
        format!("{}://{}/{name}", self.scheme, self.addr)
    }

    pub fn revoke(&self, name: &str) {
        self.revoked.lock().unwrap().insert(format!("/{name}"));
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

/// Deterministik içerik: bayt i = (i * 31 + 7) mod 251.
pub fn content(size: u64) -> Vec<u8> {
    (0..size).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

struct Shared {
    body: Vec<u8>,
    faults: Faults,
    sent: Arc<AtomicU64>,
    requests: Arc<Mutex<Vec<Request>>>,
    revoked: Arc<Mutex<HashSet<String>>>,
    served: AtomicUsize,
    /// Şu an gövde gönderilen bağlantılar.
    streaming: AtomicUsize,
}

pub async fn start(body: Vec<u8>, faults: Faults) -> Lab {
    launch(body, faults, None).await
}

/// `localhost` ve `127.0.0.1` için kendinden imzalı sertifikalı TLS kabul edici ve sertifika (DER).
pub fn self_signed_acceptor() -> (tokio_rustls::TlsAcceptor, Vec<u8>) {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
        .expect("sertifika");
    let der = ck.cert.der().to_vec();
    let key = rustls::pki_types::PrivateKeyDer::try_from(ck.signing_key.serialize_der()).unwrap();
    #[allow(deprecated)] // ring sağlayıcısı reqwest ile aynı; test için yeterli.
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![der.clone().into()], key)
    .expect("tls");
    (tokio_rustls::TlsAcceptor::from(Arc::new(cfg)), der)
}

/// HTTPS sürümü: `localhost` ve `127.0.0.1` için kendinden imzalı sertifika.
pub async fn start_tls(body: Vec<u8>, faults: Faults) -> Lab {
    let (acceptor, der) = self_signed_acceptor();
    let mut lab = launch(body, faults, Some(acceptor)).await;
    lab.cert_der = der;
    lab
}

/// `start_tls` gibi, ama verilen portta (aynı numaralı UDP portundaki HTTP/3 sunucusuna
/// `Alt-Svc` ile işaret etmek için). Port doluysa `None`.
pub async fn start_tls_at(body: Vec<u8>, faults: Faults, port: u16) -> Option<Lab> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await.ok()?;
    let (acceptor, der) = self_signed_acceptor();
    let mut lab = launch_on(listener, body, faults, Some(acceptor)).await;
    lab.cert_der = der;
    Some(lab)
}

async fn launch(body: Vec<u8>, faults: Faults, tls: Option<tokio_rustls::TlsAcceptor>) -> Lab {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    launch_on(listener, body, faults, tls).await
}

async fn launch_on(
    listener: TcpListener,
    body: Vec<u8>,
    faults: Faults,
    tls: Option<tokio_rustls::TlsAcceptor>,
) -> Lab {
    let addr = listener.local_addr().unwrap();
    let sent = Arc::new(AtomicU64::new(0));
    let connections = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let revoked = Arc::new(Mutex::new(HashSet::new()));
    let shared = Arc::new(Shared {
        body,
        faults,
        sent: sent.clone(),
        requests: requests.clone(),
        revoked: revoked.clone(),
        served: AtomicUsize::new(0),
        streaming: AtomicUsize::new(0),
    });
    let active = Arc::new(AtomicUsize::new(0));
    let c = connections.clone();
    let scheme = if tls.is_some() { "https" } else { "http" };
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                break;
            };
            let n = c.fetch_add(1, Ordering::SeqCst) + 1;
            let (shared, active, tls) = (shared.clone(), active.clone(), tls.clone());
            tokio::spawn(async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                match tls {
                    Some(acc) => {
                        tokio::time::sleep(shared.faults.accept_delay).await;
                        if let Ok(s) = acc.accept(sock).await {
                            let _ = serve(s, n, now, &shared).await;
                        }
                    }
                    None => {
                        let _ = serve(sock, n, now, &shared).await;
                    }
                }
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Lab {
        addr,
        sent,
        connections,
        requests,
        revoked,
        cert_der: Vec::new(),
        scheme,
    }
}

/// Bağlantı sınırını aşan isteğe ret (503 ya da `limit_status`) ve bağlantıyı kapat.
async fn refuse_over_limit<W: AsyncWrite + Unpin>(w: &mut W, f: &Faults) -> std::io::Result<()> {
    let ra = f.retry_after.as_deref().unwrap_or("1");
    let status = match f.limit_status.unwrap_or(503) {
        429 => "429 Too Many Requests",
        _ => "503 Service Unavailable",
    };
    w.write_all(format!("HTTP/1.1 {status}\r\nRetry-After: {ra}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    sock: S,
    n: usize,
    active: usize,
    sh: &Shared,
) -> std::io::Result<()> {
    let (r, mut w) = tokio::io::split(sock);
    let mut r = BufReader::new(r);
    let (body, f, sent) = (&sh.body, &sh.faults, &sh.sent);
    loop {
        let mut range = None;
        let mut if_range = None;
        let mut line = String::new();
        if r.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
        let mut headers = Vec::new();
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).await? == 0 || h == "\r\n" {
                break;
            }
            if let Some((k, v)) = h.trim_end().split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
            if let Some((k, v)) = h.split_once(':')
                && k.eq_ignore_ascii_case("if-range")
            {
                if_range = Some(v.trim().to_string());
            }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
                let v = v.trim();
                let (a, b) = v.split_once('-').unwrap_or((v, ""));
                range = Some((a.parse::<u64>().unwrap_or(0), b.parse::<u64>().ok()));
            }
        }
        sh.requests.lock().unwrap().push(Request {
            path: path.clone(),
            headers,
        });
        let nth = sh.served.fetch_add(1, Ordering::SeqCst) + 1;
        let over = f.max_conns > 0 && active > f.max_conns;
        if over && f.hang_over_limit {
            std::future::pending::<()>().await;
        }
        if over && f.refuse_fast {
            return refuse_over_limit(&mut w, f).await;
        }
        if !f.latency.is_zero() {
            tokio::time::sleep(f.latency).await;
        }
        if nth <= f.refuse_first {
            let ra = f.retry_after.as_deref().unwrap_or("1");
            w.write_all(format!("HTTP/1.1 429 Too Many Requests\r\nRetry-After: {ra}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await?;
            continue;
        }
        if let (Some(base), Some(rest)) = (&f.redirect_to, path.strip_prefix("/go/")) {
            w.write_all(
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: {base}/{rest}\r\nContent-Length: 0\r\n\r\n"
                )
                .as_bytes(),
            )
            .await?;
            continue;
        }
        if let Some(want) = &f.require_auth {
            let got = sh
                .requests
                .lock()
                .unwrap()
                .last()
                .and_then(|q| q.header("authorization").map(str::to_string));
            if got.as_deref() != Some(want.as_str()) {
                w.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"lab\"\r\nContent-Length: 0\r\n\r\n").await?;
                continue;
            }
        }
        if sh.revoked.lock().unwrap().contains(&path) {
            w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .await?;
            continue;
        }
        if over {
            return refuse_over_limit(&mut w, f).await;
        }
        if f.html {
            let page = b"<!doctype html><title>Oturum</title><p>Giri\xc5\x9f yap\xc4\xb1n</p>";
            w.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n", page.len()).as_bytes()).await?;
            w.write_all(page).await?;
            continue;
        }
        if f.endless {
            w.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nConnection: close\r\n\r\n",
            )
            .await?;
            let t0 = tokio::time::Instant::now();
            let mut this = 0u64;
            loop {
                for c in body.chunks(16 * 1024) {
                    w.write_all(c).await?;
                    w.flush().await?;
                    this += c.len() as u64;
                    sent.fetch_add(c.len() as u64, Ordering::Relaxed);
                    if f.rate > 0 {
                        let due = Duration::from_secs_f64(this as f64 / f.rate as f64);
                        tokio::time::sleep_until(t0 + due).await;
                    }
                }
            }
        }
        let size = body.len() as u64;
        // RFC 9110: `If-Range` tırnaklı ETag'le ya da tarihle birebir tutmazsa tüm dosya gider.
        let tag = f.etag.as_deref().unwrap_or("\"lab-1\"");
        let range = range
            .filter(|(_, end)| end.is_some() || !f.ignore_open_range)
            .filter(|_| {
                if_range.is_none_or(|v: String| {
                    (!f.no_etag && tag.starts_with('"') && v == tag)
                        || f.last_modified.as_ref() == Some(&v)
                })
            });
        let (start, end, head) = match range {
            Some((a, b)) if !f.ignore_ranges && a < size => {
                let end = b.map(|b| b + 1).unwrap_or(size).min(size);
                (
                    a,
                    end,
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{}/{size}\r\n",
                        end - 1
                    ),
                )
            }
            _ => (0, size, "HTTP/1.1 200 OK\r\n".to_string()),
        };
        let mut validators = String::new();
        if !f.no_etag {
            validators.push_str(&format!("ETag: {tag}\r\n"));
        }
        if let Some(lm) = &f.last_modified {
            validators.push_str(&format!("Last-Modified: {lm}\r\n"));
        }
        if let Some(name) = &f.disposition {
            validators.push_str(&format!(
                "Content-Disposition: attachment; filename=\"{name}\"\r\n"
            ));
        }
        for (k, v) in &f.extra_headers {
            validators.push_str(&format!("{k}: {v}\r\n"));
        }
        let ctype = f
            .content_type
            .as_deref()
            .unwrap_or("application/octet-stream");
        let head = format!(
            "{head}Content-Length: {}\r\nAccept-Ranges: bytes\r\n{validators}Content-Type: {ctype}\r\n\r\n",
            end - start
        );
        w.write_all(head.as_bytes()).await?;
        let rate = if f.slow_every > 0 && n.is_multiple_of(f.slow_every) {
            f.slow_rate
        } else {
            f.rate
        };
        let faulty = |every: usize| {
            every > 0 && n.is_multiple_of(every) && (f.faults_first == 0 || n <= f.faults_first)
        };
        let drop_at = faulty(f.drop_every).then_some(f.drop_after);
        let collapse_at = faulty(usize::from(f.collapse_after > 0)).then_some(f.collapse_after);
        let stall_at = faulty(f.stall_every).then_some(f.stall_after);
        let t0 = tokio::time::Instant::now();
        let mut off = start;
        let mut this = 0u64;
        sh.streaming.fetch_add(1, Ordering::SeqCst);
        struct Streaming<'a>(&'a AtomicUsize);
        impl Drop for Streaming<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let _streaming = Streaming(&sh.streaming);
        while off < end {
            let chunk = (end - off).min(16 * 1024);
            w.write_all(&body[off as usize..(off + chunk) as usize])
                .await?;
            w.flush().await?;
            off += chunk;
            this += chunk;
            sent.fetch_add(chunk, Ordering::Relaxed);
            if drop_at.is_some_and(|d| this >= d) {
                return Ok(());
            }
            if stall_at.is_some_and(|d| this >= d) {
                // Bağlantıyı açık tutup susar; istemci vazgeçince okuma hatasıyla biter.
                tokio::time::sleep(Duration::from_secs(600)).await;
                return Ok(());
            }
            if collapse_at.is_some_and(|d| this >= d) {
                tokio::time::sleep(Duration::from_secs_f64(
                    chunk as f64 / f.collapse_rate.max(1) as f64,
                ))
                .await;
            } else if f.crowd_over > 0 && sh.streaming.load(Ordering::SeqCst) > f.crowd_over {
                tokio::time::sleep(Duration::from_secs_f64(
                    chunk as f64 / f.crowd_rate.max(1) as f64,
                ))
                .await;
            } else if rate > 0 {
                let due = Duration::from_secs_f64(this as f64 / rate as f64);
                tokio::time::sleep_until(t0 + due).await;
            }
        }
    }
}

/// Test proxy'si: kaç bağlantı geldiğini sayar.
pub struct ProxyLab {
    pub addr: std::net::SocketAddr,
    pub connections: Arc<AtomicUsize>,
}

/// Düz HTTP ileri proxy'si (mutlak biçimli istek). Hedef her zaman `127.0.0.1:<istekteki port>`.
pub async fn http_proxy() -> ProxyLab {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let c = connections.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut sock = BufReader::new(sock);
                let mut line = String::new();
                if sock.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                // "GET http://host:port/yol HTTP/1.1"
                let port = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|u| u.strip_prefix("http://"))
                    .and_then(|r| r.split('/').next())
                    .and_then(|hp| hp.rsplit_once(':'))
                    .and_then(|(_, p)| p.parse::<u16>().ok());
                let Some(port) = port else { return };
                let Ok(mut up) = TcpStream::connect(("127.0.0.1", port)).await else {
                    return;
                };
                if up.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
                // Okunmuş ama tüketilmemiş baytlar da iletilmeli.
                let buffered = sock.buffer().to_vec();
                let _ = up.write_all(&buffered).await;
                let mut inner = sock.into_inner();
                let _ = tokio::io::copy_bidirectional(&mut inner, &mut up).await;
            });
        }
    });
    ProxyLab { addr, connections }
}

/// En küçük SOCKS5 proxy'si (kimlik doğrulamasız, yalnızca CONNECT). Alan adı gelirse
/// `127.0.0.1`'e çözer: `socks5h` ile adın gerçekten proxy'de çözüldüğünü sınamak için.
pub async fn socks5_proxy() -> ProxyLab {
    use tokio::io::AsyncReadExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let c = connections.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                if sock.read_exact(&mut head).await.is_err() || head[0] != 5 {
                    return;
                }
                let mut methods = vec![0u8; head[1] as usize];
                if sock.read_exact(&mut methods).await.is_err()
                    || sock.write_all(&[5, 0]).await.is_err()
                {
                    return;
                }
                let mut req = [0u8; 4];
                if sock.read_exact(&mut req).await.is_err() || req[1] != 1 {
                    return;
                }
                let skip = match req[3] {
                    1 => 4,
                    4 => 16,
                    3 => {
                        let mut n = [0u8; 1];
                        if sock.read_exact(&mut n).await.is_err() {
                            return;
                        }
                        n[0] as usize
                    }
                    _ => return,
                };
                let mut rest = vec![0u8; skip + 2];
                if sock.read_exact(&mut rest).await.is_err() {
                    return;
                }
                let port = u16::from_be_bytes([rest[skip], rest[skip + 1]]);
                let Ok(mut up) = TcpStream::connect(("127.0.0.1", port)).await else {
                    let _ = sock.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                    return;
                };
                if sock
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut sock, &mut up).await;
            });
        }
    });
    ProxyLab { addr, connections }
}
