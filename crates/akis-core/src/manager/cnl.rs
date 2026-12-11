//! Click'n'Load yerel sunucusu (G09, port 9666).
//!
//! - Varsayılan kapalı; yalnızca `127.0.0.1` üzerinde dinler.
//! - `/jdcheck.js`, `/flash/add` ve `/flash/addcrypted2` uçlarını destekler.
//! - `addcrypted2` için `jk` betiğini çalıştırmaz; yalnızca 32 hex karakterlik anahtarı güvenle
//!   çıkarır ve yerleşik AES-128-CBC çözücüsüyle açar.
//! - Güvenlik sınırları: site başına dakikada en fazla 10 gönderi, gönderi başına en fazla 500
//!   bağlantı, en fazla 256 KB gövde; yerel / özel ağ adresleri (SSRF) sessizce atılır;
//!   gönderilen bağlantılar kendiliğinden denetlenmez.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use url::Url;

pub const DEFAULT_PORT: u16 = 9666;
pub const MAX_BODY_BYTES: usize = 256 * 1024;
pub const MAX_LINKS: usize = 500;
pub const MAX_PER_MINUTE: usize = 10;
const RATE_WINDOW: Duration = Duration::from_secs(60);

/// Kullanıcı ayarı (`cnl.json`, `0600`). Varsayılan: kapalı.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CnlConfig {
    pub enabled: bool,
    pub allowed: Vec<String>,
    pub blocked: Vec<String>,
}

impl CnlConfig {
    pub fn normalize(&mut self) {
        self.allowed = norm_sites(&self.allowed);
        self.blocked = norm_sites(&self.blocked);
        // Engellenen site izinli listede kalmasın.
        self.allowed.retain(|s| !self.blocked.contains(s));
    }

    pub fn is_allowed(&self, site: &str) -> bool {
        let s = normalize_site(site);
        self.allowed.iter().any(|x| x == &s)
    }

    pub fn is_blocked(&self, site: &str) -> bool {
        let s = normalize_site(site);
        self.blocked.iter().any(|x| x == &s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CnlDecision {
    Allow,
    Block,
    NotNow,
}

/// Onay bekleyen ya da onaylanmış Click'n'Load gönderisi.
/// Parola yalnızca bellekte taşınır; diske yazılmaz.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CnlSubmission {
    pub id: u64,
    pub site: String,
    pub package: String,
    pub urls: Vec<String>,
    pub dropped_local: usize,
    pub truncated: bool,
    pub password: Option<String>,
}

pub fn normalize_site(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(u) = Url::parse(trimmed)
        && let Some(h) = u.host_str()
    {
        return h.to_ascii_lowercase();
    }
    trimmed
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn norm_sites(list: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for s in list {
        let n = normalize_site(s);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// SSRF koruması: yerel, döngüsel, bağlantı-yerel, CGNAT ve özel ağ adreslerini reddeder.
pub fn is_safe_public_url(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https" | "ftp" | "ftps" | "ftpes") {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if h.is_empty()
        || h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".internal")
        || h.ends_with(".home.arpa")
        || h == "ip6-localhost"
        || h == "ip6-loopback"
    {
        return false;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return is_public_ip(ip);
    }
    // Sayısal IPv4 kısaltmaları (ör. 0x7f000001, 2130706433, 0177.0.0.1) reddedilir.
    if h.chars()
        .all(|c| c.is_ascii_hexdigit() || c == '.' || c == 'x')
        && h.starts_with(|c: char| c.is_ascii_digit())
    {
        return false;
    }
    h.contains('.')
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_v4(mapped);
            }
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            let seg0 = v6.segments()[0];
            // fc00::/7 (ULA), fe80::/10 (link-local), fec0::/10 (site-local), 2001:db8::/32 (doc)
            if (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80 || (seg0 & 0xffc0) == 0xfec0 {
                return false;
            }
            if seg0 == 0x2001 && v6.segments()[1] == 0x0db8 {
                return false;
            }
            let _ = Ipv6Addr::LOCALHOST;
            true
        }
    }
}

fn is_public_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    if v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_unspecified()
        || v4.is_multicast()
    {
        return false;
    }
    // 0.0.0.0/8, 100.64.0.0/10 (CGNAT), 192.0.0.0/24, 198.18.0.0/15 (benchmark), 240.0.0.0/4
    if o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || o[0] >= 240
    {
        return false;
    }
    true
}

/// Site başına dakikada en fazla 10 gönderi hız sınırlayıcı.
#[derive(Default)]
pub struct RateLimiter {
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn check_and_record(&self, site: &str) -> bool {
        self.check_at(site, Instant::now())
    }

