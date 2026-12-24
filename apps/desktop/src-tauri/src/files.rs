//! Sağ tık menüsü ve özellikler penceresi köprüsü (B09, B10, B11, B14): taşıma, yeniden
//! adlandırma, yeniden indirme, özetler, geçmiş, "Birlikte aç" ve hızlı bakış.
//!
//! Dosya açan komutlar yol değil indirme kimliği alır: yalnızca Akış'ın indirdiği dosyalara
//! dokunulur.

use std::path::{Path, PathBuf};

use akis_core::checksum::{Algo, Check};
use akis_core::state::LogEntry;
use akis_core::{DownloadId, Record, Status};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{Mgr, err};

/// Uzun dosya işlerini (başka diske taşıma, özet) arayüzü dondurmadan yürütür.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}

pub(crate) fn done_path(m: &Mgr, id: DownloadId) -> Result<PathBuf, String> {
    let en = lang::is_en_pref(m.preferences().language);
    let r = m.store().get(id).map_err(err)?;
    match r.path {
        // Galeri bir klasördür.
        Some(p) if r.status == Status::Done && p.exists() => Ok(p),
        _ => Err(t(
            en,
            "Dosya bulunamadı; taşınmış veya silinmiş olabilir.",
            "File not found; it may have been moved or deleted.",
        )
        .into()),
    }
}

#[tauri::command]
pub async fn relocate_download(
    m: State<'_, Mgr>,
    id: DownloadId,
    dir: Option<PathBuf>,
    name: Option<String>,
) -> Result<Record, String> {
    let m = m.inner().clone();
    blocking(move || m.relocate(id, dir, name.as_deref()).map_err(err)).await
}

#[tauri::command]
pub async fn redownload(m: State<'_, Mgr>, id: DownloadId) -> Result<Record, String> {
    m.redownload(id).map_err(err)
}

#[derive(Debug, Serialize)]
pub struct Sum {
    algo: Algo,
    label: &'static str,
    value: String,
}

#[tauri::command]
pub async fn compute_checksums(
    m: State<'_, Mgr>,
    id: DownloadId,
    algos: Vec<Algo>,
) -> Result<Vec<Sum>, String> {
    let m = m.inner().clone();
    blocking(move || {
        let list = m.checksums(id, &algos, None).map_err(err)?;
        Ok(list
            .into_iter()
            .map(|(algo, value)| Sum {
                algo,
                label: algo.label(),
                value,
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn verify_checksum(
    m: State<'_, Mgr>,
    id: DownloadId,
    value: String,
) -> Result<Check, String> {
    let m = m.inner().clone();
    blocking(move || m.verify(id, &value, None).map_err(err)).await
}

#[tauri::command]
pub fn download_history(m: State<'_, Mgr>, id: DownloadId) -> Result<Vec<LogEntry>, String> {
    m.history(id).map_err(err)
}

/// "Birlikte aç": macOS'ta uygulama seçilir, Windows'ta sistemin "Birlikte aç" penceresi açılır.
#[tauri::command]
pub async fn open_with(app: AppHandle, m: State<'_, Mgr>, id: DownloadId) -> Result<bool, String> {
    let path = done_path(&m, id)?;
    open_with_impl(&app, &path)
}

#[cfg(target_os = "macos")]
fn open_with_impl(app: &AppHandle, path: &Path) -> Result<bool, String> {
    let en = lang::is_en(app);
    let Some(choice) = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "Hangi uygulamayla açılsın?",
            "Choose an app to open with",
        ))
        .set_directory("/Applications")
        .add_filter(t(en, "Uygulama", "Application"), &["app"])
        .blocking_pick_file()
    else {
        return Ok(false);
    };
    let app_path = choice.into_path().map_err(err)?;
    std::process::Command::new("open")
        .arg("-a")
        .arg(app_path)
        .arg(path)
        .status()
        .map_err(err)?;
    Ok(true)
}

#[cfg(windows)]
fn open_with_impl(_app: &AppHandle, path: &Path) -> Result<bool, String> {
    std::process::Command::new("rundll32.exe")
        .arg("shell32.dll,OpenAs_RunDLL")
        .arg(path)
        .spawn()
        .map_err(err)?;
    Ok(true)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_with_impl(_app: &AppHandle, path: &Path) -> Result<bool, String> {
    // Masaüstü ortamları ortak bir "Birlikte aç" penceresi sunmuyor: varsayılan uygulama.
    std::process::Command::new("xdg-open")
        .arg(path)
        .spawn()
        .map_err(err)?;
    Ok(true)
}

/// Hızlı bakış: macOS'ta Quick Look; diğerlerinde varsayılan uygulama.
#[tauri::command]
pub async fn quick_look(m: State<'_, Mgr>, id: DownloadId) -> Result<(), String> {
    let path = done_path(&m, id)?;
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("qlmanage")
        .arg("-p")
        .arg(&path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(&path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&path).spawn();
    r.map(|_| ()).map_err(err)
}
