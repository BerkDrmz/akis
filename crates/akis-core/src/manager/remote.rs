//! Uzaktan kontrol, headless sunucu ve cihazlar arası gönderim çekirdeği (N01–N03).
//!
//! - N01: Varsayılan kapalı, LAN ile sınırlı (`is_lan_ip`), varsayılan port `8463`,
//!   6 haneli kod + QR URI ile eşleştirme, eşleşmiş cihaz listesi (eşleşme & son görülme,
//!   kaldırılınca bir sonraki istekten itibaren anında 401 ret, telefondan "Bu cihazı unut"),
//!   sertifika parmak izi doğrulaması, çapraz köken web sayfalarına 403 engeli ve yerleşik
//!   mobil web arayüzü (adres, magnet, `.torrent`, indirme listesi, kuyruklar).
//! - N03: DNS-SD kimliği (`_akis._tcp`, her açılışta değişen geçici kimlik; yalnızca gönderme
//!   penceresi açıkken + 60 sn), açık protokol (`/api/about`, `/api/add`, `/api/file`),
//!   4 MiB parçalı ve kaldığı yerden devam eden + SHA-256 doğrulamalı dosya aktarımı,
//!   mağaza politikası kısıtlı alıcıda önce yerelde indirip dosya aktarma yedeği.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use url::Url;

use super::torrent::TorrentAddOptions;
use super::{AddRequest, DownloadId, Manager, ManagerError, QueueId};

pub const DEFAULT_REMOTE_PORT: u16 = 8463;
pub const SEND_CHUNK_BYTES: usize = 4 * 1024 * 1024; // 4 MiB (N03)
pub const DNSSD_SERVICE_TYPE: &str = "_akis._tcp.local.";
pub const DISCOVERY_LINGER_SECS: i64 = 60;
const PAIRING_TTL_SECS: i64 = 300;
const MAX_HTTP_BODY: usize = 6 * 1024 * 1024; // 4 MiB chunk + başlık/JSON payı

const REMOTE_CONFIG_KEY: &str = "remote_config";
const REMOTE_DEVICES_KEY: &str = "remote_paired_devices";
const REMOTE_PEERS_KEY: &str = "remote_outbound_peers";
/// Eski sürümlerin sertifikaya bağlı olmayan rastgele "parmak izi"; artık kullanılmıyor.
const REMOTE_FINGERPRINT_KEY: &str = "remote_tls_fingerprint";
const REMOTE_TLS_CERT_KEY: &str = "remote_tls_cert";
const REMOTE_TLS_KEY_SECRET: &str = "remote_tls_key";

/// Sunucu tarafındaki TLS akışı (tüm uçlar yalnızca TLS üstünden).
type RemoteIo = tokio_rustls::server::TlsStream<TcpStream>;
const REMOTE_PEER_SECRET_PREFIX: &str = "remote_peer:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteConfig {
    pub enabled: bool,
    pub listen_addr: String,
    pub port: u16,
    pub device_name: String,
    /// N03: Alıcı mağaza sürümü kısıtlaması altındaysa gönderici kısıtlı kaynakları önce kendi indirir.
    pub store_restricted: bool,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen_addr: "0.0.0.0".into(),
            port: DEFAULT_REMOTE_PORT,
            device_name: default_device_name(),
            store_restricted: false,
        }
    }
}

fn default_device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("Akış ({})", s.trim()))
        .unwrap_or_else(|| "Akış".into())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub paired_at: i64,
    pub last_seen: i64,
    /// Ham jeton asla SQLite'ta tutulmaz; yalnızca SHA-256 özeti saklanır (§10).
    pub token_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDeviceView {
    pub id: String,
    pub name: String,
    pub paired_at: i64,
    pub last_seen: i64,
}

impl From<&PairedDevice> for PairedDeviceView {
    fn from(d: &PairedDevice) -> Self {
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            paired_at: d.paired_at,
            last_seen: d.last_seen,
        }
    }
}

/// Dışa giden (gönderim yapılacak) eşleşmiş hedef cihazlar (N03, CLI `pair-with` / `send`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemotePeer {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub fingerprint: String,
    pub paired_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingCodeInfo {
    pub code: String,
    pub expires_at: i64,
    pub qr_uri: String,
    pub fingerprint: String,
    pub port: u16,
}

/// N03: Geçici LAN keşif kimliği — her açılışta değişir; yalnızca gönderme penceresi açıkken + 60 sn etkindir.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryState {
    pub service_type: String,
    pub ephemeral_id: String,
    pub active: bool,
    pub active_until: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAbout {
    pub product: String,
    pub version: String,
    pub protocol: u32,
    pub device_name: String,
    pub fingerprint: String,
    pub store_restricted: bool,
    pub accepts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendOutcome {
    pub mode: String,
    pub remote_id: Option<String>,
    pub bytes_sent: u64,
    pub sha256: Option<String>,
}

#[derive(Default)]
struct ActivePairing {
    code: String,
    expires_at: i64,
}

/// Yarım kalmış gelen dosya. `.akis-incoming/<kimlik>.json` olarak `.part` dosyasının yanında
/// durur; alıcı yeniden başlasa da gönderen kaldığı yerden sürer.
#[derive(Clone, Serialize, Deserialize)]
struct PartialTransfer {
    filename: String,
    total_size: u64,
    expected_sha256: String,
    /// Aktarımı başlatan eşleşmiş cihaz; başka cihaz bu dosyaya yazamaz.
    device_id: String,
    received: u64,
    #[serde(skip)]
    part_path: PathBuf,
}

/// Bu kadar süredir dokunulmamış yarım gelen dosyalar sunucu açılırken silinir.
const INCOMING_STALE_SECS: u64 = 7 * 24 * 3600;

fn transfer_meta_path(dir: &Path, tx_id: &str) -> PathBuf {
    dir.join(format!("{tx_id}.json"))
}

/// Diskteki yarım aktarım; alınan bayt `.part` dosyasının boyunu aşmaz.
fn load_transfer(dir: &Path, tx_id: &str) -> Option<PartialTransfer> {
    let raw = fs::read(transfer_meta_path(dir, tx_id)).ok()?;
    let mut t: PartialTransfer = serde_json::from_slice(&raw).ok()?;
    t.part_path = dir.join(format!("{tx_id}.part"));
    let on_disk = fs::metadata(&t.part_path).map(|m| m.len()).unwrap_or(0);
    t.received = t.received.min(on_disk).min(t.total_size);
    Some(t)
}

fn save_transfer(dir: &Path, tx_id: &str, t: &PartialTransfer) -> Result<(), String> {
    let path = transfer_meta_path(dir, tx_id);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec(t).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Uzun süredir sürdürülmeyen yarım gelen dosyaları siler.
fn prune_incoming(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    for e in rd.flatten() {
        let p = e.path();
        let ours = matches!(
            p.extension().and_then(|x| x.to_str()),
            Some("part" | "json" | "tmp")
        );
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|d| d.as_secs() > INCOMING_STALE_SECS);
        if ours && old {
            let _ = fs::remove_file(&p);
        }
    }
}

/// Gelen parçanın sonucu.
enum ChunkOutcome {
    Partial(u64),
    Complete(PartialTransfer),
}

struct ChunkHeader<'a> {
    tx_id: &'a str,
    device_id: &'a str,
    filename: &'a str,
    total_size: u64,
    offset: u64,
    expected_sha256: &'a str,
}

