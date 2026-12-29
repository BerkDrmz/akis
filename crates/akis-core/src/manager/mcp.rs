//! Akış MCP (Model Context Protocol) sunucusu (M05, §9).
//!
//! - JSON-RPC 2.0 tabanlı stdio (`akis mcp`) ve isteğe bağlı yerel Streamable HTTP (`127.0.0.1`).
//! - §9 ve M05 araçları: `search_downloads`, `get_download`, `add_download`, `add_torrent`,
//!   `pause`, `resume`, `retry`, `move`, `remove` (yıkıcı eylem işaretli), `queue_list`,
//!   `queue_start`, `queue_stop`, `get_stats`, `explain_failure`, `list_rules`, `dry_run_rule`.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::torrent::TorrentAddOptions;
use super::{AddRequest, Manager};
use crate::rules::DownloadSettings;
use crate::state::{DownloadId, QueueId, Status};

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// MCP `tools/list` yanıtı (§9 şeması + M05 yetenekleri + `destructiveHint`).
pub fn mcp_tools_catalog() -> Value {
    json!({
        "tools": [
            {
                "name": "search_downloads",
                "description": "List or search Akış downloads by text query, status, category, or queue.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "status": { "type": "string", "enum": ["queued", "running", "paused", "done", "failed"] },
                        "category": { "type": "string" },
                        "queue_id": { "type": "integer" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                    }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "get_download",
                "description": "Inspect a single download by ID, including status, size, path, and disk presence.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": { "id": { "type": "integer" } }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "add_download",
                "description": "Add a download to Akış with optional folder, name, queue, category, and private mode (cookies kept in memory only).",
                "inputSchema": {
                    "type": "object",
                    "required": ["url"],
                    "properties": {
                        "url": { "type": "string" },
                        "dir": { "type": "string" },
                        "name": { "type": "string" },
                        "queue": { "type": "boolean" },
                        "queue_id": { "type": "integer" },
                        "category": { "type": "string" },
                        "private": { "type": "boolean" },
                        "cookies": { "type": "string" },
                        "referer": { "type": "string" },
                        "user_agent": { "type": "string" },
                        "note": { "type": "string" }
                    }
                }
            },
            {
                "name": "add_torrent",
                "description": "Add a BitTorrent download via magnet URI or local .torrent file path.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "magnet": { "type": "string" },
                        "torrent_path": { "type": "string" },
                        "save_dir": { "type": "string" },
                        "start_paused": { "type": "boolean" },
                        "sequential": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "pause",
                "description": "Pause a download by ID, or pause all active downloads when all=true.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "integer" },
                        "all": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "resume",
                "description": "Resume a paused, queued, or failed download by ID.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": { "id": { "type": "integer" } }
                }
            },
            {
                "name": "retry",
                "description": "Retry or restart a download from scratch by ID.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "integer" },
                        "restart": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "move",
                "description": "Move a download to a different queue and/or category.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "integer" },
                        "queue_id": { "type": ["integer", "null"] },
                        "category": { "type": ["string", "null"] }
                    }
                }
            },
            {
                "name": "remove",
                "description": "Remove a download from the list, optionally moving the downloaded file to Trash (destructive).",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": {
                        "id": { "type": "integer" },
                        "trash_file": { "type": "boolean", "default": false }
                    }
                },
                "annotations": { "destructiveHint": true }
            },
            {
                "name": "queue_list",
                "description": "List all Akış download queues and their running state.",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "queue_start",
                "description": "Start a download queue by ID (defaults to main queue).",
                "inputSchema": {
                    "type": "object",
                    "properties": { "queue_id": { "type": "integer" } }
                }
            },
            {
                "name": "queue_stop",
                "description": "Stop a running download queue by ID (defaults to main queue).",
                "inputSchema": {
                    "type": "object",
                    "properties": { "queue_id": { "type": "integer" } }
                }
            },
            {
                "name": "get_stats",
                "description": "Get download counts by status and total transferred bytes.",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "explain_failure",
                "description": "Explain why a download failed and list suggested one-click fixes.",
                "inputSchema": {
                    "type": "object",
                    "required": ["id"],
                    "properties": { "id": { "type": "integer" } }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "list_rules",
                "description": "List configured per-site connection rules (excluding secrets).",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "dry_run_rule",
                "description": "Evaluate which per-site rule and category would match a given URL without downloading.",
                "inputSchema": {
                    "type": "object",
                    "required": ["url"],
                    "properties": { "url": { "type": "string" } }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "get_throttle",
                "description": "Get the active global speed limiter, time-of-day windows, and rolling quota configuration.",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "set_throttle",
                "description": "Enable/disable or update the global speed limit (bytes per second).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean" },
                        "global_bps": { "type": "integer", "minimum": 0 }
                    }
                }
            },
            {
                "name": "get_quota",
                "description": "Inspect rolling N-hour data quota usage, limit, and exceeded status.",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "list_protocols",
                "description": "List learned per-host HTTP/2 and Alt-Svc (HTTP/3) protocol profiles.",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "list_plugins",
                "description": "List installed Ed25519-signed WASM plugins and the reference plugin catalog.",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true }
            }
        ]
    })
}