    fn check_at(&self, site: &str, now: Instant) -> bool {
        let key = if site.is_empty() {
            "unknown".to_string()
        } else {
            site.to_string()
        };
        let mut map = self.hits.lock().unwrap();
        let q = map.entry(key).or_default();
        while let Some(&front) = q.front() {
            if now.duration_since(front) >= RATE_WINDOW {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= MAX_PER_MINUTE {
            return false;
        }
        q.push_back(now);
        true
    }
}

/// Click'n'Load2 `jk` alanından 32 hex karakterlik (128 bit) AES anahtarını JS çalıştırmadan ayıklar.
/// Örnek: `function f(){ return '31323334353637383930313233343536'; }`
pub fn extract_cnl2_key(jk: &str) -> Option<[u8; 16]> {
    if jk.len() > 4096 {
        return None;
    }
    let bytes = jk.as_bytes();
    // Önce tek/çift tırnak içindeki tam 32 hex dizesini ara.
    for quote in *b"'\"" {
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == quote {
                let start = i + 1;
                if let Some(rel_end) = bytes[start..].iter().position(|&b| b == quote) {
                    let cand = &jk[start..start + rel_end];
                    if cand.len() == 32 && cand.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return decode_hex_16(cand);
                    }
                    i = start + rel_end + 1;
                    continue;
                }
            }
            i += 1;
        }
    }
    // Yedek: çıplak 32 hex karakter.
    let trimmed = jk.trim();
    if trimmed.len() == 32 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return decode_hex_16(trimmed);
    }
    None
}

fn decode_hex_16(s: &str) -> Option<[u8; 16]> {
    let raw = hex::decode(s).ok()?;
    let arr: [u8; 16] = raw.try_into().ok()?;
    Some(arr)
}

/// Click'n'Load2 şifreli yükünü (Base64 + AES-128-CBC, IV = key) çözer.
pub fn decrypt_cnl2(jk: &str, crypted_b64: &str) -> Option<String> {
    let key = extract_cnl2_key(jk)?;
    let cleaned: String = crypted_b64.chars().filter(|c| !c.is_whitespace()).collect();
    let cipher = crate::links::base64_decode(&cleaned)?;
    if cipher.is_empty() || !cipher.len().is_multiple_of(16) || cipher.len() > MAX_BODY_BYTES {
        return None;
    }
    let plain = aes128_cbc_decrypt(&key, &key, &cipher)?;
    // Click'n'Load2 hem PKCS#7 hem de `\0` doldurma kullanabilir.
    let trimmed = strip_padding(&plain);
    Some(String::from_utf8_lossy(trimmed).into_owned())
}

fn strip_padding(data: &[u8]) -> &[u8] {
    if data.is_empty() {
        return data;
    }
    let last = *data.last().unwrap() as usize;
    if (1..=16).contains(&last)
        && data.len() >= last
        && data[data.len() - last..]
            .iter()
            .all(|&b| b as usize == last)
    {
        return &data[..data.len() - last];
    }
    let mut end = data.len();
    while end > 0 && data[end - 1] == 0 {
        end -= 1;
    }
    &data[..end]
}

