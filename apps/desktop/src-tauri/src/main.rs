//! Akış masaüstü kabuğu: arayüz ile `akis-core` arasındaki köprü.
//! Arayüze tek olay kanalı (`akis://event`) açılır; komutlar dar tutulur.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use akis_core::{DownloadError, DownloadOptions, Progress};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::watch;

#[derive(Default)]
struct Downloads {
    next_id: AtomicU64,
    cancels: Mutex<HashMap<u64, Arc<AtomicBool>>>,
}

#[derive(Debug, Deserialize)]
struct StartRequest {
    url: String,
    dir: Option<PathBuf>,
    connections: Option<usize>,
    sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Event {
    Progress {
        id: u64,
        downloaded: u64,
        total: Option<u64>,
        bps: f64,
        connections: usize,
        name: Option<String>,
    },
    Done {
        id: u64,
        path: PathBuf,
        size: u64,
        sha256: String,
    },
    Failed {
        id: u64,
        message: String,
        paused: bool,
    },
}

const EVENT: &str = "akis://event";

fn download_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .download_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
}

#[tauri::command]
fn default_download_dir(app: AppHandle) -> PathBuf {
    download_dir(&app)
}

#[tauri::command]
fn start_download(
    app: AppHandle,
    state: State<'_, Downloads>,
    req: StartRequest,
) -> Result<u64, String> {
    let url = req.url.trim().to_string();
    // Kurala uymayan bağlantı kuyruğa hiç girmez; ayrıntılı hata çekirdekten de gelir.
    if !url.starts_with("https://") {
        return Err(if url.starts_with("http://") {
            "Şifresiz HTTP varsayılan olarak kapalı. Ayarlardan açılabilir (henüz arayüzde yok)."
                .into()
        } else {
            "Yalnızca https:// bağlantıları destekleniyor.".into()
        });
    }
    let id = state.next_id.fetch_add(1, Ordering::Relaxed) + 1;
    let cancel = Arc::new(AtomicBool::new(false));
    state.cancels.lock().unwrap().insert(id, cancel.clone());

    let mut opts = DownloadOptions::new(url, req.dir.unwrap_or_else(|| download_dir(&app)));
    if let Some(c) = req.connections {
        opts.connections = c;
    }
    opts.expected_sha256 = req.sha256.filter(|s| !s.is_empty());

    let (tx, mut rx) = watch::channel(Progress::default());
    let forward = app.clone();
    let forwarder = tauri::async_runtime::spawn(async move {
        while rx.changed().await.is_ok() {
            let p = rx.borrow_and_update().clone();
            let _ = forward.emit(
                EVENT,
                Event::Progress {
                    id,
                    downloaded: p.downloaded,
                    total: p.total,
                    bps: p.bytes_per_sec,
                    connections: p.connections,
                    name: p.name,
                },
            );
        }
    });
    tauri::async_runtime::spawn(async move {
        let result = akis_core::run(opts, Some(tx), cancel).await;
        // `tx` run içinde düştü; son ilerleme olayı sonuç olayından önce gitsin.
        let _ = forwarder.await;
        let event = match result {
            Ok(o) => Event::Done {
                id,
                path: o.path,
                size: o.size,
                sha256: o.sha256,
            },
            Err(e) => Event::Failed {
                id,
                paused: matches!(e, DownloadError::Paused),
                message: e.to_string(),
            },
        };
        let _ = app.emit(EVENT, event);
        app.state::<Downloads>().cancels.lock().unwrap().remove(&id);
    });
    Ok(id)
}

#[tauri::command]
fn cancel_download(state: State<'_, Downloads>, id: u64) {
    if let Some(c) = state.cancels.lock().unwrap().get(&id) {
        c.store(true, Ordering::SeqCst);
    }
}

/// Dosyayı sistem dosya yöneticisinde seçili gösterir. Yalnızca var olan dosya kabul edilir.
#[tauri::command]
fn reveal_in_folder(path: PathBuf) -> Result<(), String> {
    if !path.is_file() {
        return Err("Dosya bulunamadı.".into());
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open")
        .arg("-R")
        .arg(&path)
        .status();
    #[cfg(windows)]
    let r = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open")
        .arg(path.parent().unwrap_or(&path))
        .status();
    r.map(|_| ()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .manage(Downloads::default())
        .invoke_handler(tauri::generate_handler![
            start_download,
            cancel_download,
            reveal_in_folder,
            default_download_dir
        ])
        .run(tauri::generate_context!())
        .expect("Akış başlatılamadı");
}