/// Parçayı yerine yazar. Parça boşluk bırakamaz (`offset` alınan bayttan büyük olamaz) ve
/// dosya boyunu aşamaz; başka bir dosyanın ya da cihazın aktarımına yazılamaz. Hata:
/// `(HTTP kodu, JSON)`; 409 yanıtı göndericinin süreceği `received_bytes` değerini taşır.
fn accept_chunk(
    dir: &Path,
    cache: &mut HashMap<String, PartialTransfer>,
    h: &ChunkHeader<'_>,
    body: &[u8],
) -> Result<ChunkOutcome, (u16, Value)> {
    let end = h.offset.checked_add(body.len() as u64);
    if end.is_none_or(|e| e > h.total_size) {
        return Err((
            400,
            json!({ "error": "chunk exceeds file size", "total_size": h.total_size }),
        ));
    }
    let end = end.unwrap_or_default();
    let existing = cache
        .remove(h.tx_id)
        .or_else(|| load_transfer(dir, h.tx_id));
    let same = |t: &PartialTransfer| {
        t.device_id == h.device_id
            && t.total_size == h.total_size
            && t.filename == h.filename
            && t.expected_sha256 == h.expected_sha256
    };
    let (mut tr, fresh) = match existing {
        Some(t) if same(&t) => (t, false),
        Some(t) if h.offset > 0 => {
            cache.insert(h.tx_id.to_string(), t);
            return Err((
                409,
                json!({ "error": "transfer mismatch", "received_bytes": 0 }),
            ));
        }
        _ if h.offset > 0 => {
            return Err((
                409,
                json!({ "error": "unknown transfer", "received_bytes": 0 }),
            ));
        }
        _ => (
            PartialTransfer {
                filename: h.filename.to_string(),
                total_size: h.total_size,
                expected_sha256: h.expected_sha256.to_string(),
                device_id: h.device_id.to_string(),
                received: 0,
                part_path: dir.join(format!("{}.part", h.tx_id)),
            },
            true,
        ),
    };
    if h.offset > tr.received {
        let received = tr.received;
        cache.insert(h.tx_id.to_string(), tr);
        return Err((
            409,
            json!({ "error": "gap in transfer", "received_bytes": received }),
        ));
    }
    let write = (|| -> Result<(), String> {
        let mut f = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(fresh)
            .open(&tr.part_path)
            .map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(h.offset))
            .map_err(|e| e.to_string())?;
        f.write_all(body).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())
    })();
    if let Err(e) = write {
        if !fresh {
            cache.insert(h.tx_id.to_string(), tr);
        }
        return Err((500, json!({ "error": e })));
    }
    tr.received = tr.received.max(end);
    if tr.received >= tr.total_size {
        let _ = fs::remove_file(transfer_meta_path(dir, h.tx_id));
        return Ok(ChunkOutcome::Complete(tr));
    }
    save_transfer(dir, h.tx_id, &tr).map_err(|e| (500, json!({ "error": e })))?;
    let received = tr.received;
    cache.insert(h.tx_id.to_string(), tr);
    Ok(ChunkOutcome::Partial(received))
}

#[derive(Clone)]
pub struct RemoteServerHandle {
    pub addr: SocketAddr,
    pub fingerprint: String,
    pairing: Arc<Mutex<Option<ActivePairing>>>,
    discovery: Arc<Mutex<DiscoveryState>>,
    stop_tx: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl RemoteServerHandle {
    pub fn stop(&self) {
        if let Some(tx) = self.stop_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }

    /// 6 haneli tek kullanımlık eşleştirme kodu ve QR URI üretir (N01).
    pub fn generate_pairing_code(&self, host_hint: Option<&str>) -> PairingCodeInfo {
        let code = random_6_digit_code();
        let expires_at = now_unix() + PAIRING_TTL_SECS;
        *self.pairing.lock().unwrap() = Some(ActivePairing {
            code: code.clone(),
            expires_at,
        });
        let host = host_hint.unwrap_or("127.0.0.1");
        let port = self.addr.port();
        let qr_uri = format!(
            "akis://pair?host={host}&port={port}&code={code}&fp={}",
            self.fingerprint
        );
        PairingCodeInfo {
            code,
            expires_at,
            qr_uri,
            fingerprint: self.fingerprint.clone(),
            port,
        }
    }

    /// N03: Gönderme penceresi açılınca LAN keşfini etkinleştirir; kapanınca 60 sn sonra durur.
    pub fn set_send_window_open(&self, open: bool) -> DiscoveryState {
        let mut d = self.discovery.lock().unwrap();
        let now = now_unix();
        if open {
            d.active = true;
            d.active_until = now + 3600;
        } else {
            d.active_until = now + DISCOVERY_LINGER_SECS;
            d.active = true;
        }
        d.clone()
    }

    pub fn discovery_state(&self) -> DiscoveryState {
        let mut d = self.discovery.lock().unwrap();
        if d.active && now_unix() > d.active_until {
            d.active = false;
        }
        d.clone()
    }
}

/// `https://ip:port` (eski `http://` da `https://` olur) ya da QR `akis://pair?...` →
/// (temel adres, QR'daki kod, QR'daki parmak izi).
fn parse_pair_target(raw: &str) -> Result<(String, Option<String>, Option<String>), ManagerError> {
    let bad = || ManagerError::Refused("Geçersiz hedef cihaz adresi.".into());
    let u = Url::parse(raw.trim()).map_err(|_| bad())?;
    let (host, port, code, fp) = match u.scheme() {
        "akis" if u.host_str() == Some("pair") => {
            let q: HashMap<String, String> = u.query_pairs().into_owned().collect();
            let host = q.get("host").cloned().ok_or_else(bad)?;
            let port = q
                .get("port")
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(DEFAULT_REMOTE_PORT);
            (host, port, q.get("code").cloned(), q.get("fp").cloned())
        }
        "https" | "http" => (
            u.host_str().ok_or_else(bad)?.to_string(),
            u.port().unwrap_or(DEFAULT_REMOTE_PORT),
            None,
            None,
        ),
        _ => return Err(bad()),
    };
    let host = host.trim_matches(['[', ']']);
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    Ok((format!("https://{host}:{port}"), code, fp))
}

/// Küçük harf onaltılık SHA-256 → `AB:CD:…`.
fn colon_fingerprint(hex_lower: &str) -> String {
    hex_lower
        .as_bytes()
        .chunks(2)
        .map(|c| String::from_utf8_lossy(c).to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join(":")
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    let _ = SystemRandom::new().fill(&mut buf);
    hex::encode(buf)
}

fn random_6_digit_code() -> String {
    let mut buf = [0u8; 4];
    let _ = SystemRandom::new().fill(&mut buf);
    let n = u32::from_be_bytes(buf) % 1_000_000;
    format!("{n:06}")
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub(crate) fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// N01: Uzaktan kontrol yalnızca yerel ağ (LAN) ve loopback adreslerini kabul eder;
/// genel internet (WAN) adresleri reddedilir.
pub fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT / Tailscale LAN
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_lan_ip(IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || (seg0 & 0xfe00) == 0xfc00 // fc00::/7 ULA
                || (seg0 & 0xffc0) == 0xfe80 // fe80::/10 link-local
        }
    }
}

/// Çapraz kökenli web sayfalarının yerel/LAN Akış sunucusuna istek atmasını engeller (N01).
pub fn is_cross_origin_request(headers: &HashMap<String, String>) -> bool {
    let Some(origin) = headers.get("origin") else {
        return false;
    };
    let origin = origin.trim();
    if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
        return true;
    }
    let Ok(parsed) = Url::parse(origin) else {
        return true;
    };
    let Some(req_host) = headers.get("host").map(|s| s.trim()) else {
        return true;
    };
    let origin_host_port = match parsed.port() {
        Some(p) => format!("{}:{p}", parsed.host_str().unwrap_or("")),
        None => parsed.host_str().unwrap_or("").to_string(),
    };
    !origin_host_port.eq_ignore_ascii_case(req_host)
}