/// Form gövdesinden (`/flash/add` veya `/flash/addcrypted2`) güvenli bağlantı listesi çıkarır.
pub fn parse_cnl_request(
    path: &str,
    body: &str,
    origin_header: Option<&str>,
    referer_header: Option<&str>,
) -> Result<CnlSubmission, &'static str> {
    let params = parse_form(body);
    let raw_urls = match path {
        "/flash/add" => params.get("urls").cloned().unwrap_or_default(),
        "/flash/addcrypted2" => {
            let jk = params.get("jk").ok_or("jk eksik")?;
            let crypted = params.get("crypted").ok_or("crypted eksik")?;
            decrypt_cnl2(jk, crypted).ok_or("şifre çözülemedi")?
        }
        _ => return Err("desteklenmeyen uç"),
    };

    let site = origin_header
        .or(referer_header)
        .or_else(|| params.get("source").map(String::as_str))
        .map(normalize_site)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into());

    let package = params
        .get("package")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect())
        .unwrap_or_else(|| {
            if site == "unknown" {
                "Click'n'Load".into()
            } else {
                format!("Click'n'Load ({site})")
            }
        });

    let password = params
        .get("passwords")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.lines().next().unwrap_or(s).trim().to_string())
        .filter(|s| !s.is_empty());

    let mut urls = Vec::new();
    let mut dropped_local = 0usize;
    let mut truncated = false;
    for line in raw_urls.lines() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        let Ok(u) = Url::parse(candidate) else {
            continue;
        };
        if !is_safe_public_url(&u) {
            dropped_local += 1;
            continue;
        }
        let s = u.to_string();
        if urls.contains(&s) {
            continue;
        }
        if urls.len() >= MAX_LINKS {
            truncated = true;
            break;
        }
        urls.push(s);
    }

    if urls.is_empty() {
        return Err("geçerli herkese açık bağlantı bulunamadı");
    }

    Ok(CnlSubmission {
        id: 0,
        site,
        package,
        urls,
        dropped_local,
        truncated,
        password,
    })
}

fn parse_form(body: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in body.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = decode_form_component(k);
        let val = decode_form_component(v);
        map.insert(key, val);
    }
    map
}

fn decode_form_component(s: &str) -> String {
    let plus_fixed = s.replace('+', " ");
    percent_encoding::percent_decode_str(&plus_fixed)
        .decode_utf8_lossy()
        .into_owned()
}

/// Çalışan Click'n'Load yerel sunucusu tutamacı. Drop edilince sunucu durur.
pub struct CnlServerHandle {
    stop: watch::Sender<bool>,
    pub addr: SocketAddr,
}

impl CnlServerHandle {
    pub fn stop(self) {
        let _ = self.stop.send(true);
    }
}

impl Drop for CnlServerHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

/// Yerel `127.0.0.1:<port>` üzerinde Click'n'Load HTTP sunucusunu başlatır.
/// `on_submission`: hız sınırı ve SSRF süzgecinden geçen gönderiyi alır; `false` dönerse 403 verir.
pub async fn start_server<F>(port: u16, on_submission: F) -> std::io::Result<CnlServerHandle>
where
    F: Fn(CnlSubmission) -> bool + Send + Sync + 'static,
{
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let (tx, mut rx) = watch::channel(false);
    let cb = Arc::new(on_submission);
    let limiter = Arc::new(RateLimiter::default());

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = rx.changed() => {
                    if *rx.borrow() {
                        break;
                    }
                }
                res = listener.accept() => {
                    let Ok((stream, _peer)) = res else {
                        continue;
                    };
                    let cb = cb.clone();
                    let limiter = limiter.clone();
                    tokio::spawn(async move {
                        let _ = handle_conn(stream, cb, limiter).await;
                    });
                }
            }
        }
    });

    Ok(CnlServerHandle { stop: tx, addr })
}

