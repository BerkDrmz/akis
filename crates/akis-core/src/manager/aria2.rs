//! aria2 uyumlu JSON-RPC 2.0 sunucusu ve Metalink v3/v4 ayrıştırıcısı (M04).
//!
//! - Varsayılan kapalı; yalnızca `127.0.0.1:6800` (isteğe bağlı LAN); gizli anahtar zorunlu
//!   (`token:<secret>` ilk parametre); `Origin` başlığı taşıyan tarayıcı istekleri reddedilir.
//! - Güvenlik: kabuk komutu çalıştıran tüm aria2 seçenekleri (`on-download-*`, `on-bt-*`,
//!   `event-poll`, `rpc-save-upload-metadata` kancaları) sessizce yok sayılır.
//! - Desteklenen yöntemler: `addUri`, `addTorrent`, `addMetalink` (fark), `pause`/`forcePause`/
//!   `pauseAll`/`forcePauseAll`, `unpause`/`unpauseAll`, `remove`/`forceRemove`,
//!   `tellStatus`/`tellActive`/`tellWaiting`/`tellStopped`, `getFiles`/`getUris`/`getServers`/
//!   `getPeers`/`getGlobalStat`, `getOption`/`changeOption`/`getGlobalOption`/
//!   `changeGlobalOption`, `purgeDownloadResult`/`removeDownloadResult`, `getVersion`,
//!   `getSessionInfo`, `saveSession`, `system.multicall`/`system.listMethods`/`system.listNotifications`.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::api::generate_secret_token;
use super::torrent::TorrentAddOptions;
use super::{AddRequest, Manager, ManagerError};
use crate::rules::{DownloadSettings, RuleProxy, parse_header_line};
use crate::state::{DownloadId, Record, Status};

pub const ARIA2_CONFIG_KEY: &str = "aria2_rpc";
pub const ARIA2_SECRET_KEY: &str = "aria2_rpc_secret";
pub const DEFAULT_ARIA2_PORT: u16 = 6800;
const MAX_RPC_BODY: usize = 16 * 1024 * 1024; // 16 MiB (.torrent / Metalink base64 için)

/// Güvenlik gereği sessizce yok sayılan komut çalıştırıcı aria2 seçenekleri (M04).
const BLOCKED_SHELL_OPTIONS: &[&str] = &[
    "on-download-start",
    "on-download-pause",
    "on-download-stop",
    "on-download-complete",
    "on-download-error",
    "on-bt-download-complete",
    "event-poll",
    "rpc-certificate",
    "rpc-private-key",
];

const SUPPORTED_METHODS: &[&str] = &[
    "aria2.addUri",
    "aria2.addTorrent",
    "aria2.addMetalink",
    "aria2.remove",
    "aria2.forceRemove",
    "aria2.pause",
    "aria2.pauseAll",
    "aria2.forcePause",
    "aria2.forcePauseAll",
    "aria2.unpause",
    "aria2.unpauseAll",
    "aria2.tellStatus",
    "aria2.getUris",
    "aria2.getFiles",
    "aria2.getPeers",
    "aria2.getServers",
    "aria2.tellActive",
    "aria2.tellWaiting",
    "aria2.tellStopped",
    "aria2.getOption",
    "aria2.changeOption",
    "aria2.getGlobalOption",
    "aria2.changeGlobalOption",
    "aria2.getGlobalStat",
    "aria2.purgeDownloadResult",
    "aria2.removeDownloadResult",
    "aria2.getVersion",
    "aria2.getSessionInfo",
    "aria2.saveSession",
    "system.multicall",
    "system.listMethods",
    "system.listNotifications",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Aria2Config {
    pub enabled: bool,
    pub port: u16,
    /// Varsayılan `false` (yalnızca `127.0.0.1`); `true` ise `0.0.0.0` (LAN).
    pub allow_lan: bool,
}

impl Default for Aria2Config {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_ARIA2_PORT,
            allow_lan: false,
        }
    }
}

/// Metalink v3 / RFC 5854 v4 dosya kaydı (M04 fark).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetalinkFile {
    pub name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub urls: Vec<String>,
}