fn sanitize_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("dosya.bin");
    let clean: String = base
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .take(180)
        .collect();
    let trimmed = clean.trim_matches([' ', '.']);
    if trimmed.is_empty() {
        "dosya.bin".into()
    } else {
        trimmed.to_string()
    }
}

fn unique_dest(dir: &Path, filename: &str) -> PathBuf {
    let p = dir.join(filename);
    if !p.exists() {
        return p;
    }
    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("dosya");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    for i in 2..10_000 {
        let cand = if ext.is_empty() {
            dir.join(format!("{stem} ({i})"))
        } else {
            dir.join(format!("{stem} ({i}).{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{stem}-{}.{ext}", now_unix()))
}

impl Manager {
    pub fn remote_config(&self) -> RemoteConfig {
        self.store
            .setting::<RemoteConfig>(REMOTE_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_remote_config(&self, cfg: RemoteConfig) -> Result<RemoteConfig, ManagerError> {
        self.store.set_setting(REMOTE_CONFIG_KEY, &cfg)?;
        Ok(cfg)
    }

    /// N01: Sunucu sertifikası ve özel anahtarı; yoksa (ya da anahtar deposunda anahtar yoksa)
    /// yenisi üretilir. Sertifika ayarlarda, özel anahtar anahtar deposunda durur.
    fn remote_tls_material(&self) -> Result<(Vec<u8>, Vec<u8>), ManagerError> {
        let sec = self.secrets.read().unwrap().clone();
        let cert = self
            .store
            .setting::<String>(REMOTE_TLS_CERT_KEY)
            .ok()
            .flatten()
            .and_then(|h| hex::decode(h).ok());
        let key = sec
            .get(REMOTE_TLS_KEY_SECRET)
            .ok()
            .flatten()
            .and_then(|h| hex::decode(h).ok());
        if let (Some(cert), Some(key)) = (cert, key)
            && super::remote_cert::server_config(&cert, &key).is_ok()
        {
            return Ok((cert, key));
        }
        let (cert, key) = super::remote_cert::self_signed_p256(&format!(
            "Akış {}",
            self.remote_config().device_name
        ))
        .map_err(ManagerError::Refused)?;
        sec.set(REMOTE_TLS_KEY_SECRET, &hex::encode(&key))
            .map_err(|e| ManagerError::Refused(format!("TLS anahtarı saklanamadı: {e}")))?;
        self.store
            .set_setting(REMOTE_TLS_CERT_KEY, &hex::encode(&cert))?;
        let _ = self.store.set_setting(REMOTE_FINGERPRINT_KEY, &"");
        Ok((cert, key))
    }

    /// N01: Sunucu TLS sertifikasının SHA-256 parmak izi (`AB:CD:…`). Telefon ve diğer Akış
    /// cihazları bağlantıyı buna sabitler.
    pub fn remote_fingerprint(&self) -> String {
        self.remote_tls_material()
            .map(|(cert, _)| super::remote_cert::display_fingerprint(&cert))
            .unwrap_or_default()
    }

    pub fn list_paired_devices(&self) -> Vec<PairedDeviceView> {
        self.load_paired_devices()
            .iter()
            .map(PairedDeviceView::from)
            .collect()
    }

    fn load_paired_devices(&self) -> Vec<PairedDevice> {
        self.store
            .setting::<Vec<PairedDevice>>(REMOTE_DEVICES_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn save_paired_devices(&self, list: &Vec<PairedDevice>) -> Result<(), ManagerError> {
        self.store.set_setting(REMOTE_DEVICES_KEY, list)?;
        Ok(())
    }

    fn register_paired_device(&self, name: &str) -> Result<(PairedDevice, String), ManagerError> {
        let token = random_hex(32);
        let now = now_unix();
        let dev = PairedDevice {
            id: random_hex(8),
            name: if name.trim().is_empty() {
                "Eşleşmiş cihaz".into()
            } else {
                name.trim().chars().take(64).collect()
            },
            paired_at: now,
            last_seen: now,
            token_hash: sha256_hex(token.as_bytes()),
        };
        let mut list = self.load_paired_devices();
        list.push(dev.clone());
        self.save_paired_devices(&list)?;
        Ok((dev, token))
    }

    fn authenticate_remote_token(&self, token: &str) -> Option<PairedDevice> {
        let want_hash = sha256_hex(token.as_bytes());
        let mut list = self.load_paired_devices();
        let idx = list
            .iter()
            .position(|d| constant_time_eq(&d.token_hash, &want_hash))?;
        list[idx].last_seen = now_unix();
        let dev = list[idx].clone();
        let _ = self.save_paired_devices(&list);
        Some(dev)
    }

    /// N01: Eşleşmiş cihazı kaldırır; bir sonraki istekten itibaren jetonu anında reddedilir!
    pub fn unpair_device(&self, device_id: &str) -> Result<bool, ManagerError> {
        let mut list = self.load_paired_devices();
        let before = list.len();
        list.retain(|d| d.id != device_id);
        if list.len() == before {
            return Ok(false);
        }
        self.save_paired_devices(&list)?;
        Ok(true)
    }

    pub fn list_remote_peers(&self) -> Vec<RemotePeer> {
        self.store
            .setting::<Vec<RemotePeer>>(REMOTE_PEERS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn save_remote_peers(&self, peers: &Vec<RemotePeer>) -> Result<(), ManagerError> {
        self.store.set_setting(REMOTE_PEERS_KEY, peers)?;
        Ok(())
    }

    pub fn remove_remote_peer(&self, peer_id: &str) -> Result<bool, ManagerError> {
        let mut peers = self.list_remote_peers();
        let before = peers.len();
        peers.retain(|p| p.id != peer_id);
        if peers.len() == before {
            return Ok(false);
        }
        self.save_remote_peers(&peers)?;
        let sec = self.secrets.read().unwrap().clone();
        let _ = sec.delete(&format!("{REMOTE_PEER_SECRET_PREFIX}{peer_id}"));
        Ok(true)
    }

    /// N01/N03: Uzaktan kontrol ve Cihaza Gönder sunucusunu başlatır.
    pub async fn start_remote_server(
        self: &Arc<Self>,
        listen_addr: &str,
        port: u16,
    ) -> Result<RemoteServerHandle, ManagerError> {
        let bind_str = format!("{listen_addr}:{port}");
        let listener = TcpListener::bind(&bind_str).await.map_err(|e| {
            ManagerError::Refused(format!("Uzaktan kontrol başlatılamadı ({bind_str}): {e}"))
        })?;
        let addr = listener
            .local_addr()
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let (cert, key) = self.remote_tls_material()?;
        let fingerprint = super::remote_cert::display_fingerprint(&cert);
        let acceptor = tokio_rustls::TlsAcceptor::from(
            super::remote_cert::server_config(&cert, &key).map_err(ManagerError::Refused)?,
        );
        let pairing: Arc<Mutex<Option<ActivePairing>>> = Arc::new(Mutex::new(None));
        let discovery = Arc::new(Mutex::new(DiscoveryState {
            service_type: DNSSD_SERVICE_TYPE.into(),
            ephemeral_id: format!("akis-{}", random_hex(6)),
            active: false,
            active_until: 0,
        }));
        prune_incoming(&self.default_dir().join(".akis-incoming"));
        let transfers: Arc<Mutex<HashMap<String, PartialTransfer>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

        let mgr = Arc::clone(self);
        let pairing_c = pairing.clone();
        let fp_c = fingerprint.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    res = listener.accept() => {
                        let Ok((stream, peer_addr)) = res else { break };
                        // N01: LAN dışından gelen tüm bağlantıları anında reddet.
                        if !is_lan_ip(peer_addr.ip()) {
                            drop(stream);
                            continue;
                        }
                        let m = mgr.clone();
                        let p = pairing_c.clone();
                        let fp = fp_c.clone();
                        let tr = transfers.clone();
                        let acceptor = acceptor.clone();
                        tokio::spawn(async move {
                            // TLS el sıkışması 0x16 ile başlar; düz HTTP'ye yalnızca yönlendirme.
                            let mut first = [0u8; 1];
                            let peek = tokio::time::timeout(
                                Duration::from_secs(15),
                                stream.peek(&mut first),
                            )
                            .await;
                            if !matches!(peek, Ok(Ok(1))) {
                                return;
                            }
                            if first[0] != 0x16 {
                                refuse_plain_http(stream).await;
                                return;
                            }
                            let Ok(Ok(tls)) =
                                tokio::time::timeout(Duration::from_secs(15), acceptor.accept(stream))
                                    .await
                            else {
                                return;
                            };
                            let _ = handle_remote_conn(m, tls, p, fp, tr).await;
                        });
                    }
                }
            }
        });

        Ok(RemoteServerHandle {
            addr,
            fingerprint,
            pairing,
            discovery,
            stop_tx: Arc::new(Mutex::new(Some(stop_tx))),
        })
    }

    /// N03 / CLI `pair-with`: Başka bir Akış cihazıyla 6 haneli kod kullanarak eşleşir.
    /// `base_url` `https://ip:port` ya da QR'daki `akis://pair?host=…&port=…&code=…&fp=…`.
    /// Sunucunun sertifikası görülür; parmak izi verildiyse (QR) karşılaştırılır, verilmediyse
    /// ilk görülen sabitlenir ve kullanıcının ekranlarda karşılaştırması için döner.
    pub async fn pair_with_remote(
        &self,
        base_url: &str,
        code: &str,
        my_name: Option<&str>,
        expected_fingerprint: Option<&str>,
    ) -> Result<RemotePeer, ManagerError> {
        let (base, qr_code, qr_fp) = parse_pair_target(base_url)?;
        let code = if code.trim().is_empty() {
            qr_code.unwrap_or_default()
        } else {
            code.trim().to_string()
        };
        let expected = expected_fingerprint
            .map(str::to_string)
            .or(qr_fp)
            .filter(|s| !s.trim().is_empty())
            .map(|f| {
                crate::rules::normalize_fingerprint(&f).ok_or_else(|| {
                    ManagerError::Refused("Parmak izi 64 onaltılık karakter olmalı.".into())
                })
            })
            .transpose()?;
        let seen = crate::net::certificate(&self.network(), &format!("{base}/"))
            .await
            .map_err(|e| ManagerError::Refused(format!("Hedef cihaza bağlanılamadı: {e}")))?;
        if let Some(exp) = &expected
            && *exp != seen.sha256
        {
            return Err(ManagerError::Refused(
                "Karşı cihazın sertifikası eşleştirme ekranındaki parmak iziyle aynı değil; \
                 araya başka bir cihaz girmiş olabilir. Eşleştirme yapılmadı."
                    .into(),
            ));
        }
        let pinned = seen.sha256.clone();
        let client = self
            .network()
            .client_with(false, std::slice::from_ref(&pinned), None)?;
        let device_name = my_name
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| self.remote_config().device_name);

        let body = json!({ "code": code.trim(), "name": device_name });
        let resp = client
            .post(format!("{base}/api/pair"))
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| ManagerError::Refused(format!("Eşleştirme isteği başarısız: {e}")))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        if !status.is_success() {
            return Err(ManagerError::Refused(format!(
                "Eşleştirme reddedildi ({status}): {text}"
            )));
        }
        let val: Value = serde_json::from_str(&text)
            .map_err(|e| ManagerError::Refused(format!("Geçersiz eşleştirme yanıtı: {e}")))?;
        let token = val
            .get("token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ManagerError::Refused("Sunucu jeton döndürmedi.".into()))?;
        let peer_name = val
            .get("device_name")
            .and_then(|v| v.as_str())
            .unwrap_or(&base)
            .to_string();
        // Sunucunun beyan ettiği değil, TLS'te gerçekten görülen sertifika.
        let fingerprint = colon_fingerprint(&pinned);
        let peer_id = val
            .get("device_id")
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or_else(|| random_hex(8));

        let peer = RemotePeer {
            id: peer_id.clone(),
            name: peer_name,
            base_url: base,
            fingerprint,
            paired_at: now_unix(),
        };
        let sec = self.secrets.read().unwrap().clone();
        sec.set(&format!("{REMOTE_PEER_SECRET_PREFIX}{peer_id}"), token)
            .map_err(|e| ManagerError::Refused(format!("Jeton saklanamadı: {e}")))?;
        let mut peers = self.list_remote_peers();
        peers.retain(|p| p.id != peer.id && p.base_url != peer.base_url);
        peers.push(peer.clone());
        self.save_remote_peers(&peers)?;
        Ok(peer)
    }

    /// N03 / CLI `send`: Eşleşmiş bir cihaza yerel dosya (4 MiB parçalı + kaldığı yerden devam + SHA-256),
    /// magnet veya URL gönderir. Alıcı `store_restricted` ise kısıtlı video bağlantısını önce yerelde indirip
    /// dosya olarak aktarır.
    pub async fn send_to_peer(
        &self,
        peer_id: &str,
        target: &str,
    ) -> Result<SendOutcome, ManagerError> {
        let peer = self
            .list_remote_peers()
            .into_iter()
            .find(|p| p.id == peer_id || p.name.eq_ignore_ascii_case(peer_id))
            .ok_or_else(|| ManagerError::Refused("Eşleşmiş hedef cihaz bulunamadı.".into()))?;
        let sec = self.secrets.read().unwrap().clone();
        let token = sec
            .get(&format!("{REMOTE_PEER_SECRET_PREFIX}{}", peer.id))
            .map_err(|e| ManagerError::Refused(e.to_string()))?
            .ok_or_else(|| {
                ManagerError::Refused("Cihaz jetonu bulunamadı; yeniden eşleştirin.".into())
            })?;

        let (base, _, _) = parse_pair_target(&peer.base_url)?;
        let pinned = crate::rules::normalize_fingerprint(&peer.fingerprint).ok_or_else(|| {
            ManagerError::Refused(
                "Bu cihaz eski, şifresiz sürümle eşleştirilmiş; güvenli bağlantı için yeniden eşleştirin."
                    .into(),
            )
        })?;
        let client = self.network().client_for_peer(&[pinned])?;
        let peer = RemotePeer {
            base_url: base,
            ..peer
        };

        // Alıcı yeteneklerini sorgula (`/api/about`).
        let about: RemoteAbout = client
            .get(format!("{}/api/about", peer.base_url))
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| {
                ManagerError::Refused(format!(
                    "Hedef cihaza ulaşılamadı: {e}. Cihazın sertifikası değiştiyse (ör. yeniden kurulduysa) yeniden eşleştirin."
                ))
            })?
            .text()
            .await
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(|| ManagerError::Refused("Hedef /api/about yanıtı okunamadı.".into()))?;

        // 1. Yerel dosya ise 4 MiB parçalı, kaldığı yerden süren SHA-256 doğrulamalı aktarım (`/api/file`).
        let as_path = Path::new(target);
        if as_path.is_file() {
            return send_file_chunked(&client, &peer.base_url, &token, as_path).await;
        }

        // 2. Magnet bağlantısı ise doğrudan `/api/add` (N03: torrent magnet olarak gider).
        if target.trim().to_ascii_lowercase().starts_with("magnet:?") {
            return send_add_request(
                &client,
                &peer.base_url,
                &token,
                json!({ "magnet": target.trim() }),
            )
            .await;
        }

        // 3. N03 mağaza politikası yedeği: alıcı kısıtlıysa ve bağlantı video/kısıtlı kaynaksa,
        //    gönderici önce yerelde indirip bitmiş dosyayı `/api/file` ile aktarır.
        if about.store_restricted && super::video::looks_like_video_url(target) {
            let local_file = self
                .download_video(super::video::VideoDownloadRequest {
                    url: target.to_string(),
                    ..Default::default()
                })
                .await?;
            return send_file_chunked(&client, &peer.base_url, &token, &local_file).await;
        }

        // 4. Normal bağlantı: adres + istek bilgisiyle `/api/add`.
        send_add_request(
            &client,
            &peer.base_url,
            &token,
            json!({ "url": target.trim() }),
        )
        .await
    }
}

async fn send_add_request(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    payload: Value,
) -> Result<SendOutcome, ManagerError> {
    let resp = client
        .post(format!("{base_url}/api/add"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .body(payload.to_string())
        .send()
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
    let st = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !st.is_success() {
        return Err(ManagerError::Refused(format!(
            "Gönderim reddedildi ({st}): {txt}"
        )));
    }
    let val: Value = serde_json::from_str(&txt).unwrap_or_default();
    Ok(SendOutcome {
        mode: val
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("url")
            .to_string(),
        remote_id: val.get("id").map(|v| v.to_string()),
        bytes_sent: 0,
        sha256: None,
    })
}

/// N03: Dosyayı 4 MiB'lik parçalarla, kaldığı ofsetten devam ederek ve SHA-256 doğrulamasıyla gönderir.
pub async fn send_file_chunked(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    file_path: &Path,
) -> Result<SendOutcome, ManagerError> {
    let meta = fs::metadata(file_path).map_err(|e| ManagerError::Refused(e.to_string()))?;
    let total_size = meta.len();
    let filename = sanitize_filename(
        file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("dosya.bin"),
    );

    // Tam dosya SHA-256 hesapla.
    let mut hasher = Sha256::new();
    {
        let mut f = fs::File::open(file_path).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = f
                .read(&mut buf)
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    }
    let sha_hex = hex::encode(hasher.finalize());
    // Kararlı aktarım kimliği (aynı dosya + özet kesilip sürdürülünce kaldığı yerden devam eder).
    let transfer_id = format!("tx-{}", &sha_hex[..16]);

    // Alıcıda yarım kalmış parça varsa ofsetini öğren (`GET /api/file/{transfer_id}`).
    let mut offset = 0u64;
    if let Ok(r) = client
        .get(format!("{base_url}/api/file/{transfer_id}"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        && r.status().is_success()
        && let Ok(txt) = r.text().await
        && let Ok(v) = serde_json::from_str::<Value>(&txt)
    {
        offset = v
            .get("received_bytes")
            .and_then(|x| x.as_u64())
            .unwrap_or(0)
            .min(total_size);
    }

    let mut f = fs::File::open(file_path).map_err(|e| ManagerError::Refused(e.to_string()))?;
    f.seek(SeekFrom::Start(offset))
        .map_err(|e| ManagerError::Refused(e.to_string()))?;

    let mut buf = vec![0u8; SEND_CHUNK_BYTES];
    let mut last_path: Option<String> = None;
    let mut resyncs = 0;
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        if n == 0 && total_size > 0 {
            break;
        }
        let resp = client
            .post(format!("{base_url}/api/file"))
            .header("Authorization", format!("Bearer {token}"))
            .header("X-Transfer-Id", &transfer_id)
            .header("X-File-Name", &filename)
            .header("X-Total-Size", total_size.to_string())
            .header("X-Chunk-Offset", offset.to_string())
            .header("X-File-Sha256", &sha_hex)
            .body(buf[..n].to_vec())
            .send()
            .await
            .map_err(|e| ManagerError::Refused(format!("Parça gönderimi başarısız: {e}")))?;
        let st = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        // Alıcı başka bir yerde duruyorsa (ör. yeniden başladı) bildirdiği bayttan sür.
        if st.as_u16() == 409
            && resyncs < 3
            && let Ok(v) = serde_json::from_str::<Value>(&txt)
            && let Some(at) = v.get("received_bytes").and_then(|x| x.as_u64())
            && at <= total_size
        {
            resyncs += 1;
            offset = at;
            f.seek(SeekFrom::Start(offset))
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
            continue;
        }
        if !st.is_success() {
            return Err(ManagerError::Refused(format!(
                "Dosya aktarımı reddedildi ({st}): {txt}"
            )));
        }
        if let Ok(v) = serde_json::from_str::<Value>(&txt)
            && let Some(p) = v.get("path").and_then(|x| x.as_str())
        {
            last_path = Some(p.to_string());
        }
        offset += n as u64;
        if offset >= total_size {
            break;
        }
    }

    Ok(SendOutcome {
        mode: "file".into(),
        remote_id: last_path,
        bytes_sent: total_size,
        sha256: Some(sha_hex),
    })
}

/// Şifresiz bağlantı: tarayıcı aynı porttaki `https://` adresine yönlendirilir, API
/// istemcisine 426 döner. İstek gövdesi okunmaz, hiçbir uç çalışmaz.
async fn refuse_plain_http(mut stream: TcpStream) {
    let mut buf = vec![0u8; 8192];
    let mut n = 0;
    while n < buf.len() {
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf[n..])).await {
            Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
            Ok(Ok(k)) => n += k,
        }
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    let host = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("host")
                .then(|| v.trim().to_string())
        })
        .filter(|h| {
            !h.is_empty()
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '[' | ']'))
        });
    let resp = match host {
        Some(h) if head.starts_with("GET / ") || head.starts_with("GET /index.html ") => format!(
            "HTTP/1.1 301 Moved Permanently\r\nLocation: https://{h}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
        _ => {
            let body = r#"{"error":"https required","detail":"Akış uzaktan kontrolü yalnızca https:// ile çalışır; uygulamayı güncelleyip yeniden eşleştirin."}"#;
            format!(
                "HTTP/1.1 426 Upgrade Required\r\nUpgrade: TLS/1.2, HTTP/1.1\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        }
    };
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn handle_remote_conn(
    mgr: Arc<Manager>,
    mut stream: RemoteIo,
    pairing: Arc<Mutex<Option<ActivePairing>>>,
    fingerprint: String,
    transfers: Arc<Mutex<HashMap<String, PartialTransfer>>>,
) -> Result<(), ()> {
    let (method, path, headers, body) = read_http_req(&mut stream).await?;

    // N01: Çapraz kökenli web sayfalarını 403 ile reddet.
    if is_cross_origin_request(&headers) {
        write_json(
            &mut stream,
            403,
            &json!({ "error": "cross-origin web pages are forbidden" }),
        )
        .await;
        return Ok(());
    }

    // 1. Genel (kimlik doğrulamasız) uçlar: mobil arayüz `/`, `/api/about`, `/api/pair`.
    if method == "GET" && (path == "/" || path == "/index.html") {
        write_html(&mut stream, 200, MOBILE_WEB_UI).await;
        return Ok(());
    }

    if method == "GET" && path == "/api/about" {
        let cfg = mgr.remote_config();
        let about = RemoteAbout {
            product: "Akis".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol: 1,
            device_name: cfg.device_name,
            fingerprint,
            store_restricted: cfg.store_restricted,
            accepts: vec!["url".into(), "magnet".into(), "file".into()],
        };
        write_json(
            &mut stream,
            200,
            &serde_json::to_value(about).unwrap_or_default(),
        )
        .await;
        return Ok(());
    }

    if method == "POST" && path == "/api/pair" {
        let val: Value = serde_json::from_slice(&body).unwrap_or_default();
        let code = val
            .get("code")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let dev_name = val
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Telefon");
        let valid = {
            let mut g = pairing.lock().unwrap();
            if let Some(ref active) = *g {
                if now_unix() <= active.expires_at && constant_time_eq(&active.code, code) {
                    *g = None; // Tek kullanımlık
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if !valid {
            write_json(
                &mut stream,
                401,
                &json!({ "error": "invalid or expired pairing code" }),
            )
            .await;
            return Ok(());
        }
        match mgr.register_paired_device(dev_name) {
            Ok((dev, token)) => {
                let cfg = mgr.remote_config();
                write_json(
                    &mut stream,
                    200,
                    &json!({
                        "device_id": dev.id,
                        "token": token,
                        "device_name": cfg.device_name,
                        "fingerprint": fingerprint,
                    }),
                )
                .await;
            }
            Err(e) => write_json(&mut stream, 500, &json!({ "error": e.to_string() })).await,
        }
        return Ok(());
    }

    // 2. Tüm diğer uçlar eşleşmiş cihaz Bearer jetonu ister!
    let token = headers
        .get("authorization")
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .map(str::trim)
        .unwrap_or("");
    let Some(device) = mgr.authenticate_remote_token(token) else {
        write_json(
            &mut stream,
            401,
            &json!({ "error": "unauthorized device token" }),
        )
        .await;
        return Ok(());
    };

    // N01: Telefondan "Bu cihazı unut".
    if method == "POST" && path == "/api/forget-self" {
        let _ = mgr.unpair_device(&device.id);
        write_json(
            &mut stream,
            200,
            &json!({ "forgotten": true, "device_id": device.id }),
        )
        .await;
        return Ok(());
    }

    if method == "GET" && path == "/api/downloads" {
        let list = mgr.list().unwrap_or_default();
        let items: Vec<_> = list.into_iter().map(|r| mgr.to_api_item(r)).collect();
        write_json(
            &mut stream,
            200,
            &json!({ "counts": mgr.api_counts(), "items": items }),
        )
        .await;
        return Ok(());
    }

    if method == "GET" && path == "/api/queues" {
        let queues = mgr.queues().unwrap_or_default();
        write_json(&mut stream, 200, &json!({ "queues": queues })).await;
        return Ok(());
    }

    if method == "POST" && path == "/api/add" {
        let val: Value = serde_json::from_slice(&body).unwrap_or_default();
        if let Some(magnet) = val.get("magnet").and_then(|v| v.as_str()) {
            match mgr.add_magnet(magnet, TorrentAddOptions::default()) {
                Ok(t) => {
                    write_json(
                        &mut stream,
                        200,
                        &json!({ "mode": "magnet", "id": t.id, "torrent": t }),
                    )
                    .await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "error": e.to_string() })).await,
            }
            return Ok(());
        }
        if let Some(b64) = val.get("torrent_base64").and_then(|v| v.as_str()) {
            let Some(bytes) = decode_base64(b64.trim()) else {
                write_json(
                    &mut stream,
                    400,
                    &json!({ "error": "invalid base64 torrent" }),
                )
                .await;
                return Ok(());
            };
            match mgr.add_torrent_bytes(&bytes, TorrentAddOptions::default()) {
                Ok(t) => {
                    write_json(
                        &mut stream,
                        200,
                        &json!({ "mode": "torrent", "id": t.id, "torrent": t }),
                    )
                    .await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "error": e.to_string() })).await,
            }
            return Ok(());
        }
        let Some(url) = val
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        else {
            write_json(
                &mut stream,
                400,
                &json!({ "error": "url, magnet, or torrent_base64 required" }),
            )
            .await;
            return Ok(());
        };
        if url.trim().to_ascii_lowercase().starts_with("magnet:?") {
            match mgr.add_magnet(url.trim(), TorrentAddOptions::default()) {
                Ok(t) => {
                    write_json(&mut stream, 200, &json!({ "mode": "magnet", "id": t.id })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "error": e.to_string() })).await,
            }
            return Ok(());
        }
        let req = AddRequest {
            url: url.trim().to_string(),
            dir: val.get("dir").and_then(|v| v.as_str()).map(PathBuf::from),
            name: val.get("name").and_then(|v| v.as_str()).map(String::from),
            connections: None,
            expected_sha256: val.get("sha256").and_then(|v| v.as_str()).map(String::from),
            settings: Default::default(),
            queue: val.get("queue").and_then(|v| v.as_bool()).unwrap_or(false),
            queue_id: val.get("queue_id").and_then(|v| v.as_i64()),
            category: val
                .get("category")
                .and_then(|v| v.as_str())
                .map(String::from),
            note: Some(format!("Uzaktan eklendi: {}", device.name)),
            on_duplicate: None,
        };
        match mgr.add(req) {
            Ok(rec) => {
                write_json(
                    &mut stream,
                    200,
                    &json!({ "mode": "url", "id": rec.id, "item": mgr.to_api_item(rec) }),
                )
                .await
            }
            Err(e) => write_json(&mut stream, 400, &json!({ "error": e.to_string() })).await,
        }
        return Ok(());
    }

    // N03: Kaldığı yerden devam eden dosya parçası sorgusu (`GET /api/file/{transfer_id}`).
    if method == "GET"
        && let Some(tx_id) = path.strip_prefix("/api/file/")
    {
        let incoming_dir = mgr.default_dir().join(".akis-incoming");
        let received = {
            let mut map = transfers.lock().unwrap();
            if !map.contains_key(tx_id)
                && let Some(t) = load_transfer(&incoming_dir, tx_id)
            {
                map.insert(tx_id.to_string(), t);
            }
            map.get(tx_id)
                .filter(|t| t.device_id == device.id)
                .map(|t| t.received)
                .unwrap_or(0)
        };
        write_json(
            &mut stream,
            200,
            &json!({ "transfer_id": tx_id, "received_bytes": received }),
        )
        .await;
        return Ok(());
    }

    // N03: 4 MiB parçalı dosya alımı + SHA-256 doğrulama (`POST /api/file`).
    if method == "POST" && path == "/api/file" {
        let tx_id = headers
            .get("x-transfer-id")
            .cloned()
            .filter(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .unwrap_or_else(|| format!("tx-{}", random_hex(8)));
        let filename = sanitize_filename(
            headers
                .get("x-file-name")
                .map(String::as_str)
                .unwrap_or("gelen-dosya.bin"),
        );
        let total_size: u64 = headers
            .get("x-total-size")
            .and_then(|s| s.parse().ok())
            .unwrap_or(body.len() as u64);
        let offset: u64 = headers
            .get("x-chunk-offset")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let expected_sha = headers
            .get("x-file-sha256")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        let incoming_dir = mgr.default_dir().join(".akis-incoming");
        if let Err(e) = fs::create_dir_all(&incoming_dir) {
            write_json(&mut stream, 500, &json!({ "error": e.to_string() })).await;
            return Ok(());
        }
        let outcome = {
            let mut map = transfers.lock().unwrap();
            accept_chunk(
                &incoming_dir,
                &mut map,
                &ChunkHeader {
                    tx_id: &tx_id,
                    device_id: &device.id,
                    filename: &filename,
                    total_size,
                    offset,
                    expected_sha256: &expected_sha,
                },
                &body,
            )
        };
        let received = match outcome {
            Err((code, v)) => {
                write_json(&mut stream, code, &v).await;
                return Ok(());
            }
            Ok(ChunkOutcome::Partial(r)) => r,
            Ok(ChunkOutcome::Complete(tr)) => {
                // Tam dosya SHA-256 doğrulaması.
                if !tr.expected_sha256.is_empty() {
                    let mut h = Sha256::new();
                    if let Ok(mut f) = fs::File::open(&tr.part_path) {
                        let mut b = vec![0u8; 64 * 1024];
                        while let Ok(n) = f.read(&mut b) {
                            if n == 0 {
                                break;
                            }
                            h.update(&b[..n]);
                        }
                    }
                    let actual = hex::encode(h.finalize());
                    if !constant_time_eq(&actual, &tr.expected_sha256) {
                        let _ = fs::remove_file(&tr.part_path);
                        write_json(
                        &mut stream,
                        422,
                        &json!({ "error": "sha256 mismatch", "expected": tr.expected_sha256, "actual": actual }),
                    )
                    .await;
                        return Ok(());
                    }
                }
                let _ = fs::create_dir_all(mgr.default_dir());
                let final_path = unique_dest(&mgr.default_dir(), &tr.filename);
                if let Err(e) = fs::rename(&tr.part_path, &final_path) {
                    let _ = fs::copy(&tr.part_path, &final_path);
                    let _ = fs::remove_file(&tr.part_path);
                    if !final_path.is_file() {
                        write_json(&mut stream, 500, &json!({ "error": e.to_string() })).await;
                        return Ok(());
                    }
                }
                write_json(
                    &mut stream,
                    200,
                    &json!({
                        "complete": true,
                        "transfer_id": tx_id,
                        "path": final_path.to_string_lossy(),
                        "bytes": tr.total_size,
                    }),
                )
                .await;
                return Ok(());
            }
        };

        write_json(
            &mut stream,
            202,
            &json!({ "complete": false, "transfer_id": tx_id, "received_bytes": received }),
        )
        .await;
        return Ok(());
    }

    // İndirme eylemleri: POST /api/downloads/{id}/{pause|resume|remove}
    if method == "POST"
        && let Some(rest) = path.strip_prefix("/api/downloads/")
    {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2
            && let Ok(id) = parts[0].parse::<DownloadId>()
        {
            let res = match parts[1] {
                "pause" => Ok(json!({ "paused": mgr.pause(id) })),
                "resume" => mgr.resume(id).map(|_| json!({ "resumed": true })),
                "remove" => mgr.delete(&[id], false).map(|n| json!({ "removed": n })),
                _ => Err(ManagerError::Refused("Bilinmeyen eylem.".into())),
            };
            match res {
                Ok(v) => write_json(&mut stream, 200, &v).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "error": e.to_string() })).await,
            }
            return Ok(());
        }
    }

    // Kuyruk eylemleri: POST /api/queues/{id}/{start|stop}
    if method == "POST"
        && let Some(rest) = path.strip_prefix("/api/queues/")
    {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2
            && let Ok(qid) = parts[0].parse::<QueueId>()
        {
            let res = match parts[1] {
                "start" => mgr.start_queue(qid).map(|n| json!({ "started": n })),
                "stop" => mgr.stop_queue(qid).map(|n| json!({ "stopped": n })),
                _ => Err(ManagerError::Refused("Bilinmeyen kuyruk eylemi.".into())),
            };
            match res {
                Ok(v) => write_json(&mut stream, 200, &v).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "error": e.to_string() })).await,
            }
            return Ok(());
        }
    }

    write_json(&mut stream, 404, &json!({ "error": "not found" })).await;
    Ok(())
}

