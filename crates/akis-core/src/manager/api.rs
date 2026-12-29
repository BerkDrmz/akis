//! Yerel otomasyon HTTP API'si (M03, §9).
//!
//! - Varsayılan kapalı; yalnızca `127.0.0.1` üzerinde dinler (varsayılan port 17420).
//! - Her istekte `Authorization: Bearer <token>` zorunludur (jeton yalnızca `SecretStore`'da
//!   saklanır, SQLite'a yazılmaz).
//! - Web sayfalarına kapalıdır: `Origin` başlığı taşıyan tarayıcı istekleri `403` ile reddedilir.
//! - Tüm şema `docs/automation-api.schema.json` ve `GET /api/v1/schema` üzerinden yayımlanır.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use sha2::{Digest as _, Sha256};

use super::bencode::sha1_digest;
use super::grabber::GrabOptions;
use super::torrent::TorrentAddOptions;
use super::{AddRequest, Manager, ManagerError};
use crate::rules::DownloadSettings;
use crate::state::{DownloadId, QueueId, Record, Status};

pub const API_CONFIG_KEY: &str = "automation_api";
pub const API_TOKEN_SECRET_KEY: &str = "automation_api_token";
const SCOPED_TOKENS_KEY: &str = "automation_api_scoped_tokens";
pub const DEFAULT_API_PORT: u16 = 17420;
const MAX_HTTP_BODY: usize = 2 * 1024 * 1024; // 2 MiB
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Yayımlanan JSON Şeması (`docs/automation-api.schema.json`).
pub const SCHEMA_JSON: &str = include_str!("../../../../docs/automation-api.schema.json");
/// Yayımlanan OpenAPI 3.1.0 şeması (`docs/openapi-3.1.json`, §9 / §13 #27).
pub const OPENAPI_31_JSON: &str = include_str!("../../../../docs/openapi-3.1.json");