/// Metalink v3 (`<metalink version="3.0">`) ve RFC 5854 Metalink v4 XML ayrıştırıcısı.
pub fn parse_metalink_xml(xml: &str) -> Result<Vec<MetalinkFile>, String> {
    if xml.len() > 2 * 1024 * 1024 {
        return Err("Metalink belgesi 2 MB sınırını aşıyor.".into());
    }
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<file") {
        let after = &rest[pos..];
        let Some(end) = after.find("</file>") else {
            break;
        };
        let block = &after[..end];
        let name = extract_attr(block, "name")
            .and_then(|n| crate::name::sanitize(&n))
            .unwrap_or_else(|| format!("dosya-{}", out.len() + 1));
        let size = extract_tag_text(block, "size").and_then(|s| s.parse::<u64>().ok());
        let sha256 = extract_sha256_hash(block);
        let urls = extract_all_urls(block);
        if !urls.is_empty() {
            out.push(MetalinkFile {
                name,
                size,
                sha256,
                urls,
            });
        }
        rest = &after[end + 7..];
        if out.len() >= 500 {
            break;
        }
    }
    if out.is_empty() {
        return Err("Metalink dosyasında geçerli indirme bağlantısı bulunamadı.".into());
    }
    Ok(out)
}

fn extract_attr(tag_block: &str, attr: &str) -> Option<String> {
    let head_end = tag_block.find('>')?;
    let head = &tag_block[..head_end];
    let needle = format!("{attr}=\"");
    let p = head.find(&needle)?;
    let after = &head[p + needle.len()..];
    let end = after.find('"')?;
    Some(after[..end].to_string())
}

fn extract_tag_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let p = block.find(&open)?;
    let after = &block[p + open.len()..];
    let gt = after.find('>')?;
    let body = &after[gt + 1..];
    let end = body.find(&close)?;
    Some(body[..end].trim().to_string())
}

fn extract_sha256_hash(block: &str) -> Option<String> {
    let mut rest = block;
    while let Some(p) = rest.find("<hash") {
        let after = &rest[p..];
        let Some(end) = after.find("</hash>") else {
            break;
        };
        let elem = &after[..end];
        let is_sha256 = extract_attr(elem, "type")
            .is_some_and(|t| t.eq_ignore_ascii_case("sha-256") || t.eq_ignore_ascii_case("sha256"));
        if is_sha256 && let Some(gt) = elem.find('>') {
            let h = elem[gt + 1..].trim().to_ascii_lowercase();
            if h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(h);
            }
        }
        rest = &after[end + 7..];
    }
    None
}

fn extract_all_urls(block: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut rest = block;
    while let Some(p) = rest.find("<url") {
        let after = &rest[p..];
        let Some(end) = after.find("</url>") else {
            break;
        };
        let elem = &after[..end];
        if let Some(gt) = elem.find('>') {
            let u = elem[gt + 1..].trim().replace("&amp;", "&");
            if (u.starts_with("https://")
                || u.starts_with("http://")
                || u.starts_with("ftp://")
                || u.starts_with("ftps://"))
                && !urls.contains(&u)
            {
                urls.push(u);
            }
        }
        rest = &after[end + 6..];
    }
    urls
}

/// aria2 GID dönüşümleri (16 hex karakter; isteğe bağlı özel GID eşlemesi destekli).
pub fn gid_for_download(id: DownloadId) -> String {
    format!("{id:016x}")
}

pub fn gid_for_torrent(id: u64) -> String {
    format!("b0{:014x}", id)
}

#[derive(Default)]
struct RpcRuntime {
    session_id: String,
    custom_gids: HashMap<String, DownloadId>,
    global_options: HashMap<String, String>,
    per_gid_options: HashMap<String, HashMap<String, String>>,
    purged_ids: Vec<DownloadId>,
}

impl RpcRuntime {
    fn new() -> Self {
        Self {
            session_id: generate_secret_token()[..16].to_string(),
            ..Default::default()
        }
    }

    fn resolve_download_id(&self, gid: &str) -> Option<DownloadId> {
        if let Some(&id) = self.custom_gids.get(gid) {
            return Some(id);
        }
        if gid.starts_with("b0") {
            return None;
        }
        i64::from_str_radix(gid, 16).ok()
    }

