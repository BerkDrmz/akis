//! Akış masaüstü kabuğu: arayüz ile `akis_core::Manager` arasındaki ince köprü.
//! Tüm durum çekirdekte ve SQLite'tadır; arayüze tek olay kanalı (`akis://event`) açılır.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

use akis_core::net::TestReport;
use akis_core::{AddRequest, DownloadId, Manager, Network, NetworkConfig, Record, Store};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager as _, State};
use tokio::sync::broadcast::error::RecvError;

const EVENT: &str = "akis://event";

type Mgr = Arc<Manager>;

#[derive(Debug, Deserialize)]
struct AddArgs {
    url: String,
    dir: Option<PathBuf>,
    connections: Option<usize>,
    sha256: Option<String>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
fn default_download_dir(app: AppHandle) -> PathBuf {
    app.path()
        .download_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
}

#[tauri::command]
fn list_downloads(m: State<'_, Mgr>) -> Result<Vec<Record>, String> {
    m.list().map_err(err)
}

// Görev başlatan komutlar async: tokio çalışma zamanında koşmaları gerekir.
#[tauri::command]
async fn add_download(m: State<'_, Mgr>, req: AddArgs) -> Result<Record, String> {
    m.add(AddRequest {
        url: req.url,
        dir: req.dir,
        name: None,
        connections: req.connections,
        expected_sha256: req.sha256,
    })
    .map_err(err)
}

#[tauri::command]
async fn resume_download(m: State<'_, Mgr>, id: DownloadId) -> Result<Record, String> {
    m.resume(id).map_err(err)
}

#[tauri::command]
fn pause_download(m: State<'_, Mgr>, id: DownloadId) -> bool {
    m.pause(id)
}

#[tauri::command]
fn remove_download(m: State<'_, Mgr>, id: DownloadId, delete_partial: bool) -> Result<(), String> {
    m.remove(id, delete_partial).map_err(err)
}

#[tauri::command]
fn get_network(m: State<'_, Mgr>) -> NetworkConfig {
    m.network().config().clone()
}

#[tauri::command]
fn set_network(m: State<'_, Mgr>, cfg: NetworkConfig) -> Result<(), String> {
    m.set_network(cfg).map_err(err)
}

/// Kaydetmeden önce deneme: verilen ayarla tek istek.
#[tauri::command]
async fn test_network(cfg: NetworkConfig) -> Result<TestReport, String> {
    let n = Network::new(cfg).map_err(err)?;
    akis_core::net::test(&n, akis_core::net::TEST_URL).await
}

#[tauri::command]
fn list_interfaces() -> Vec<String> {
    akis_core::net::interfaces()
}

/// Dosyayı sistem dosya yöneticisinde seçili gösterir. Yalnızca var olan dosya kabul edilir.
#[tauri::command]
fn reveal_in_folder(path: PathBuf) -> Result<(), String> {
    if !path.is_file() {
        return Err("Dosya bulunamadı; taşınmış veya silinmiş olabilir.".into());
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
    r.map(|_| ()).map_err(err)
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let db = akis_core::default_db_path()
                .or_else(|| app.path().app_data_dir().ok().map(|d| d.join("akis.db")))
                .ok_or("veritabanı konumu bulunamadı")?;
            let downloads = app
                .path()
                .download_dir()
                .unwrap_or_else(|_| std::env::temp_dir());
            let manager = Manager::new(Arc::new(Store::open(&db)?), downloads)?;
            let mut rx = manager.subscribe();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(e) => {
                            let _ = handle.emit(EVENT, e);
                        }
                        // Arayüz geride kaldıysa ilerleme olayları atlanır; durum olayları kayıttan yeniden okunur.
                        Err(RecvError::Lagged(_)) => {
                            let _ = handle.emit(EVENT, serde_json::json!({ "kind": "resync" }));
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
            });
            app.manage(manager);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            default_download_dir,
            list_downloads,
            add_download,
            resume_download,
            pause_download,
            remove_download,
            reveal_in_folder,
            get_network,
            set_network,
            test_network,
            list_interfaces
        ])
        .run(tauri::generate_context!())
        .expect("Akış başlatılamadı");
}