/// Kapsamlı (scoped) otomasyon API jeton yetki düzeyi (§9, §13 #27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenScope {
    Read,
    Write,
    Admin,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopedTokenRecord {
    pub id: String,
    pub name: String,
    pub scope: TokenScope,
    /// Düz jeton asla SQLite'a yazılmaz; yalnızca SHA-256 özeti saklanır.
    pub token_sha256: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationApiConfig {
    pub enabled: bool,
    pub port: u16,
}

impl Default for AutomationApiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_API_PORT,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadCounts {
    pub total: usize,
    pub running: usize,
    pub queued: usize,
    pub paused: usize,
    pub done: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiDownloadItem {
    pub id: DownloadId,
    pub url: String,
    pub name: String,
    pub status: Status,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub bps: f64,
    pub category: Option<String>,
    pub queue_id: Option<QueueId>,
    pub dir: PathBuf,
    pub path: Option<PathBuf>,
    pub file_exists: bool,
    pub private: bool,
    pub error: Option<String>,
    pub note: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Deserialize)]
struct AddDownloadBody {
    url: String,
    dir: Option<PathBuf>,
    name: Option<String>,
    #[serde(default)]
    queue: bool,
    queue_id: Option<QueueId>,
    category: Option<String>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    #[allow(dead_code)]
    silent: bool,
    cookies: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
    expected_sha256: Option<String>,
    note: Option<String>,
    google_account: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BatchChunkBody {
    batch_id: Option<String>,
    #[serde(default)]
    chunk_index: usize,
    #[serde(default = "one")]
    chunk_count: usize,
    urls: Vec<String>,
    dir: Option<PathBuf>,
    #[serde(default)]
    start: bool,
    queue_id: Option<QueueId>,
}

fn one() -> usize {
    1
}

#[derive(Debug, Deserialize)]
struct ResolveBody {
    url: String,
    cookie: Option<String>,
    google_account: Option<String>,
    #[serde(default)]
    direct_bypass: bool,
}

#[derive(Debug, Deserialize)]
struct GrabBody {
    input: String,
    depth: Option<u8>,
    #[serde(default)]
    extensions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct AddTorrentBody {
    magnet: String,
    save_dir: Option<PathBuf>,
    #[serde(default)]
    start_paused: bool,
    #[serde(default)]
    sequential: bool,
}

#[derive(Default)]
struct ChunkStore {
    batches: HashMap<String, (usize, HashMap<usize, Vec<String>>)>,
}

impl ChunkStore {
    fn push(
        &mut self,
        id: String,
        idx: usize,
        total: usize,
        urls: Vec<String>,
    ) -> Option<Vec<String>> {
        let total = total.clamp(1, 256);
        let entry = self
            .batches
            .entry(id.clone())
            .or_insert_with(|| (total, HashMap::new()));
        entry.1.insert(idx, urls);
        if entry.1.len() >= entry.0 {
            let (t, mut chunks) = self.batches.remove(&id)?;
            let mut out = Vec::new();
            for i in 0..t {
                if let Some(mut v) = chunks.remove(&i) {
                    out.append(&mut v);
                }
            }
            return Some(out);
        }
        if self.batches.len() > 32 {
            self.batches.clear();
        }
        None
    }
}

pub struct ApiServerHandle {
    stop: watch::Sender<bool>,
    pub addr: SocketAddr,
}

impl ApiServerHandle {
    pub fn stop(self) {
        let _ = self.stop.send(true);
    }
}

impl Drop for ApiServerHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

pub fn generate_secret_token() -> String {
    let mut bytes = [0u8; 24];
    let _ = SystemRandom::new().fill(&mut bytes);
    hex::encode(bytes)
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
    pub fn automation_api_config(&self) -> AutomationApiConfig {
        self.store
            .setting::<AutomationApiConfig>(API_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_automation_api_config(
        &self,
        cfg: AutomationApiConfig,
    ) -> Result<AutomationApiConfig, ManagerError> {
        self.store.set_setting(API_CONFIG_KEY, &cfg)?;
        Ok(cfg)
    }

    /// Otomasyon API jetonunu `SecretStore`'dan okur; yoksa kriptografik olarak üretip kaydeder.
    pub fn ensure_automation_api_token(&self) -> Result<String, ManagerError> {
        if let Ok(Some(existing)) = self.secrets.read().unwrap().get(API_TOKEN_SECRET_KEY)
            && !existing.trim().is_empty()
        {
            return Ok(existing);
        }
        self.rotate_automation_api_token()
    }

    pub fn rotate_automation_api_token(&self) -> Result<String, ManagerError> {
        let tok = generate_secret_token();
        self.secrets
            .read()
            .unwrap()
            .set(API_TOKEN_SECRET_KEY, &tok)
            .map_err(|e| ManagerError::Refused(format!("API jetonu kaydedilemedi: {e}")))?;
        Ok(tok)
    }

    pub fn api_counts(&self) -> DownloadCounts {
        let list = self.list().unwrap_or_default();
        let mut c = DownloadCounts {
            total: list.len(),
            running: 0,
            queued: 0,
            paused: 0,
            done: 0,
            failed: 0,
        };
        for r in list {
            match r.status {
                Status::Running => c.running += 1,
                Status::Queued => c.queued += 1,
                Status::Paused => c.paused += 1,
                Status::Done => c.done += 1,
                Status::Failed => c.failed += 1,
            }
        }
        c
    }

    pub fn to_api_item(&self, r: Record) -> ApiDownloadItem {
        let file_exists = r.path.as_ref().is_some_and(|p| p.exists());
        let name = r.name.clone().unwrap_or_else(|| {
            r.url
                .split(['?', '#'])
                .next()
                .and_then(|s| s.rsplit('/').next())
                .filter(|s| !s.is_empty())
                .unwrap_or("indirme")
                .to_string()
        });
        ApiDownloadItem {
            id: r.id,
            url: r.url,
            name,
            status: r.status,
            size: r.size,
            downloaded: r.downloaded,
            bps: 0.0,
            category: r.category,
            queue_id: r.queue_id,
            dir: r.dir,
            path: r.path,
            file_exists,
            private: r.settings.private,
            error: r.error,
            note: r.note,
            created_at: r.created_at,
        }
    }

    /// Yerel `127.0.0.1:<port>` üzerinde kimlik doğrulamalı M03 otomasyon API'sini başlatır.
    ///
    /// Ana jeton `Admin` yetkisine sahiptir; ek kapsamlı (`Read`/`Write`/`Admin`) jetonlar
    /// `issue_scoped_api_token` ile üretilir.
    pub fn issue_scoped_api_token(
        &self,
        name: &str,
        scope: TokenScope,
    ) -> Result<(ScopedTokenRecord, String), ManagerError> {
        let raw = generate_secret_token();
        let hash = hex::encode(Sha256::digest(raw.as_bytes()));
        let rec = ScopedTokenRecord {
            id: format!("tok-{}", &hash[..12]),
            name: name.trim().to_string(),
            scope,
            token_sha256: hash,
            created_at: super::now_ms(),
        };
        let mut list = self.list_scoped_api_tokens();
        list.push(rec.clone());
        self.store.set_setting(SCOPED_TOKENS_KEY, &list)?;
        Ok((rec, raw))
    }

    pub fn list_scoped_api_tokens(&self) -> Vec<ScopedTokenRecord> {
        self.store
            .setting::<Vec<ScopedTokenRecord>>(SCOPED_TOKENS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn revoke_scoped_api_token(&self, id: &str) -> Result<bool, ManagerError> {
        let mut list = self.list_scoped_api_tokens();
        let before = list.len();
        list.retain(|t| t.id != id);
        if list.len() != before {
            self.store.set_setting(SCOPED_TOKENS_KEY, &list)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn resolve_token_scope(&self, provided: &str, master_token: &str) -> Option<TokenScope> {
        if provided.is_empty() {
            return None;
        }
        if constant_time_eq(provided.as_bytes(), master_token.as_bytes()) {
            return Some(TokenScope::Admin);
        }
        let provided_hash = hex::encode(Sha256::digest(provided.as_bytes()));
        for t in self.list_scoped_api_tokens() {
            if constant_time_eq(provided_hash.as_bytes(), t.token_sha256.as_bytes()) {
                return Some(t.scope);
            }
        }
        None
    }

    pub async fn start_automation_api(
        self: &Arc<Self>,
        port: u16,
        token: String,
    ) -> std::io::Result<ApiServerHandle> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let addr = listener.local_addr()?;
        let (tx, mut rx) = watch::channel(false);
        let mgr = self.clone();
        let tok = Arc::new(token);
        let chunks = Arc::new(Mutex::new(ChunkStore::default()));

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
                        let t = tok.clone();
                        let c = chunks.clone();
                        tokio::spawn(async move {
                            let _ = handle_api_conn(stream, m, t, c).await;
                        });
                    }
                }
            }
        });

        Ok(ApiServerHandle { stop: tx, addr })
    }
}

async fn handle_api_conn(
    mut stream: TcpStream,
    mgr: Arc<Manager>,
    token: Arc<String>,
    chunks: Arc<Mutex<ChunkStore>>,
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
            return send_json(
                &mut stream,
                431,
                &serde_json::json!({ "error": "Headers too large" }),
            )
            .await;
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let full_target = parts.next().unwrap_or("/");
    let (path, query) = full_target.split_once('?').unwrap_or((full_target, ""));

    let mut content_len = 0usize;
    let mut auth_header: Option<String> = None;
    let mut has_origin = false;
    let mut ws_key: Option<String> = None;
    let mut upgrade_ws = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match kl.as_str() {
                "content-length" => content_len = val.parse().unwrap_or(0),
                "authorization" => auth_header = Some(val.to_string()),
                "origin" => has_origin = true,
                "sec-websocket-key" => ws_key = Some(val.to_string()),
                "upgrade" if val.eq_ignore_ascii_case("websocket") => upgrade_ws = true,
                _ => {}
            }
        }
    }

    // Web sayfalarından gelen çapraz köken isteklerini kesin olarak reddet (CSRF/DNS-rebinding koruması).
    if has_origin {
        return send_json(
            &mut stream,
            403,
            &serde_json::json!({ "error": "Web sayfaları yerel otomasyon API'sine erişemez." }),
        )
        .await;
    }

    // Şema ve OpenAPI 3.1.0 belgesi salt okunurdur; kalan tüm uçlar Bearer token gerektirir.
    if method == "GET" && path == "/api/v1/schema" {
        return send_raw(&mut stream, 200, "application/schema+json", SCHEMA_JSON).await;
    }
    if method == "GET" && path == "/api/v1/openapi.json" {
        return send_raw(&mut stream, 200, "application/json", OPENAPI_31_JSON).await;
    }

    let provided = auth_header
        .as_deref()
        .and_then(|h| {
            h.strip_prefix("Bearer ")
                .or_else(|| h.strip_prefix("bearer "))
        })
        .unwrap_or("");
    let Some(scope) = mgr.resolve_token_scope(provided, &token) else {
        return send_json(
            &mut stream,
            401,
            &serde_json::json!({ "error": "Geçersiz veya eksik Bearer jetonu." }),
        )
        .await;
    };

    // RFC 6455 WebSocket olay akışı (`GET /api/v1/ws`, en az `Read` kapsamı).
    if method == "GET" && path == "/api/v1/ws" && upgrade_ws {
        let Some(key) = ws_key else {
            return send_json(
                &mut stream,
                400,
                &serde_json::json!({ "error": "Sec-WebSocket-Key başlığı eksik." }),
            )
            .await;
        };
        return serve_websocket_events(stream, mgr, &key).await;
    }

    let needed = required_scope(method, path);
    if scope < needed {
        return send_json(
            &mut stream,
            403,
            &serde_json::json!({
                "error": format!("Bu işlem için `{needed:?}` yetkisi gerekli (mevcut: `{scope:?}`).")
            }),
        )
        .await;
    }

    if content_len > MAX_HTTP_BODY {
        return send_json(
            &mut stream,
            413,
            &serde_json::json!({ "error": "İstek gövdesi 2 MB sınırını aşıyor." }),
        )
        .await;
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
        if body.len() > MAX_HTTP_BODY {
            return send_json(
                &mut stream,
                413,
                &serde_json::json!({ "error": "İstek gövdesi 2 MB sınırını aşıyor." }),
            )
            .await;
        }
    }
    body.truncate(content_len.min(MAX_HTTP_BODY));

    let (code, val) = route_api(&mgr, method, path, query, &body, &chunks).await;
    send_json(&mut stream, code, &val).await
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let dv = percent_encoding::percent_decode_str(&v.replace('+', " "))
                .decode_utf8_lossy()
                .into_owned();
            m.insert(k.to_string(), dv);
        }
    }
    m
}