    fn resolve_torrent_id(&self, gid: &str) -> Option<u64> {
        let hex_part = gid.strip_prefix("b0")?;
        u64::from_str_radix(hex_part, 16).ok()
    }
}

pub struct Aria2ServerHandle {
    stop: watch::Sender<bool>,
    pub addr: SocketAddr,
}

impl Aria2ServerHandle {
    pub fn stop(self) {
        let _ = self.stop.send(true);
    }
}

impl Drop for Aria2ServerHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl Manager {
    pub fn aria2_config(&self) -> Aria2Config {
        self.store
            .setting::<Aria2Config>(ARIA2_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_aria2_config(&self, cfg: Aria2Config) -> Result<Aria2Config, ManagerError> {
        self.store.set_setting(ARIA2_CONFIG_KEY, &cfg)?;
        Ok(cfg)
    }

    pub fn ensure_aria2_secret(&self) -> Result<String, ManagerError> {
        if let Ok(Some(s)) = self.secrets.read().unwrap().get(ARIA2_SECRET_KEY)
            && !s.trim().is_empty()
        {
            return Ok(s);
        }
        self.rotate_aria2_secret()
    }

    pub fn rotate_aria2_secret(&self) -> Result<String, ManagerError> {
        let tok = generate_secret_token();
        self.secrets
            .read()
            .unwrap()
            .set(ARIA2_SECRET_KEY, &tok)
            .map_err(|e| {
                ManagerError::Refused(format!("aria2 gizli anahtarı kaydedilemedi: {e}"))
            })?;
        Ok(tok)
    }

    /// M04: aria2 JSON-RPC 2.0 sunucusunu başlatır. Gizli anahtar zorunludur!
    pub async fn start_aria2_rpc(
        self: &Arc<Self>,
        port: u16,
        allow_lan: bool,
        secret: String,
    ) -> std::io::Result<Aria2ServerHandle> {
        let bind_ip: IpAddr = if allow_lan {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        };
        self.start_aria2_rpc_on(bind_ip, port, secret).await
    }

    /// Belirli bir adreste dinler (ör. `akis serve --listen` ile aynı adres). Yerel ağa yalnızca
    /// istenen adres açılır; `0.0.0.0` yalnızca açıkça verilirse kullanılır.
    pub async fn start_aria2_rpc_on(
        self: &Arc<Self>,
        bind_ip: IpAddr,
        port: u16,
        secret: String,
    ) -> std::io::Result<Aria2ServerHandle> {
        if secret.trim().is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "aria2 gizli anahtarı zorunludur",
            ));
        }
        let listener = TcpListener::bind((bind_ip, port)).await?;
        let addr = listener.local_addr()?;
        let (tx, mut rx) = watch::channel(false);
        let mgr = self.clone();
        let sec = Arc::new(secret);
        let rt = Arc::new(Mutex::new(RpcRuntime::new()));

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = rx.changed() => {
                        if *rx.borrow() {
                            break;
                        }
                    }
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else { continue };
                        let m = mgr.clone();
                        let s = sec.clone();
                        let r = rt.clone();
                        tokio::spawn(async move {
                            let _ = handle_rpc_conn(stream, m, s, r).await;
                        });
                    }
                }
            }
        });

        Ok(Aria2ServerHandle { stop: tx, addr })
    }
}

