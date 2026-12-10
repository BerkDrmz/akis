//! Ekleme penceresi köprüsü (A01–A13): bağlantı bilgisi, klasör seçici, son listeler, site
//! girişleri, ayıklama ve şablon, liste içe/dışa aktarma, pano.
//!
//! Pano yalnızca iki durumda okunur: kullanıcı ekleme penceresini açınca (önceden doldurma) ve
//! "panoyu izle" açıkken (A08, varsayılan kapalı) saniyede bir.

use std::path::PathBuf;
use std::time::Duration;

use akis_core::ef2::{ListEntry, MAX_LIST_BYTES};
use akis_core::links::{self, Extracted, Wildcard};
use akis_core::manager::{Login, Recent, TargetCheck};
use akis_core::{
    AddSummary, BulkOptions, DownloadId, DownloadSettings, ImportedList, Inspection, ManagerError,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{EVENT, Mgr, err};

/// Bilgi sorgusu hatası: giriş isteniyorsa arayüz kullanıcı adı/parola alanlarını açar.
#[derive(Debug, Serialize)]
pub struct InspectError {
    message: String,
    login_required: bool,
    user: Option<String>,
}

#[tauri::command]
pub async fn inspect_link(
    m: State<'_, Mgr>,
    url: String,
    name: Option<String>,
    settings: Option<DownloadSettings>,
) -> Result<Inspection, InspectError> {
    m.inspect(
        &url,
        settings.unwrap_or_default(),
        name.filter(|n| !n.trim().is_empty()),
    )
    .await
    .map_err(InspectError::from)
}

impl From<ManagerError> for InspectError {
    fn from(e: ManagerError) -> Self {
        InspectError {
            message: e.to_string(),
            login_required: matches!(e, ManagerError::LoginRequired(_)),
            user: match e {
                ManagerError::LoginRequired(u) => u,
                _ => None,
            },
        }
    }
}

#[tauri::command]
pub fn check_target(
    m: State<'_, Mgr>,
    dir: PathBuf,
    name: String,
    size: Option<u64>,
) -> TargetCheck {
    m.check_target(&dir, &name, size)
}

#[tauri::command]
pub fn recent_items(m: State<'_, Mgr>) -> Recent {
    m.recent()
}

#[tauri::command]
pub fn remember_recent(
    m: State<'_, Mgr>,
    url: Option<String>,
    dir: Option<PathBuf>,
) -> Result<Recent, String> {
    m.remember_recent(url.as_deref(), dir.as_deref())
        .map_err(err)
}

#[tauri::command]
pub fn clear_recent(m: State<'_, Mgr>) -> Result<(), String> {
    m.clear_recent().map_err(err)
}

#[tauri::command]
pub fn list_logins(m: State<'_, Mgr>) -> Vec<Login> {
    m.logins()
}

#[tauri::command]
pub fn save_login(
    m: State<'_, Mgr>,
    url: String,
    user: String,
    password: String,
) -> Result<Login, String> {
    m.save_login(&url, &user, &password).map_err(err)
}

#[tauri::command]
pub fn forget_login(m: State<'_, Mgr>, origin: String) -> Result<(), String> {
    m.forget_login(&origin).map_err(err)
}

#[tauri::command]
pub fn extract_links(text: String) -> Extracted {
    links::extract(&text)
}

#[tauri::command]
pub fn expand_template(
    template: String,
    wildcard: Option<Wildcard>,
) -> Result<Vec<String>, String> {
    links::expand_template(&template, wildcard.as_ref()).map_err(err)
}

#[tauri::command]
pub async fn add_many(
    m: State<'_, Mgr>,
    entries: Vec<ListEntry>,
    options: BulkOptions,
) -> Result<AddSummary, String> {
    let dir = options.dir.clone();
    let sum = m.add_many(entries, options);
    if !sum.added.is_empty() && dir.is_some() {
        let _ = m.remember_recent(None, dir.as_deref());
    }
    Ok(sum)
}

#[tauri::command]
pub fn browser_user_agent() -> String {
    akis_core::browser::default_user_agent()
}

/// Klasör seçici; seçilmezse `None`.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, start: Option<PathBuf>) -> Option<PathBuf> {
    let en = lang::is_en(&app);
    let mut d = app
        .dialog()
        .file()
        .set_title(t(en, "Kaydetme klasörü", "Save folder"));
    if let Some(s) = start.filter(|s| s.is_dir()) {
        d = d.set_directory(s);
    }
    d.blocking_pick_folder().and_then(|p| p.into_path().ok())
}