async fn route_api(
    mgr: &Arc<Manager>,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
    chunks: &Arc<Mutex<ChunkStore>>,
) -> (u16, serde_json::Value) {
    let q = parse_query(query);
    match (method, path) {
        ("GET", "/api/v1/health") => (
            200,
            serde_json::json!({
                "product": "Akış",
                "version": env!("CARGO_PKG_VERSION"),
                "api_version": "1",
                "counts": mgr.api_counts()
            }),
        ),
        ("GET", "/api/v1/stats") => {
            let list = mgr.list().unwrap_or_default();
            let dl: u64 = list.iter().map(|r| r.downloaded).sum();
            let sz: u64 = list.iter().filter_map(|r| r.size).sum();
            (
                200,
                serde_json::json!({
                    "counts": mgr.api_counts(),
                    "total_downloaded_bytes": dl,
                    "total_size_bytes": sz,
                    "live_bps": 0.0
                }),
            )
        }
        ("GET", "/api/v1/downloads") => {
            let mut items: Vec<ApiDownloadItem> = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .map(|r| mgr.to_api_item(r))
                .collect();
            if let Some(st) = q.get("status") {
                let low = st.to_ascii_lowercase();
                items.retain(|it| {
                    serde_json::to_value(it.status)
                        .ok()
                        .and_then(|v| v.as_str().map(|s| s == low))
                        .unwrap_or(false)
                });
            }
            if let Some(cat) = q.get("category") {
                items.retain(|it| it.category.as_deref() == Some(cat.as_str()));
            }
            if let Some(search) = q.get("q") {
                let s = search.to_ascii_lowercase();
                items.retain(|it| {
                    it.name.to_ascii_lowercase().contains(&s)
                        || it.url.to_ascii_lowercase().contains(&s)
                });
            }
            if let Some(lim) = q.get("limit").and_then(|v| v.parse::<usize>().ok()) {
                items.truncate(lim.min(1000));
            }
            (
                200,
                serde_json::json!({ "items": items, "counts": mgr.api_counts() }),
            )
        }
        ("GET", "/api/v1/downloads/recent") => {
            let lim = q
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(20)
                .min(200);
            let items: Vec<ApiDownloadItem> = mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .take(lim)
                .map(|r| mgr.to_api_item(r))
                .collect();
            (
                200,
                serde_json::json!({ "items": items, "counts": mgr.api_counts() }),
            )
        }
        ("POST", "/api/v1/downloads") => {
            let Ok(req_body) = serde_json::from_slice::<AddDownloadBody>(body) else {
                return (
                    400,
                    serde_json::json!({ "error": "Geçersiz JSON gövdesi." }),
                );
            };
            let mut settings = DownloadSettings {
                user_agent: req_body.user_agent,
                private: req_body.private,
                ..Default::default()
            };
            if let Some(c) = req_body.cookies.filter(|s| !s.trim().is_empty()) {
                settings.headers.push(("Cookie".into(), c));
            }
            if let Some(r) = req_body.referer.filter(|s| !s.trim().is_empty()) {
                settings.headers.push(("Referer".into(), r));
            }
            let note = match (req_body.note, req_body.google_account) {
                (Some(n), Some(g)) => Some(format!("{n} [google:{g}]")),
                (None, Some(g)) => Some(format!("google:{g}")),
                (n, None) => n,
            };
            match mgr.add(AddRequest {
                hold: false,
                adopt: None,
                url: req_body.url,
                dir: req_body.dir,
                name: req_body.name,
                connections: None,
                expected_sha256: req_body.expected_sha256,
                settings,
                queue: req_body.queue,
                queue_id: req_body.queue_id,
                category: req_body.category,
                note,
                on_duplicate: None,
            }) {
                Ok(rec) => (201, serde_json::json!({ "item": mgr.to_api_item(rec) })),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            }
        }
        ("POST", "/api/v1/downloads/batch") => {
            let Ok(b) = serde_json::from_slice::<BatchChunkBody>(body) else {
                return (
                    400,
                    serde_json::json!({ "error": "Geçersiz toplu ekleme gövdesi." }),
                );
            };
            let all_urls = if b.chunk_count > 1 {
                let bid = b.batch_id.unwrap_or_else(|| "default".into());
                match chunks
                    .lock()
                    .unwrap()
                    .push(bid, b.chunk_index, b.chunk_count, b.urls)
                {
                    Some(collected) => collected,
                    None => {
                        return (
                            202,
                            serde_json::json!({
                                "complete": false,
                                "received_chunks": b.chunk_index + 1,
                                "total_chunks": b.chunk_count
                            }),
                        );
                    }
                }
            } else {
                b.urls
            };
            let mut added = 0usize;
            let mut skipped = 0usize;
            for u in all_urls {
                match mgr.add(AddRequest {
                    hold: false,
                    adopt: None,
                    url: u,
                    dir: b.dir.clone(),
                    name: None,
                    connections: None,
                    expected_sha256: None,
                    settings: DownloadSettings::default(),
                    queue: !b.start,
                    queue_id: b.queue_id,
                    category: None,
                    note: None,
                    on_duplicate: None,
                }) {
                    Ok(_) => added += 1,
                    Err(_) => skipped += 1,
                }
            }
            (
                200,
                serde_json::json!({
                    "complete": true,
                    "received_chunks": b.chunk_count,
                    "total_chunks": b.chunk_count,
                    "added": added,
                    "skipped": skipped
                }),
            )
        }
        ("GET", "/api/v1/queues") => match mgr.queues() {
            Ok(qs) => (200, serde_json::json!({ "queues": qs })),
            Err(e) => (500, serde_json::json!({ "error": e.to_string() })),
        },
        ("GET", "/api/v1/categories") => {
            (200, serde_json::json!({ "categories": mgr.categories() }))
        }
        ("GET", "/api/v1/throttle") => (
            200,
            serde_json::to_value(mgr.throttle_config()).unwrap_or_default(),
        ),
        ("PUT", "/api/v1/throttle") => {
            let Ok(cfg) = serde_json::from_slice::<super::throttle::ThrottleConfig>(body) else {
                return (
                    400,
                    serde_json::json!({ "error": "Geçersiz hız sınırı gövdesi." }),
                );
            };
            match mgr.set_throttle_config(cfg) {
                Ok(saved) => (200, serde_json::to_value(saved).unwrap_or_default()),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            }
        }
        ("GET", "/api/v1/quota") => (
            200,
            serde_json::to_value(mgr.quota_status()).unwrap_or_default(),
        ),
        ("GET", "/api/v1/protocols") => {
            let mut list: Vec<_> = mgr.host_protocols().into_values().collect();
            list.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
            (200, serde_json::json!({ "protocols": list }))
        }
        ("GET", "/api/v1/plugins") => {
            let reference: Vec<_> = super::plugins::reference_plugins()
                .into_iter()
                .map(|(mf, _)| mf)
                .collect();
            (
                200,
                serde_json::json!({
                    "installed": mgr.installed_plugins(),
                    "reference_catalog": reference
                }),
            )
        }
        ("POST", "/api/v1/grab") => {
            let Ok(g) = serde_json::from_slice::<GrabBody>(body) else {
                return (400, serde_json::json!({ "error": "Geçersiz istek." }));
            };
            match mgr
                .grab_links(
                    &g.input,
                    GrabOptions {
                        depth: g.depth,
                        extensions: g.extensions,
                        ..Default::default()
                    },
                )
                .await
            {
                Ok(res) => (200, serde_json::to_value(res).unwrap_or_default()),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            }
        }
        ("POST", "/api/v1/resolve") => {
            let Ok(r) = serde_json::from_slice::<ResolveBody>(body) else {
                return (400, serde_json::json!({ "error": "Geçersiz istek." }));
            };
            let _ = r.google_account;
            match mgr
                .resolve_link(&r.url, r.cookie.as_deref(), r.direct_bypass)
                .await
            {
                Ok(res) => (200, serde_json::json!({ "resolved": res })),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            }
        }
        ("POST", "/mcp") => {
            let Ok(req) = serde_json::from_slice::<serde_json::Value>(body) else {
                return (
                    400,
                    serde_json::json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } }),
                );
            };
            match super::mcp::handle_mcp_request(mgr, &req) {
                Some(resp) => (200, resp),
                None => (202, serde_json::json!({})),
            }
        }
        ("GET", "/api/v1/torrents") => {
            (200, serde_json::json!({ "torrents": mgr.list_torrents() }))
        }
        ("POST", "/api/v1/torrents") => {
            let Ok(t) = serde_json::from_slice::<AddTorrentBody>(body) else {
                return (
                    400,
                    serde_json::json!({ "error": "Geçersiz torrent gövdesi." }),
                );
            };
            match mgr.add_magnet(
                &t.magnet,
                TorrentAddOptions {
                    save_dir: t.save_dir,
                    start_paused: t.start_paused,
                    sequential: t.sequential,
                    ..Default::default()
                },
            ) {
                Ok(rec) => (201, serde_json::json!({ "torrent": rec })),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            }
        }
        _ => route_dynamic_api(mgr, method, path),
    }
}