async fn handle_rpc_conn(
    mut stream: TcpStream,
    mgr: Arc<Manager>,
    secret: Arc<String>,
    rt: Arc<Mutex<RpcRuntime>>,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "zaman aşımı"))??;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 32 * 1024 {
            return write_http_json(&mut stream, 431, &json!({ "error": "Headers too large" }))
                .await;
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_len = 0usize;
    let mut has_origin = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            match kl.as_str() {
                "content-length" => content_len = v.trim().parse().unwrap_or(0),
                "origin" => has_origin = true,
                _ => {}
            }
        }
    }

    // M04 güvenlik: web sayfalarından gelen istekler her zaman reddedilir!
    if has_origin {
        return write_http_json(
            &mut stream,
            403,
            &json!({ "error": "aria2 RPC web sayfalarına kapalıdır." }),
        )
        .await;
    }
    if method != "POST" || (path != "/jsonrpc" && path != "/") {
        return write_http_json(&mut stream, 404, &json!({ "error": "Not Found" })).await;
    }
    if content_len > MAX_RPC_BODY {
        return write_http_json(&mut stream, 413, &json!({ "error": "Payload Too Large" })).await;
    }

    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_len {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "zaman aşımı"))??;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_RPC_BODY {
            return write_http_json(&mut stream, 413, &json!({ "error": "Payload Too Large" }))
                .await;
        }
    }
    body.truncate(content_len.min(MAX_RPC_BODY));

    let Ok(val) = serde_json::from_slice::<Value>(&body) else {
        return write_http_json(
            &mut stream,
            400,
            &rpc_err(Value::Null, -32700, "Parse error"),
        )
        .await;
    };

    let resp = match val {
        Value::Array(batch) => {
            let mut results = Vec::with_capacity(batch.len());
            for req in batch {
                results.push(dispatch_rpc(&mgr, &secret, &rt, req));
            }
            Value::Array(results)
        }
        single => dispatch_rpc(&mgr, &secret, &rt, single),
    };
    write_http_json(&mut stream, 200, &resp).await
}

fn dispatch_rpc(
    mgr: &Arc<Manager>,
    secret: &str,
    rt: &Arc<Mutex<RpcRuntime>>,
    req: Value,
) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = req.get("method").and_then(|v| v.as_str()) else {
        return rpc_err(id, -32600, "Invalid Request");
    };
    let params = req
        .get("params")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // `system.listMethods`, `system.listNotifications` ve `system.multicall` doğrudan işlenir.
    if method == "system.listMethods" {
        return rpc_ok(id, json!(SUPPORTED_METHODS));
    }
    if method == "system.listNotifications" {
        return rpc_ok(
            id,
            json!([
                "aria2.onDownloadStart",
                "aria2.onDownloadPause",
                "aria2.onDownloadStop",
                "aria2.onDownloadComplete",
                "aria2.onDownloadError",
                "aria2.onBtDownloadComplete"
            ]),
        );
    }
    if method == "system.multicall" {
        let Some(calls) = params.first().and_then(|v| v.as_array()) else {
            return rpc_err(id, -32602, "Invalid params for system.multicall");
        };
        let mut results = Vec::with_capacity(calls.len());
        for c in calls {
            let m = c.get("methodName").and_then(|v| v.as_str()).unwrap_or("");
            let p = c.get("params").cloned().unwrap_or_else(|| json!([]));
            let r = dispatch_rpc(
                mgr,
                secret,
                rt,
                json!({ "id": 1, "method": m, "params": p }),
            );
            if let Some(res) = r.get("result") {
                results.push(json!([res]));
            } else if let Some(err) = r.get("error") {
                results.push(err.clone());
            }
        }
        return rpc_ok(id, Value::Array(results));
    }

    // M04: Gizli anahtar (`token:<secret>`) tüm aria2.* yöntemlerinde ZORUNLU!
    let Some(first_tok) = params.first().and_then(|v| v.as_str()) else {
        return rpc_err(id, -32600, "Unauthorized: missing token:<secret>");
    };
    let Some(given) = first_tok.strip_prefix("token:") else {
        return rpc_err(id, -32600, "Unauthorized: missing token:<secret>");
    };
    if !constant_time_eq(given.as_bytes(), secret.as_bytes()) {
        return rpc_err(id, -32600, "Unauthorized");
    }
    let args = &params[1..];

    match execute_aria2_method(mgr, rt, method, args) {
        Ok(res) => rpc_ok(id, res),
        Err((code, msg)) => rpc_err(id, code, &msg),
    }
}