async fn handle_conn<F>(
    mut stream: TcpStream,
    on_submission: Arc<F>,
    limiter: Arc<RateLimiter>,
) -> std::io::Result<()>
where
    F: Fn(CnlSubmission) -> bool + Send + Sync + 'static,
{
    // Başlıkları oku (en çok 16 KB).
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "zaman aşımı"))??;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > 16 * 1024 {
            write_http(&mut stream, 431, "text/plain", "Headers Too Large").await?;
            return Ok(());
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("");
    let path = raw_path.split('?').next().unwrap_or(raw_path);

    let mut content_len = 0usize;
    let mut origin = None;
    let mut referer = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match kl.as_str() {
                "content-length" => content_len = val.parse().unwrap_or(0),
                "origin" => origin = Some(val.to_string()),
                "referer" => referer = Some(val.to_string()),
                _ => {}
            }
        }
    }

    if method == "OPTIONS" {
        write_http(&mut stream, 204, "text/plain", "").await?;
        return Ok(());
    }

    if method == "GET" && path == "/jdcheck.js" {
        write_http(
            &mut stream,
            200,
            "application/javascript",
            "jdownloader=true;\n",
        )
        .await?;
        return Ok(());
    }

    if method != "POST" || !matches!(path, "/flash/add" | "/flash/addcrypted2") {
        write_http(&mut stream, 404, "text/plain", "Not Found").await?;
        return Ok(());
    }

    if content_len > MAX_BODY_BYTES {
        write_http(&mut stream, 413, "text/plain", "Payload Too Large").await?;
        return Ok(());
    }

    let body_start = header_end + 4;
    let mut body = buf[body_start..].to_vec();
    while body.len() < content_len {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "zaman aşımı"))??;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_BODY_BYTES {
            write_http(&mut stream, 413, "text/plain", "Payload Too Large").await?;
            return Ok(());
        }
    }
    body.truncate(content_len.min(MAX_BODY_BYTES));
    let body_str = String::from_utf8_lossy(&body);

    let site_for_rate = origin
        .as_deref()
        .or(referer.as_deref())
        .map(normalize_site)
        .unwrap_or_else(|| "unknown".into());
    if !limiter.check_and_record(&site_for_rate) {
        write_http(&mut stream, 429, "text/plain", "Too Many Requests").await?;
        return Ok(());
    }

    match parse_cnl_request(path, &body_str, origin.as_deref(), referer.as_deref()) {
        Ok(sub) => {
            if on_submission(sub) {
                write_http(&mut stream, 200, "text/plain", "success\r\n").await?;
            } else {
                write_http(&mut stream, 403, "text/plain", "blocked\r\n").await?;
            }
        }
        Err(msg) => {
            write_http(&mut stream, 400, "text/plain", msg).await?;
        }
    }
    Ok(())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

async fn write_http(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await
}

// ============================================================================
// Yerleşik FIPS-197 AES-128-CBC çözücüsü (dış crate gerekmez; yalnızca CNL2 için)
// ============================================================================

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