fn route_dynamic_api(mgr: &Arc<Manager>, method: &str, path: &str) -> (u16, serde_json::Value) {
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    // /api/v1/downloads/{id}[/{action}]
    if segs.len() >= 4
        && segs[0] == "api"
        && segs[1] == "v1"
        && segs[2] == "downloads"
        && let Ok(id) = segs[3].parse::<DownloadId>()
    {
        if segs.len() == 4 && method == "GET" {
            return match mgr
                .list()
                .unwrap_or_default()
                .into_iter()
                .find(|r| r.id == id)
            {
                Some(r) => (200, serde_json::json!({ "item": mgr.to_api_item(r) })),
                None => (404, serde_json::json!({ "error": "İndirme bulunamadı." })),
            };
        }
        if segs.len() == 5 && method == "POST" {
            return match segs[4] {
                "pause" => (200, serde_json::json!({ "paused": mgr.pause(id) })),
                "resume" | "start" => match mgr.resume(id) {
                    Ok(r) => (200, serde_json::json!({ "item": mgr.to_api_item(r) })),
                    Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
                },
                "restart" => match mgr.restart(id) {
                    Ok(r) => (200, serde_json::json!({ "item": mgr.to_api_item(r) })),
                    Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
                },
                "remove" => match mgr.delete(&[id], false) {
                    Ok(n) => (200, serde_json::json!({ "removed": n })),
                    Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
                },
                "delete" => match mgr.delete(&[id], true) {
                    Ok(n) => (200, serde_json::json!({ "deleted": n })),
                    Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
                },
                _ => (404, serde_json::json!({ "error": "Bilinmeyen eylem." })),
            };
        }
    }
    // /api/v1/queues/{id}/{start|stop}
    if segs.len() == 5
        && method == "POST"
        && segs[0] == "api"
        && segs[1] == "v1"
        && segs[2] == "queues"
        && let Ok(qid) = segs[3].parse::<QueueId>()
    {
        return match segs[4] {
            "start" => match mgr.start_queue(qid) {
                Ok(n) => (200, serde_json::json!({ "started": n })),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            },
            "stop" => match mgr.stop_queue(qid) {
                Ok(n) => (200, serde_json::json!({ "stopped": n })),
                Err(e) => (400, serde_json::json!({ "error": e.to_string() })),
            },
            _ => (
                404,
                serde_json::json!({ "error": "Bilinmeyen kuyruk eylemi." }),
            ),
        };
    }
    (404, serde_json::json!({ "error": "Uç bulunamadı." }))
}