fn sanitize_options(raw: Option<&Map<String, Value>>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(map) = raw else {
        return out;
    };
    for (k, v) in map {
        let kl = k.to_ascii_lowercase();
        if BLOCKED_SHELL_OPTIONS.contains(&kl.as_str()) {
            continue;
        }
        let s = match v {
            Value::String(s) => s.clone(),
            Value::Array(arr) => arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        out.insert(kl, s);
    }
    out
}

fn execute_aria2_method(
    mgr: &Arc<Manager>,
    rt: &Arc<Mutex<RpcRuntime>>,
    method: &str,
    args: &[Value],
) -> Result<Value, (i32, String)> {
    match method {
        "aria2.addUri" => {
            let uris: Vec<String> = args
                .first()
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let Some(primary) = uris.first().cloned() else {
                return Err((-32602, "uris boş olamaz".into()));
            };
            let opts = sanitize_options(args.get(1).and_then(|v| v.as_object()));
            if primary.to_ascii_lowercase().starts_with("magnet:?") {
                let rec = mgr
                    .add_magnet(
                        &primary,
                        TorrentAddOptions {
                            save_dir: opts.get("dir").map(PathBuf::from),
                            start_paused: opts.get("pause").is_some_and(|v| v == "true"),
                            ..Default::default()
                        },
                    )
                    .map_err(|e| (1, e.to_string()))?;
                let gid = gid_for_torrent(rec.id);
                rt.lock().unwrap().per_gid_options.insert(gid.clone(), opts);
                return Ok(Value::String(gid));
            }
            let (req, custom_gid) =
                build_add_request(primary, uris.into_iter().skip(1).collect(), &opts);
            let rec = mgr.add(req).map_err(|e| (1, e.to_string()))?;
            let gid = custom_gid.unwrap_or_else(|| gid_for_download(rec.id));
            let mut g = rt.lock().unwrap();
            g.custom_gids.insert(gid.clone(), rec.id);
            g.per_gid_options.insert(gid.clone(), opts);
            Ok(Value::String(gid))
        }
        "aria2.addTorrent" => {
            let b64 = args
                .first()
                .and_then(|v| v.as_str())
                .ok_or((-32602, "torrent base64 verisi eksik".into()))?;
            let bytes = crate::links::base64_decode(b64.trim())
                .ok_or((-32602, "geçersiz base64".into()))?;
            let opts = sanitize_options(args.get(2).and_then(|v| v.as_object()));
            let selected_files = opts.get("select-file").map(|s| parse_select_file(s));
            let rec = mgr
                .add_torrent_bytes(
                    &bytes,
                    TorrentAddOptions {
                        save_dir: opts.get("dir").map(PathBuf::from),
                        start_paused: opts.get("pause").is_some_and(|v| v == "true"),
                        selected_files,
                        ..Default::default()
                    },
                )
                .map_err(|e| (1, e.to_string()))?;
            let gid = gid_for_torrent(rec.id);
            rt.lock().unwrap().per_gid_options.insert(gid.clone(), opts);
            Ok(Value::String(gid))
        }
        "aria2.addMetalink" => {
            let b64 = args
                .first()
                .and_then(|v| v.as_str())
                .ok_or((-32602, "metalink base64 verisi eksik".into()))?;
            let bytes = crate::links::base64_decode(b64.trim())
                .ok_or((-32602, "geçersiz base64".into()))?;
            let xml = String::from_utf8_lossy(&bytes);
            let files = parse_metalink_xml(&xml).map_err(|e| (1, e))?;
            let opts = sanitize_options(args.get(1).and_then(|v| v.as_object()));
            let mut gids = Vec::new();
            for mf in files {
                let primary = mf.urls[0].clone();
                let mirrors: Vec<String> = mf.urls.into_iter().skip(1).collect();
                let (mut req, _) = build_add_request(primary, mirrors, &opts);
                if req.name.is_none() {
                    req.name = Some(mf.name);
                }
                if req.expected_sha256.is_none() {
                    req.expected_sha256 = mf.sha256;
                }
                let rec = mgr.add(req).map_err(|e| (1, e.to_string()))?;
                let gid = gid_for_download(rec.id);
                rt.lock().unwrap().custom_gids.insert(gid.clone(), rec.id);
                gids.push(Value::String(gid));
            }
            Ok(Value::Array(gids))
        }
        "aria2.pause" | "aria2.forcePause" => {
            let gid = req_gid(args)?;
            let id = rt.lock().unwrap().resolve_download_id(gid);
            if let Some(did) = id {
                mgr.pause(did);
                return Ok(Value::String(gid.to_string()));
            }
            if let Some(tid) = rt.lock().unwrap().resolve_torrent_id(gid) {
                mgr.set_torrent_state(tid, super::torrent::TorrentState::Paused)
                    .map_err(|e| (1, e.to_string()))?;
                return Ok(Value::String(gid.to_string()));
            }
            Err((1, "GID bulunamadı".into()))
        }
        "aria2.pauseAll" | "aria2.forcePauseAll" => {
            mgr.pause_all();
            Ok(Value::String("OK".into()))
        }
        "aria2.unpause" => {
            let gid = req_gid(args)?;
            let id = rt.lock().unwrap().resolve_download_id(gid);
            if let Some(did) = id {
                mgr.resume(did).map_err(|e| (1, e.to_string()))?;
                return Ok(Value::String(gid.to_string()));
            }
            if let Some(tid) = rt.lock().unwrap().resolve_torrent_id(gid) {
                mgr.set_torrent_state(tid, super::torrent::TorrentState::Downloading)
                    .map_err(|e| (1, e.to_string()))?;
                return Ok(Value::String(gid.to_string()));
            }
            Err((1, "GID bulunamadı".into()))
        }
        "aria2.unpauseAll" => {
            for r in mgr.list().unwrap_or_default() {
                if r.status == Status::Paused {
                    let _ = mgr.resume(r.id);
                }
            }
            Ok(Value::String("OK".into()))
        }
        "aria2.remove" | "aria2.forceRemove" => {
            let gid = req_gid(args)?;
            let id = rt.lock().unwrap().resolve_download_id(gid);
            if let Some(did) = id {
                mgr.delete(&[did], false).map_err(|e| (1, e.to_string()))?;
                return Ok(Value::String(gid.to_string()));
            }
            if let Some(tid) = rt.lock().unwrap().resolve_torrent_id(gid) {
                mgr.delete_torrent(tid, false)
                    .map_err(|e| (1, e.to_string()))?;
                return Ok(Value::String(gid.to_string()));
            }
            Err((1, "GID bulunamadı".into()))
        }
        "aria2.tellStatus" => {
            let gid = req_gid(args)?;
            let keys: Option<Vec<String>> = args.get(1).and_then(|v| v.as_array()).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            });
            if let Some(did) = rt.lock().unwrap().resolve_download_id(gid) {
                let rec = mgr
                    .list()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|r| r.id == did)
                    .ok_or((1, "GID bulunamadı".into()))?;
                return Ok(filter_keys(
                    record_to_aria2_status(&rec, gid),
                    keys.as_deref(),
                ));
            }
            Err((1, "GID bulunamadı".into()))
        }
        "aria2.tellActive" => {
            let items: Vec<Value> = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.status == Status::Running)
                .map(|r| record_to_aria2_status(&r, &gid_for_download(r.id)))
                .collect();
            Ok(Value::Array(items))
        }
        "aria2.tellWaiting" => {
            let offset = args.first().and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let num = args.get(1).and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            let items: Vec<Value> = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|r| matches!(r.status, Status::Queued | Status::Paused))
                .skip(offset)
                .take(num)
                .map(|r| record_to_aria2_status(&r, &gid_for_download(r.id)))
                .collect();
            Ok(Value::Array(items))
        }
        "aria2.tellStopped" => {
            let offset = args.first().and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let num = args.get(1).and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            let purged = rt.lock().unwrap().purged_ids.clone();
            let items: Vec<Value> = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|r| {
                    matches!(r.status, Status::Done | Status::Failed) && !purged.contains(&r.id)
                })
                .skip(offset)
                .take(num)
                .map(|r| record_to_aria2_status(&r, &gid_for_download(r.id)))
                .collect();
            Ok(Value::Array(items))
        }
        "aria2.getFiles" => {
            let gid = req_gid(args)?;
            let did = rt
                .lock()
                .unwrap()
                .resolve_download_id(gid)
                .ok_or((1, "GID bulunamadı".into()))?;
            let rec = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .find(|r| r.id == did)
                .ok_or((1, "GID bulunamadı".into()))?;
            Ok(json!([record_file_entry(&rec)]))
        }
        "aria2.getUris" => {
            let gid = req_gid(args)?;
            let did = rt
                .lock()
                .unwrap()
                .resolve_download_id(gid)
                .ok_or((1, "GID bulunamadı".into()))?;
            let rec = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .find(|r| r.id == did)
                .ok_or((1, "GID bulunamadı".into()))?;
            let mut uris = vec![json!({ "status": "used", "uri": rec.url })];
            for m in &rec.settings.mirrors {
                uris.push(json!({ "status": "waiting", "uri": m }));
            }
            Ok(Value::Array(uris))
        }
        "aria2.getServers" => {
            let gid = req_gid(args)?;
            let did = rt
                .lock()
                .unwrap()
                .resolve_download_id(gid)
                .ok_or((1, "GID bulunamadı".into()))?;
            let rec = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .find(|r| r.id == did)
                .ok_or((1, "GID bulunamadı".into()))?;
            Ok(json!([{
                "index": "1",
                "servers": [{ "uri": rec.url, "currentUri": rec.url, "downloadSpeed": "0" }]
            }]))
        }
        "aria2.getPeers" => {
            let gid = req_gid(args)?;
            if let Some(tid) = rt.lock().unwrap().resolve_torrent_id(gid)
                && let Some(tor) = mgr.list_torrents().into_iter().find(|t| t.id == tid)
            {
                let peers: Vec<Value> = tor
                    .peers
                    .into_iter()
                    .map(|p| {
                        json!({
                            "ip": p.ip,
                            "port": p.port.to_string(),
                            "downloadSpeed": p.down_bps.to_string(),
                            "uploadSpeed": p.up_bps.to_string()
                        })
                    })
                    .collect();
                return Ok(Value::Array(peers));
            }
            Ok(json!([]))
        }
        "aria2.getGlobalStat" => {
            let c = mgr.api_counts();
            Ok(json!({
                "downloadSpeed": "0",
                "uploadSpeed": "0",
                "numActive": c.running.to_string(),
                "numWaiting": (c.queued + c.paused).to_string(),
                "numStopped": (c.done + c.failed).to_string(),
                "numStoppedTotal": (c.done + c.failed).to_string()
            }))
        }
        "aria2.getOption" => {
            let gid = req_gid(args)?;
            let map = rt
                .lock()
                .unwrap()
                .per_gid_options
                .get(gid)
                .cloned()
                .unwrap_or_default();
            Ok(json!(map))
        }
        "aria2.changeOption" => {
            let gid = req_gid(args)?;
            let opts = sanitize_options(args.get(1).and_then(|v| v.as_object()));
            rt.lock()
                .unwrap()
                .per_gid_options
                .entry(gid.to_string())
                .or_default()
                .extend(opts);
            Ok(Value::String("OK".into()))
        }
        "aria2.getGlobalOption" => {
            let map = rt.lock().unwrap().global_options.clone();
            Ok(json!(map))
        }
        "aria2.changeGlobalOption" => {
            let opts = sanitize_options(args.first().and_then(|v| v.as_object()));
            rt.lock().unwrap().global_options.extend(opts);
            Ok(Value::String("OK".into()))
        }
        "aria2.purgeDownloadResult" => {
            let stopped: Vec<DownloadId> = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|r| matches!(r.status, Status::Done | Status::Failed))
                .map(|r| r.id)
                .collect();
            rt.lock().unwrap().purged_ids.extend(stopped);
            Ok(Value::String("OK".into()))
        }
        "aria2.removeDownloadResult" => {
            let gid = req_gid(args)?;
            if let Some(did) = rt.lock().unwrap().resolve_download_id(gid) {
                rt.lock().unwrap().purged_ids.push(did);
            }
            Ok(Value::String("OK".into()))
        }
        "aria2.getVersion" => Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "enabledFeatures": ["Async DNS", "BitTorrent", "GZip", "HTTPS", "Message Digest", "Metalink"]
        })),
        "aria2.getSessionInfo" => Ok(json!({ "sessionId": rt.lock().unwrap().session_id })),
        "aria2.saveSession" => Ok(Value::String("OK".into())),
        _ => Err((-32601, format!("Method not found: {method}"))),
    }
}

