//! Ayarları dışa / içe aktarma (P03): dosyaya ya da panoya. Biçim ve sırların dışarıda kalması
//! çekirdekte (`akis_core::manager::transfer`). İçe aktarma iki adımlıdır: önce özet gösterilir,
//! kullanıcı onaylarsa uygulanır.

use std::path::PathBuf;

use akis_core::{SettingsSummary, manager::MAX_SETTINGS_BYTES};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::{Mgr, err};

/// İçe aktarılmayı bekleyen metin ve özeti.
#[derive(Serialize)]
pub struct Incoming {
    text: String,
    summary: SettingsSummary,
}

/// Ayarları seçilen dosyaya yazar; yazılan yol ve özet döner.
#[tauri::command]
pub async fn export_settings_file(
    app: AppHandle,
    m: State<'_, Mgr>,
) -> Result<Option<(PathBuf, SettingsSummary)>, String> {
    let (text, summary) = m.export_settings();
    let picked = app
        .dialog()
        .file()
        .set_title("Ayarları dışa aktar")
        .set_file_name("Akış ayarları.json")
        .add_filter("Akış ayarları", &["json"])
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    std::fs::write(&path, text).map_err(err)?;
    Ok(Some((path, summary)))
}

/// Ayarları panoya metin olarak kopyalar.
#[tauri::command]
pub fn copy_settings(m: State<'_, Mgr>) -> Result<SettingsSummary, String> {
    let (text, summary) = m.export_settings();
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|e| format!("Panoya yazılamadı: {e}"))?;
    Ok(summary)
}

/// Dosya seçtirir, okur ve denetler (henüz uygulamaz).
#[tauri::command]
pub async fn pick_settings_file(
    app: AppHandle,
    m: State<'_, Mgr>,
) -> Result<Option<Incoming>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title("Ayarları içe aktar")
        .add_filter("Akış ayarları", &["json"])
        .blocking_pick_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let len = std::fs::metadata(&path).map_err(err)?.len();
    if len > MAX_SETTINGS_BYTES as u64 {
        return Err("Akış ayar dosyası okunamadı: 1 MB'tan büyük".into());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|_| "Akış ayar dosyası okunamadı: metin değil".to_string())?;
    let summary = m.inspect_settings(&text).map_err(err)?;
    Ok(Some(Incoming { text, summary }))
}

/// Panodaki metni okur ve denetler (henüz uygulamaz). Kullanıcı eylemiyle çağrılır.
#[tauri::command]
pub fn paste_settings(m: State<'_, Mgr>) -> Result<Incoming, String> {
    let text = arboard::Clipboard::new()
        .and_then(|mut c| c.get_text())
        .map_err(|_| "Panoda metin yok".to_string())?;
    let summary = m.inspect_settings(&text).map_err(err)?;
    Ok(Incoming { text, summary })
}

/// Onaylanan ayarları uygular.
#[tauri::command]
pub fn import_settings(m: State<'_, Mgr>, text: String) -> Result<SettingsSummary, String> {
    m.import_settings(&text).map_err(err)
}