async fn read_http_req(
    stream: &mut RemoteIo,
) -> Result<(String, String, HashMap<String, String>, Vec<u8>), ()> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = tokio::time::timeout(Duration::from_secs(15), stream.read(&mut tmp))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return Err(());
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let first = lines.next().ok_or(())?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or(())?.to_string();
    let raw_path = parts.next().ok_or(())?;
    let path = raw_path.split('?').next().unwrap_or(raw_path).to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if content_len > MAX_HTTP_BODY {
        return Err(());
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = tokio::time::timeout(Duration::from_secs(30), stream.read(&mut tmp))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_HTTP_BODY {
            return Err(());
        }
    }
    body.truncate(content_len);
    Ok((method, path, headers, body))
}

async fn write_json(stream: &mut RemoteIo, status: u16, val: &Value) {
    let body = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&body).await;
}

async fn write_html(stream: &mut RemoteIo, status: u16, html: &str) {
    let head = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        html.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(html.as_bytes()).await;
}

/// N01: Telefondan veya LAN'daki başka bir cihazdan erişilen yerleşik hafif web arayüzü.
const MOBILE_WEB_UI: &str = r#"<!doctype html>
<html lang="tr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Akış — Uzaktan Kontrol</title>
<style>
:root{color-scheme:light dark;--bg:#0f172a;--card:#1e293b;--fg:#f8fafc;--mut:#94a3b8;--pri:#38bdf8;--bd:#334155}
@media(prefers-color-scheme:light){:root{--bg:#f8fafc;--card:#fff;--fg:#0f172a;--mut:#475569;--pri:#0284c7;--bd:#cbd5e1}}
body{margin:0;font:14px/1.45 system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--fg);padding:16px;max-width:720px;margin-inline:auto}
.card{background:var(--card);border:1px solid var(--bd);border-radius:12px;padding:14px;margin-bottom:12px}
input,button{font:inherit;border-radius:8px;padding:8px 12px;border:1px solid var(--bd);background:transparent;color:inherit}
button{background:var(--pri);color:#fff;border:0;cursor:pointer;font-weight:600}
button.sec{background:transparent;color:inherit;border:1px solid var(--bd)}
.row{display:flex;gap:8px;align-items:center;justify-content:space-between;padding:8px 0;border-bottom:1px solid var(--bd)}
.row:last-child{border:0}.mut{color:var(--mut);font-size:12px}.flex{display:flex;gap:8px;flex-wrap:wrap}
</style></head><body>
<h2>Akış Uzaktan Kontrol</h2>
<div id="pairBox" class="card">
  <p class="mut">Eşleştirmek için Akış'taki 6 haneli kodu girin:</p>
  <div class="flex"><input id="code" placeholder="6 haneli kod" inputmode="numeric"><input id="dname" placeholder="Cihaz adı" value="Telefon"><button onclick="pair()">Eşleştir</button></div>
</div>
<div id="app" style="display:none">
  <div class="card">
    <div class="flex"><input id="url" style="flex:1" placeholder="URL veya magnet:? yapıştırın"><button onclick="addUrl()">Ekle</button></div>
    <div class="flex" style="margin-top:8px"><input type="file" id="tfile" accept=".torrent"><button class="sec" onclick="uploadTorrent()">.torrent ekle</button><button class="sec" onclick="forgetSelf()" style="margin-left:auto">Bu cihazı unut</button></div>
  </div>
  <div class="card"><strong>Kuyruklar</strong><div id="queues"></div></div>
  <div class="card"><strong>İndirmeler</strong><div id="list"></div></div>
</div>
<script>
let tok = localStorage.getItem('akis_remote_tok') || '';
const H = () => ({'Authorization':'Bearer '+tok,'Content-Type':'application/json'});
async function pair(){
  const r = await fetch('/api/pair',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({code:code.value,name:dname.value})});
  const d = await r.json(); if(!r.ok) return alert(d.error||'Hata');
  tok = d.token; localStorage.setItem('akis_remote_tok', tok); init();
}
async function forgetSelf(){
  await fetch('/api/forget-self',{method:'POST',headers:H()});
  tok=''; localStorage.removeItem('akis_remote_tok'); location.reload();
}
async function addUrl(){
  if(!url.value.trim()) return;
  await fetch('/api/add',{method:'POST',headers:H(),body:JSON.stringify({url:url.value.trim()})});
  url.value=''; refresh();
}
async function uploadTorrent(){
  const f = tfile.files[0]; if(!f) return;
  const b = new Uint8Array(await f.arrayBuffer()); let s=''; b.forEach(x=>s+=String.fromCharCode(x));
  await fetch('/api/add',{method:'POST',headers:H(),body:JSON.stringify({torrent_base64:btoa(s)})});
  tfile.value=''; refresh();
}
async function act(id,a){await fetch('/api/downloads/'+id+'/'+a,{method:'POST',headers:H()});refresh();}
async function qact(id,a){await fetch('/api/queues/'+id+'/'+a,{method:'POST',headers:H()});refresh();}
async function refresh(){
  const [dr,qr] = await Promise.all([fetch('/api/downloads',{headers:H()}),fetch('/api/queues',{headers:H()})]);
  if(dr.status===401){tok='';localStorage.removeItem('akis_remote_tok');return init();}
  const d = await dr.json(); const q = await qr.json();
  queues.innerHTML = (q.queues||[]).map(x=>`<div class="row"><span>${x.name}</span><div class="flex"><button class="sec" onclick="qact(${x.id},'start')">Başlat</button><button class="sec" onclick="qact(${x.id},'stop')">Durdur</button></div></div>`).join('');
  list.innerHTML = (d.items||[]).map(x=>`<div class="row"><div><div>${x.name||x.url}</div><div class="mut">${x.status}</div></div><div class="flex"><button class="sec" onclick="act(${x.id},'pause')">Duraklat</button><button class="sec" onclick="act(${x.id},'resume')">Sürdür</button></div></div>`).join('')||'<p class="mut">İndirme yok.</p>';
}
function init(){
  pairBox.style.display = tok ? 'none' : 'block';
  app.style.display = tok ? 'block' : 'none';
  if(tok){refresh(); setInterval(refresh, 4000);}
}
init();
</script></body></html>"#;