fn req_gid(args: &[Value]) -> Result<&str, (i32, String)> {
    args.first()
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or((-32602, "gid eksik".into()))
}

fn build_add_request(
    primary: String,
    mirrors: Vec<String>,
    opts: &HashMap<String, String>,
) -> (AddRequest, Option<String>) {
    let mut settings = DownloadSettings {
        user_agent: opts.get("user-agent").cloned(),
        mirrors,
        ..Default::default()
    };
    if let Some(r) = opts.get("referer") {
        settings.headers.push(("Referer".into(), r.clone()));
    }
    if let Some(hdrs) = opts.get("header") {
        for line in hdrs.lines() {
            if let Some(h) = parse_header_line(line) {
                settings.headers.push(h);
            }
        }
    }
    for key in ["all-proxy", "https-proxy", "http-proxy", "ftp-proxy"] {
        if let Some(p) = opts.get(key)
            && !p.trim().is_empty()
        {
            settings.proxy = Some(RuleProxy::Manual {
                url: p.trim().to_string(),
            });
            break;
        }
    }
    let connections = opts
        .get("split")
        .or_else(|| opts.get("max-connection-per-server"))
        .and_then(|s| s.parse::<usize>().ok());
    let expected_sha256 = opts
        .get("checksum")
        .and_then(|c| {
            c.strip_prefix("sha-256=")
                .or_else(|| c.strip_prefix("SHA-256="))
        })
        .map(|s| s.trim().to_ascii_lowercase());
    let custom_gid = opts
        .get("gid")
        .filter(|g| g.len() == 16 && g.bytes().all(|b| b.is_ascii_hexdigit()))
        .cloned();
    let req = AddRequest {
        hold: false,
        adopt: None,
        url: primary,
        dir: opts.get("dir").map(PathBuf::from),
        name: opts.get("out").cloned(),
        connections,
        expected_sha256,
        settings,
        queue: opts.get("pause").is_some_and(|v| v == "true"),
        queue_id: None,
        category: None,
        note: None,
        on_duplicate: None,
    };
    (req, custom_gid)
}