fn read_list_path(path: &std::path::Path, en: bool) -> Result<ImportedList, String> {
    let meta = std::fs::metadata(path).map_err(err)?;
    if meta.len() > MAX_LIST_BYTES {
        return Err(t(
            en,
            "Dosya çok büyük (en fazla 64 MB).",
            "File is too large (maximum 64 MB).",
        )
        .into());
    }
    Ok(akis_core::read_list(&std::fs::read(path).map_err(err)?))
}

/// `.ef2` / metin listesi seçtirip okur.
#[tauri::command]
pub async fn import_list(app: AppHandle) -> Result<Option<ImportedList>, String> {
    let en = lang::is_en(&app);
    let picked = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "İndirme listesini içe aktar",
            "Import download list",
        ))
        .add_filter(
            t(en, "İndirme listesi", "Download list"),
            &["ef2", "txt", "lst", "csv"],
        )
        .blocking_pick_file();
    match picked.and_then(|p| p.into_path().ok()) {
        Some(p) => read_list_path(&p, en).map(Some),
        None => Ok(None),
    }
}

/// Pencereye bırakılan dosyayı okur.
#[tauri::command]
pub fn read_list_file(app: AppHandle, path: PathBuf) -> Result<ImportedList, String> {
    read_list_path(&path, lang::is_en(&app))
}

/// Seçili indirmeleri kaydettirir; yazılan yol döner.
#[tauri::command]
pub async fn export_list(
    app: AppHandle,
    m: State<'_, Mgr>,
    ids: Vec<DownloadId>,
    ef2: bool,
    cookies: bool,
) -> Result<Option<PathBuf>, String> {
    let en = lang::is_en(&app);
    let text = m.export_list(&ids, ef2, cookies).map_err(err)?;
    let (name, ext) = if ef2 {
        (t(en, "Akış listesi.ef2", "Akış list.ef2"), "ef2")
    } else {
        (t(en, "Akış listesi.txt", "Akış list.txt"), "txt")
    };
    let picked = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "İndirme listesini dışa aktar",
            "Export download list",
        ))
        .set_file_name(name)
        .add_filter(t(en, "İndirme listesi", "Download list"), &[ext])
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    std::fs::write(&path, text).map_err(err)?;
    Ok(Some(path))
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Ekleme penceresi açılınca: panodaki bağlantılar (kullanıcı eylemiyle okunur).
#[tauri::command]
pub fn clipboard_links() -> Extracted {
    clipboard_text()
        .map(|t| links::extract(&t))
        .unwrap_or_default()
}

/// Metin kutusu bağlam menüsü (O03): yalnızca kullanıcının Yapıştır tıklamasıyla okunur.
#[tauri::command]
pub fn clipboard_read() -> Option<String> {
    clipboard_text()
}

/// Metin kutusu bağlam menüsü (O03): Kes / Kopyala ile panoya yazar.
#[tauri::command]
pub fn clipboard_write(text: String) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(err)
}

/// "Panoyu izle" açıkken panoya yeni kopyalanan dosya bağlantılarını arayüze bildirir.
pub fn watch_clipboard(app: AppHandle) {
    std::thread::Builder::new()
        .name("akis-pano".into())
        .spawn(move || {
            let mut last: Option<String> = None;
            let mut board: Option<arboard::Clipboard> = None;
            loop {
                std::thread::sleep(Duration::from_millis(1200));
                let Some(m) = app.try_state::<Mgr>() else {
                    continue;
                };
                if !m.preferences().watch_clipboard {
                    // Kapalıyken pano hiç okunmaz; açılınca o anki içerik yeni sayılmaz.
                    last = None;
                    board = None;
                    continue;
                }
                if board.is_none() {
                    board = arboard::Clipboard::new().ok();
                }
                let Some(text) = board.as_mut().and_then(|b| b.get_text().ok()) else {
                    continue;
                };
                let first = last.is_none();
                if last.as_deref() == Some(text.as_str()) {
                    continue;
                }
                last = Some(text.clone());
                if first {
                    continue;
                }
                let found = m.clipboard_links(&text);
                if !found.is_empty() {
                    let _ = app.emit(
                        EVENT,
                        serde_json::json!({ "kind": "clipboard", "links": found }),
                    );
                }
            }
        })
        .expect("pano iş parçacığı");
}