async fn send_json(
    stream: &mut TcpStream,
    code: u16,
    val: &serde_json::Value,
) -> std::io::Result<()> {
    let body = serde_json::to_string(val).unwrap_or_else(|_| "{}".into());
    send_raw(stream, code, "application/json; charset=utf-8", &body).await
}

async fn send_raw(stream: &mut TcpStream, code: u16, ct: &str, body: &str) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}

fn required_scope(method: &str, path: &str) -> TokenScope {
    if method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD") {
        return TokenScope::Read;
    }
    if method.eq_ignore_ascii_case("DELETE")
        || path.ends_with("/delete")
        || path.ends_with("/remove")
    {
        return TokenScope::Admin;
    }
    TokenScope::Write
}

async fn write_ws_text_frame(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
    let payload = text.as_bytes();
    let mut header = Vec::with_capacity(10);
    header.push(0x81); // FIN=1, opcode=1 (text)
    if payload.len() < 126 {
        header.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        header.push(126);
        header.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    stream.write_all(&header).await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

async fn serve_websocket_events(
    mut stream: TcpStream,
    mgr: Arc<Manager>,
    ws_key: &str,
) -> std::io::Result<()> {
    let accept_src = format!("{}{WS_GUID}", ws_key.trim());
    let accept = crate::links::base64_encode(&sha1_digest(accept_src.as_bytes()));
    let handshake = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(handshake.as_bytes()).await?;
    stream.flush().await?;

    let hello = serde_json::json!({
        "event": "hello",
        "version": "1",
        "counts": mgr.api_counts(),
    })
    .to_string();
    write_ws_text_frame(&mut stream, &hello).await?;

    let mut rx = mgr.subscribe();
    let mut ping_buf = [0u8; 64];
    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(e) => {
                        if let Ok(json) = serde_json::to_string(&e)
                            && write_ws_text_frame(&mut stream, &json).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let _ = write_ws_text_frame(&mut stream, r#"{"kind":"resync"}"#).await;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            read_res = stream.read(&mut ping_buf) => {
                match read_res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // RFC 6455 Close (opcode 0x8) çerçevesinde temiz kapan.
                        if n > 0 && (ping_buf[0] & 0x0F) == 0x08 {
                            break;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