fn parse_select_file(spec: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once('-')
            && let (Ok(s), Ok(e)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>())
        {
            for i in s..=e {
                if i > 0 {
                    out.push(i - 1);
                }
            }
        } else if let Ok(n) = p.parse::<usize>()
            && n > 0
        {
            out.push(n - 1);
        }
    }
    out
}

fn record_file_entry(r: &Record) -> Value {
    let p = r
        .path
        .as_ref()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            r.dir
                .join(r.name.as_deref().unwrap_or("indirme"))
                .to_string_lossy()
                .into_owned()
        });
    json!({
        "index": "1",
        "path": p,
        "length": r.size.unwrap_or(0).to_string(),
        "completedLength": r.downloaded.to_string(),
        "selected": "true",
        "uris": [{ "status": "used", "uri": r.url }]
    })
}

fn record_to_aria2_status(r: &Record, gid: &str) -> Value {
    let status = match r.status {
        Status::Running => "active",
        Status::Queued => "waiting",
        Status::Paused => "paused",
        Status::Done => "complete",
        Status::Failed => "error",
    };
    json!({
        "gid": gid,
        "status": status,
        "totalLength": r.size.unwrap_or(0).to_string(),
        "completedLength": r.downloaded.to_string(),
        "uploadLength": "0",
        "downloadSpeed": "0",
        "uploadSpeed": "0",
        "connections": "0",
        "dir": r.dir.to_string_lossy(),
        "files": [record_file_entry(r)],
        "errorMessage": r.error.clone().unwrap_or_default()
    })
}

fn filter_keys(val: Value, keys: Option<&[String]>) -> Value {
    let Some(ks) = keys else { return val };
    let Value::Object(map) = val else { return val };
    let mut out = Map::new();
    for k in ks {
        if let Some(v) = map.get(k) {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_err(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

async fn write_http_json(stream: &mut TcpStream, code: u16, val: &Value) -> std::io::Result<()> {
    let body = serde_json::to_string(val).unwrap_or_else(|_| "{}".into());
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Headers Too Large",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}
