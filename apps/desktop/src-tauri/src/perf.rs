//! Performans ölçümü (`docs/PERF.md`). Yalnızca `AKIS_PERF` tanımlıyken etkin; aksi hâlde
//! komutlar hiçbir şey yapmaz ve hiçbir şey yazılmaz.
//!
//! İşaretler standart hataya tek satır JSON olarak yazılır: `AKIS_PERF {"name":…,"at_ms":…}`.
//! `at_ms` Unix zamanı (ms); ölçüm betiği süreci başlattığı anla farkını alır.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static MODE: OnceLock<Option<String>> = OnceLock::new();

fn mode() -> Option<&'static str> {
    MODE.get_or_init(|| std::env::var("AKIS_PERF").ok().filter(|v| !v.is_empty()))
        .as_deref()
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Rust tarafındaki bir işaret (ör. `main`, `setup`).
pub fn mark(name: &str) {
    if mode().is_some() {
        emit(name, now_ms(), serde_json::Value::Null);
    }
}

fn emit(name: &str, at_ms: f64, data: serde_json::Value) {
    let line = serde_json::json!({ "name": name, "at_ms": at_ms, "data": data });
    eprintln!("AKIS_PERF {line}");
}

/// Arayüz hangi ölçümü yapacağını sorar: `null` (kapalı), `"1"` (yalnızca ilk çizim) ya da `"scroll"`.
#[tauri::command]
pub fn perf_mode() -> Option<String> {
    mode().map(str::to_owned)
}

/// Arayüzün işareti. Zamanı arayüz verir (`performance.timeOrigin + now()`), çünkü IPC gecikmesi
/// ölçüme karışmasın.
#[tauri::command]
pub fn perf_mark(name: String, at_ms: f64, data: Option<serde_json::Value>) {
    if mode().is_some() {
        emit(&name, at_ms, data.unwrap_or(serde_json::Value::Null));
    }
}