fn key_expansion(key: &[u8; 16]) -> [[u8; 16]; 11] {
    let mut rk = [[0u8; 16]; 11];
    rk[0] = *key;
    for r in 1..=10 {
        let prev = rk[r - 1];
        let mut t = [
            SBOX[prev[13] as usize] ^ RCON[r - 1],
            SBOX[prev[14] as usize],
            SBOX[prev[15] as usize],
            SBOX[prev[12] as usize],
        ];
        for i in 0..4 {
            rk[r][i] = prev[i] ^ t[i];
        }
        for col in 1..4 {
            let base = col * 4;
            for i in 0..4 {
                t[i] = prev[base + i] ^ rk[r][base - 4 + i];
                rk[r][base + i] = t[i];
            }
        }
    }
    rk
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn xor_round_key(s: &mut [u8; 16], rk: &[u8; 16]) {
    for i in 0..16 {
        s[i] ^= rk[i];
    }
}

fn inv_shift_rows(s: &mut [u8; 16]) {
    let t = *s;
    s[1] = t[13];
    s[5] = t[1];
    s[9] = t[5];
    s[13] = t[9];

    s[2] = t[10];
    s[6] = t[14];
    s[10] = t[2];
    s[14] = t[6];

    s[3] = t[7];
    s[7] = t[11];
    s[11] = t[15];
    s[15] = t[3];
}

fn inv_mix_columns(s: &mut [u8; 16]) {
    for c in 0..4 {
        let i = c * 4;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        s[i] = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
        s[i + 1] = gf_mul(a0, 9) ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
        s[i + 2] = gf_mul(a0, 13) ^ gf_mul(a1, 9) ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
        s[i + 3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9) ^ gf_mul(a3, 14);
    }
}

fn aes128_decrypt_block(rk: &[[u8; 16]; 11], block: &[u8; 16]) -> [u8; 16] {
    let mut s = *block;
    xor_round_key(&mut s, &rk[10]);
    for r in (1..10).rev() {
        inv_shift_rows(&mut s);
        for b in &mut s {
            *b = INV_SBOX[*b as usize];
        }
        xor_round_key(&mut s, &rk[r]);
        inv_mix_columns(&mut s);
    }
    inv_shift_rows(&mut s);
    for b in &mut s {
        *b = INV_SBOX[*b as usize];
    }
    xor_round_key(&mut s, &rk[0]);
    s
}

pub fn aes128_cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], ciphertext: &[u8]) -> Option<Vec<u8>> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return None;
    }
    let rk = key_expansion(key);
    let mut out = Vec::with_capacity(ciphertext.len());
    let mut prev = *iv;
    let (chunks, rem) = ciphertext.as_chunks::<16>();
    if !rem.is_empty() {
        return None;
    }
    for block in chunks {
        let mut dec = aes128_decrypt_block(&rk, block);
        for i in 0..16 {
            dec[i] ^= prev[i];
        }
        out.extend_from_slice(&dec);
        prev = *block;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift_rows(s: &mut [u8; 16]) {
        let t = *s;
        s[1] = t[5];
        s[5] = t[9];
        s[9] = t[13];
        s[13] = t[1];
        s[2] = t[10];
        s[6] = t[14];
        s[10] = t[2];
        s[14] = t[6];
        s[3] = t[15];
        s[7] = t[3];
        s[11] = t[7];
        s[15] = t[11];
    }

    fn mix_columns(s: &mut [u8; 16]) {
        for c in 0..4 {
            let i = c * 4;
            let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
            s[i] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
            s[i + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
            s[i + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
            s[i + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
        }
    }

    fn aes128_encrypt_cbc(key: &[u8; 16], iv: &[u8; 16], plain: &[u8]) -> Vec<u8> {
        let rk = key_expansion(key);
        let pad = 16 - (plain.len() % 16);
        let mut buf = plain.to_vec();
        buf.extend(std::iter::repeat_n(pad as u8, pad));
        let mut out = Vec::with_capacity(buf.len());
        let mut prev = *iv;
        let (chunks, _) = buf.as_chunks::<16>();
        for block in chunks {
            let mut s = *block;
            for i in 0..16 {
                s[i] ^= prev[i];
            }
            xor_round_key(&mut s, &rk[0]);
            for round_key in &rk[1..10] {
                for b in &mut s {
                    *b = SBOX[*b as usize];
                }
                shift_rows(&mut s);
                mix_columns(&mut s);
                xor_round_key(&mut s, round_key);
            }
            for b in &mut s {
                *b = SBOX[*b as usize];
            }
            shift_rows(&mut s);
            xor_round_key(&mut s, &rk[10]);
            out.extend_from_slice(&s);
            prev = s;
        }
        out
    }

    fn b64_encode(input: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                T[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                T[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn fips197_aes128_vector_and_cnl2_decrypt() {
        // FIPS 197 Appendix C.1 AES-128 test vector
        let key: [u8; 16] = hex::decode("000102030405060708090a0b0c0d0e0f")
            .unwrap()
            .try_into()
            .unwrap();
        let ct: [u8; 16] = hex::decode("69c4e0d86a7b0430d8cdb78070b4c55a")
            .unwrap()
            .try_into()
            .unwrap();
        let expected: [u8; 16] = hex::decode("00112233445566778899aabbccddeeff")
            .unwrap()
            .try_into()
            .unwrap();
        let rk = key_expansion(&key);
        assert_eq!(aes128_decrypt_block(&rk, &ct), expected);

        // Gerçek Click'n'Load2 tam döngüsü (JS çalıştırmadan!)
        let jk = "function f(){ return '31323334353637383930313233343536'; }";
        let k2 = extract_cnl2_key(jk).unwrap();
        let msg = b"https://files.example.org/a.zip\r\nhttp://127.0.0.1/secret\r\nhttps://files.example.org/b.zip";
        let enc = aes128_encrypt_cbc(&k2, &k2, msg);
        let b64 = b64_encode(&enc);
        let body = format!(
            "jk={}&crypted={}&package=Oyun&passwords=gizli",
            percent_encoding::utf8_percent_encode(jk, percent_encoding::NON_ALPHANUMERIC),
            percent_encoding::utf8_percent_encode(&b64, percent_encoding::NON_ALPHANUMERIC)
        );
        let sub = parse_cnl_request(
            "/flash/addcrypted2",
            &body,
            Some("https://site.example.com"),
            None,
        )
        .unwrap();
        assert_eq!(sub.site, "site.example.com");
        assert_eq!(sub.package, "Oyun");
        assert_eq!(sub.password.as_deref(), Some("gizli"));
        assert_eq!(sub.urls.len(), 2);
        assert_eq!(sub.dropped_local, 1);
    }

    #[test]
    fn ssrf_blocks_local_private_and_weird_hosts() {
        for bad in [
            "http://127.0.0.1/a.zip",
            "http://localhost/a.zip",
            "http://sub.localhost/a.zip",
            "http://10.0.0.5/a.zip",
            "http://192.168.1.1/router",
            "http://172.16.5.4/x",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]/a.zip",
            "http://[fe80::1]/a.zip",
            "http://[fc00::1]/a.zip",
            "http://printer.local/a.zip",
            "file:///etc/passwd",
        ] {
            let u = Url::parse(bad).unwrap();
            assert!(!is_safe_public_url(&u), "should block {bad}");
        }
        assert!(is_safe_public_url(
            &Url::parse("https://cdn.example.org/f.iso").unwrap()
        ));
        assert!(is_safe_public_url(
            &Url::parse("ftp://mirror.example.org/pub/f.tar.gz").unwrap()
        ));
    }

    #[test]
    fn rate_limiter_caps_at_ten_per_minute_per_site() {
        let lim = RateLimiter::default();
        let t0 = Instant::now();
        for _ in 0..MAX_PER_MINUTE {
            assert!(lim.check_at("a.example", t0));
        }
        assert!(!lim.check_at("a.example", t0));
        assert!(lim.check_at("b.example", t0));
        assert!(lim.check_at("a.example", t0 + Duration::from_secs(61)));
    }

    #[tokio::test]
    async fn server_handles_jdcheck_add_and_limits() {
        let received: Arc<Mutex<Vec<CnlSubmission>>> = Arc::default();
        let r2 = received.clone();
        let srv = start_server(0, move |sub| {
            r2.lock().unwrap().push(sub);
            true
        })
        .await
        .unwrap();

        let client = reqwest::Client::new();
        let check = client
            .get(format!("http://{}/jdcheck.js", srv.addr))
            .send()
            .await
            .unwrap();
        assert_eq!(check.status().as_u16(), 200);
        assert!(check.text().await.unwrap().contains("jdownloader=true"));

        let res = client
            .post(format!("http://{}/flash/add", srv.addr))
            .header("Origin", "https://paylasim.example.org")
            .body("urls=https%3A%2F%2Fcdn.example.org%2Fa.zip%0Ahttp%3A%2F%2F192.168.0.1%2Fx&package=Demo")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 200);
        {
            let list = received.lock().unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].site, "paylasim.example.org");
            assert_eq!(list[0].urls, vec!["https://cdn.example.org/a.zip"]);
            assert_eq!(list[0].dropped_local, 1);
        }

        // 256 KB üstü gövde 413 ile reddedilir.
        let big = "a".repeat(MAX_BODY_BYTES + 10);
        let res_big = client
            .post(format!("http://{}/flash/add", srv.addr))
            .body(big)
            .send()
            .await
            .unwrap();
        assert_eq!(res_big.status().as_u16(), 413);
        srv.stop();
    }
}