/// Tek bir MCP JSON-RPC 2.0 isteğini işler (bildirim ise `None` döner).
pub fn handle_mcp_request(mgr: &Arc<Manager>, req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = req.get("id").cloned();

    // Bildirim (id yok) yanıt istemez.
    if id.is_none() || method == "notifications/initialized" {
        return None;
    }
    let id = id.unwrap();
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "akis-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),
        "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": mcp_tools_catalog()
        })),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (is_err, payload) = match call_tool(mgr, name, &args) {
                Ok(v) => (false, v),
                Err(msg) => (true, json!({ "error": msg })),
            };
            let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": payload,
                    "isError": is_err
                }
            }))
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        })),
    }
}

fn call_tool(mgr: &Arc<Manager>, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "search_downloads" => {
            let mut items: Vec<_> = mgr
                .list()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|r| mgr.to_api_item(r))
                .collect();
            if let Some(q) = args.get("query").and_then(|v| v.as_str()) {
                let low = q.to_ascii_lowercase();
                items.retain(|it| {
                    it.name.to_ascii_lowercase().contains(&low)
                        || it.url.to_ascii_lowercase().contains(&low)
                });
            }
            if let Some(st) = args.get("status").and_then(|v| v.as_str()) {
                let low = st.to_ascii_lowercase();
                items.retain(|it| {
                    serde_json::to_value(it.status)
                        .ok()
                        .and_then(|v| v.as_str().map(|s| s == low))
                        .unwrap_or(false)
                });
            }
            if let Some(cat) = args.get("category").and_then(|v| v.as_str()) {
                items.retain(|it| it.category.as_deref() == Some(cat));
            }
            if let Some(qid) = args.get("queue_id").and_then(|v| v.as_i64()) {
                items.retain(|it| it.queue_id == Some(qid));
            }
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50)
                .min(500) as usize;
            items.truncate(limit);
            Ok(json!({ "items": items, "counts": mgr.api_counts() }))
        }
        "get_download" => {
            let id = req_id(args)?;
            let rec = mgr
                .list()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or("İndirme bulunamadı.")?;
            Ok(json!({ "item": mgr.to_api_item(rec) }))
        }
        "add_download" => {
            let url = args
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or("url alanı gerekli.")?
                .to_string();
            let mut settings = DownloadSettings {
                user_agent: args
                    .get("user_agent")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                private: args
                    .get("private")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                ..Default::default()
            };
            if let Some(c) = args
                .get("cookies")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                settings.headers.push(("Cookie".into(), c.to_string()));
            }
            if let Some(r) = args
                .get("referer")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                settings.headers.push(("Referer".into(), r.to_string()));
            }
            let rec = mgr
                .add(AddRequest {
                    hold: false,
                    adopt: None,
                    url,
                    dir: args.get("dir").and_then(|v| v.as_str()).map(PathBuf::from),
                    name: args.get("name").and_then(|v| v.as_str()).map(String::from),
                    connections: None,
                    expected_sha256: None,
                    settings,
                    queue: args.get("queue").and_then(|v| v.as_bool()).unwrap_or(false),
                    queue_id: args.get("queue_id").and_then(|v| v.as_i64()),
                    category: args
                        .get("category")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    note: args.get("note").and_then(|v| v.as_str()).map(String::from),
                    on_duplicate: None,
                })
                .map_err(|e| e.to_string())?;
            Ok(json!({ "item": mgr.to_api_item(rec) }))
        }
        "add_torrent" => {
            let opts = TorrentAddOptions {
                save_dir: args
                    .get("save_dir")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from),
                start_paused: args
                    .get("start_paused")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                sequential: args
                    .get("sequential")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                ..Default::default()
            };
            let rec = if let Some(mag) = args.get("magnet").and_then(|v| v.as_str()) {
                mgr.add_magnet(mag, opts).map_err(|e| e.to_string())?
            } else if let Some(path) = args.get("torrent_path").and_then(|v| v.as_str()) {
                let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                mgr.add_torrent_bytes(&bytes, opts)
                    .map_err(|e| e.to_string())?
            } else {
                return Err("magnet veya torrent_path gerekli.".into());
            };
            Ok(json!({ "torrent": rec }))
        }
        "pause" => {
            if args.get("all").and_then(|v| v.as_bool()) == Some(true) {
                mgr.pause_all();
                return Ok(json!({ "paused_all": true }));
            }
            let id = req_id(args)?;
            Ok(json!({ "id": id, "paused": mgr.pause(id) }))
        }
        "resume" => {
            let id = req_id(args)?;
            let rec = mgr.resume(id).map_err(|e| e.to_string())?;
            Ok(json!({ "item": mgr.to_api_item(rec) }))
        }
        "retry" => {
            let id = req_id(args)?;
            let restart = args
                .get("restart")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let rec = if restart {
                mgr.restart(id).map_err(|e| e.to_string())?
            } else {
                mgr.resume(id).map_err(|e| e.to_string())?
            };
            Ok(json!({ "item": mgr.to_api_item(rec) }))
        }
        "move" => {
            let id = req_id(args)?;
            if let Some(qval) = args.get("queue_id") {
                let qid = qval.as_i64();
                mgr.move_to_queue(&[id], qid).map_err(|e| e.to_string())?;
            }
            if let Some(cval) = args.get("category") {
                let cat = cval.as_str();
                mgr.set_category(&[id], cat).map_err(|e| e.to_string())?;
            }
            let rec = mgr
                .list()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or("İndirme bulunamadı.")?;
            Ok(json!({ "item": mgr.to_api_item(rec) }))
        }
        "remove" => {
            let id = req_id(args)?;
            let trash_file = args
                .get("trash_file")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let removed = mgr.delete(&[id], trash_file).map_err(|e| e.to_string())?;
            Ok(json!({ "id": id, "removed": removed, "trashed_file": trash_file }))
        }
        "queue_list" => {
            let queues = mgr.queues().map_err(|e| e.to_string())?;
            Ok(json!({ "queues": queues }))
        }
        "queue_start" => {
            let qid: QueueId = args
                .get("queue_id")
                .and_then(|v| v.as_i64())
                .unwrap_or(crate::MAIN_QUEUE);
            let started = mgr.start_queue(qid).map_err(|e| e.to_string())?;
            Ok(json!({ "queue_id": qid, "started": started }))
        }
        "queue_stop" => {
            let qid: QueueId = args
                .get("queue_id")
                .and_then(|v| v.as_i64())
                .unwrap_or(crate::MAIN_QUEUE);
            let stopped = mgr.stop_queue(qid).map_err(|e| e.to_string())?;
            Ok(json!({ "queue_id": qid, "stopped": stopped }))
        }
        "get_stats" => {
            let list = mgr.list().map_err(|e| e.to_string())?;
            let dl: u64 = list.iter().map(|r| r.downloaded).sum();
            let sz: u64 = list.iter().filter_map(|r| r.size).sum();
            Ok(json!({
                "counts": mgr.api_counts(),
                "total_downloaded_bytes": dl,
                "total_size_bytes": sz
            }))
        }
        "explain_failure" => {
            let id = req_id(args)?;
            let rec = mgr
                .list()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or("İndirme bulunamadı.")?;
            if rec.status != Status::Failed {
                return Ok(
                    json!({ "id": id, "status": rec.status, "message": "Bu indirme başarısız durumda değil." }),
                );
            }
            let code = rec.error_code.unwrap_or(crate::explain::Code::Network);
            let info = crate::explain::explain(code);
            Ok(json!({
                "id": id,
                "code": code,
                "error": rec.error,
                "explanation": info
            }))
        }
        "list_rules" => {
            let rules = mgr.site_rules();
            Ok(json!({ "rules": rules }))
        }
        "dry_run_rule" => {
            let raw = args
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or("url alanı gerekli.")?;
            let u = url::Url::parse(raw).map_err(|_| "Geçersiz URL.")?;
            let rules = mgr.site_rules();
            let matched = rules
                .iter()
                .find(|r| crate::rules::site_matches(&r.site, &u))
                .cloned();
            let cats = mgr.categories();
            let fname = u
                .path_segments()
                .and_then(|mut s| s.rfind(|p| !p.is_empty()));
            let cat = crate::categories::classify(&cats, fname, Some(&u)).map(|c| c.id.clone());
            Ok(json!({
                "url": raw,
                "matched_rule": matched,
                "matched_category": cat
            }))
        }
        "get_throttle" => serde_json::to_value(mgr.throttle_config()).map_err(|e| e.to_string()),
        "set_throttle" => {
            let mut cfg = mgr.throttle_config();
            if let Some(en) = args.get("enabled").and_then(|v| v.as_bool()) {
                cfg.enabled = en;
            }
            if let Some(bps) = args.get("global_bps").and_then(|v| v.as_u64()) {
                cfg.global_bps = bps;
            }
            let saved = mgr.set_throttle_config(cfg).map_err(|e| e.to_string())?;
            serde_json::to_value(saved).map_err(|e| e.to_string())
        }
        "get_quota" => serde_json::to_value(mgr.quota_status()).map_err(|e| e.to_string()),
        "list_protocols" => {
            let mut list: Vec<_> = mgr.host_protocols().into_values().collect();
            list.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
            Ok(json!({ "protocols": list }))
        }
        "list_plugins" => {
            let reference: Vec<_> = super::plugins::reference_plugins()
                .into_iter()
                .map(|(mf, _)| mf)
                .collect();
            Ok(json!({
                "installed": mgr.installed_plugins(),
                "reference_catalog": reference
            }))
        }
        other => Err(format!("Bilinmeyen MCP aracı: {other}")),
    }
}

fn req_id(args: &Value) -> Result<DownloadId, String> {
    args.get("id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| "id alanı gerekli.".into())
}

/// Standart girdi/çıktı üzerinden satır tabanlı JSON-RPC 2.0 MCP sunucusu (`akis mcp`).
pub fn run_mcp_stdio<R: BufRead, W: Write>(
    mgr: &Arc<Manager>,
    reader: R,
    mut writer: W,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_mcp_request(mgr, &req),
            Err(_) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Parse error" }
            })),
        };
        if let Some(r) = resp {
            let s = serde_json::to_string(&r).unwrap_or_else(|_| "{}".into());
            writeln!(writer, "{s}")?;
            writer.flush()?;
        }
    }
    Ok(())
}
