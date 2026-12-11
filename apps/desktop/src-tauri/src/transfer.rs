//! Ayarları dışa / içe aktarma (P03): dosyaya ya da panoya. Biçim ve sırların dışarıda kalması
//! çekirdekte (`akis_core::manager::transfer`). İçe aktarma iki adımlıdır: önce özet gösterilir,
//! kullanıcı onaylarsa uygulanır.

use std::path::PathBuf;

use akis_core::{SettingsSummary, manager::MAX_SETTINGS_BYTES};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::appearance::{self, Appearance, AppearanceState};
use crate::lang::{self, t};
use crate::{Mgr, err};

fn sync_appearance_to_core(app: &AppHandle, m: &Mgr) {
    use tauri::Manager as _;
    if let Some(st) = app.try_state::<AppearanceState>() {
        let cur = st.current();
        if let Ok(val) = serde_json::to_value(&cur) {
            let _ = m.set_appearance_snapshot(val);
        }
    }
}

fn apply_imported_appearance(app: &AppHandle, m: &Mgr) {
    use tauri::Manager as _;
    if let Some(val) = m.appearance_snapshot()
        && let Ok(parsed) = serde_json::from_value::<Appearance>(val)
        && let Some(st) = app.try_state::<AppearanceState>()
    {
        let _ = appearance::set(app, &st, parsed);
    }
}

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
    let en = lang::is_en(&app);
    sync_appearance_to_core(&app, &m);
    let (text, summary) = m.export_settings();
    let picked = app
        .dialog()
        .file()
        .set_title(t(en, "Ayarları dışa aktar", "Export settings"))
        .set_file_name(t(en, "Akış ayarları.json", "Akış settings.json"))
        .add_filter(t(en, "Akış ayarları", "Akış settings"), &["json"])
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    std::fs::write(&path, text).map_err(err)?;
    Ok(Some((path, summary)))
}

/// Ayarları panoya metin olarak kopyalar.
#[tauri::command]
pub fn copy_settings(app: AppHandle, m: State<'_, Mgr>) -> Result<SettingsSummary, String> {
    let en = lang::is_en(&app);
    sync_appearance_to_core(&app, &m);
    let (text, summary) = m.export_settings();
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|e| {
            if en {
                format!("Could not copy to clipboard: {e}")
            } else {
                format!("Panoya yazılamadı: {e}")
            }
        })?;
    Ok(summary)
}

/// Dosya seçtirir, okur ve denetler (henüz uygulamaz).
#[tauri::command]
pub async fn pick_settings_file(
    app: AppHandle,
    m: State<'_, Mgr>,
) -> Result<Option<Incoming>, String> {
    let en = lang::is_en(&app);
    let picked = app
        .dialog()
        .file()
        .set_title(t(en, "Ayarları içe aktar", "Import settings"))
        .add_filter(t(en, "Akış ayarları", "Akış settings"), &["json"])
        .blocking_pick_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let len = std::fs::metadata(&path).map_err(err)?.len();
    if len > MAX_SETTINGS_BYTES as u64 {
        return Err(t(
            en,
            "Akış ayar dosyası okunamadı: 1 MB'tan büyük",
            "Could not read Akış settings file: larger than 1 MB",
        )
        .into());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| {
        t(
            en,
            "Akış ayar dosyası okunamadı: metin değil",
            "Could not read Akış settings file: not plain text",
        )
        .to_string()
    })?;
    let summary = m.inspect_settings(&text).map_err(err)?;
    Ok(Some(Incoming { text, summary }))
}

/// Panodaki metni okur ve denetler (henüz uygulamaz). Kullanıcı eylemiyle çağrılır.
#[tauri::command]
pub fn paste_settings(app: AppHandle, m: State<'_, Mgr>) -> Result<Incoming, String> {
    let en = lang::is_en(&app);
    let text = arboard::Clipboard::new()
        .and_then(|mut c| c.get_text())
        .map_err(|_| t(en, "Panoda metin yok", "No text on the clipboard").to_string())?;
    let summary = m.inspect_settings(&text).map_err(err)?;
    Ok(Incoming { text, summary })
}

/// Onaylanan ayarları uygular.
#[tauri::command]
pub fn import_settings(
    app: AppHandle,
    m: State<'_, Mgr>,
    text: String,
) -> Result<SettingsSummary, String> {
    let prev = m.preferences().language;
    let summary = m.import_settings(&text).map_err(err)?;
    apply_imported_appearance(&app, &m);
    if m.preferences().language != prev {
        lang::apply(&app, m.inner());
    }
    Ok(summary)
}
