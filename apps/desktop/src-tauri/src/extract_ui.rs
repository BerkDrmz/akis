//! Arşiv ayarları, otomatik çıkarma/test kancası ve komutları (G10).
//!
//! - Ayar `<data_dir>/arsiv.json` (`0600`) içinde saklanır.
//! - İndirme tamamlanınca (`Event::Finished`), kullanıcı ayarı veya Bağlantı Toplayıcı bellek
//!   ipucu (`adding::take_archive_hint`) varsa arka planda güvenli çıkarma / 4 GB testi yapar.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use akis_core::DownloadId;
use akis_core::manager::extract::{
    self, ArchiveSettings, ArchiveTestReport, ExtractOutcome, ZipRepairReport,
};
use tauri::{AppHandle, Emitter as _, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{EVENT, Mgr};

const CONFIG_FILE: &str = "arsiv.json";

#[derive(Clone)]
pub struct ArchiveState(Arc<Mutex<ArchiveSettings>>);

fn config_file() -> Option<PathBuf> {
    let dir = akis_core::default_db_path()?.parent()?.to_path_buf();
    Some(dir.join(CONFIG_FILE))
}

fn load_settings() -> ArchiveSettings {
    config_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<ArchiveSettings>(&b).ok())
        .unwrap_or_default()
}

fn save_settings(cfg: &ArchiveSettings) -> Result<(), String> {
    let Some(f) = config_file() else {
        return Ok(());
    };
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = f.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    write_0600(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

fn write_0600(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn restore(app: &AppHandle) {
    app.manage(ArchiveState(Arc::new(Mutex::new(load_settings()))));
}

/// İndirme bitince otomatik test (≤ 4 GB) ve otomatik çıkarma kancası.
pub fn on_finished(app: &AppHandle, id: DownloadId, path: &std::path::Path) {
    let hint = crate::adding::take_archive_hint(id);
    if extract::detect_kind(path).is_none() {
        return;
    }
    let Some(st) = app.try_state::<ArchiveState>() else {
        return;
    };
    let base_cfg = st.0.lock().unwrap().clone();
    let should_extract = base_cfg.auto_extract || hint.as_ref().is_some_and(|h| h.extract_after);
    let should_test = base_cfg.auto_test;
    if !should_extract && !should_test {
        return;
    }
    // Bölünmüş arşivse tüm kardeş parçalar tamamlanmadan çıkarma başlatma (G10).
    let (_, _, ready) = extract::collect_split_parts(path);
    if !ready {
        return;
    }
    let handle = app.clone();
    let path_buf = path.to_path_buf();
    let state = st.inner().clone();
    std::thread::Builder::new()
        .name(format!("akis-arsiv-{id}"))
        .spawn(move || {
            let mut cfg = base_cfg;
            if let Some(h) = &hint
                && h.trash_archives
            {
                cfg.trash_after_extract = true;
            }
            let extra_pw = hint.as_ref().and_then(|h| h.password.as_deref());
            let en = lang::is_en(&handle);
            let mut promoted = false;
            if should_test {
                match extract::test_archive(&path_buf, &mut cfg, extra_pw) {
                    Ok(rep) if !rep.ok => {
                        let msg = t(
                            en,
                            "Arşiv bütünlük testi başarısız oldu; sağ tık menüsünden onarmayı deneyebilirsiniz.",
                            "Archive integrity test failed; you can try repairing it from the context menu.",
                        );
                        let _ = handle.emit(EVENT, serde_json::json!({ "kind": "notice", "text": msg }));
                        return;
                    }
                    Ok(rep) => {
                        if rep.used_password.is_some() {
                            promoted = true;
                        }
                    }
                    Err(e) => {
                        log::warn!(target: "akis", "arşiv testi başarısız (#{id}): {e}");
                    }
                }
            }
            if should_extract {
                match extract::extract_archive(&path_buf, &mut cfg, extra_pw, None) {
                    Ok(out) => {
                        if out.used_password.is_some() {
                            promoted = true;
                        }
                        log::info!(
                            target: "akis",
                            "arşiv çıkarıldı (#{id}): {} dosya",
                            out.extracted_files
                        );
                    }
                    Err(e) => {
                        log::warn!(target: "akis", "arşiv çıkarma başarısız (#{id}): {e}");
                        let _ = handle.emit(
                            EVENT,
                            serde_json::json!({ "kind": "notice", "text": format!("{}: {e}", t(en, "Arşiv açılamadı", "Could not extract archive")) }),
                        );
                    }
                }
            }
            if promoted {
                let mut g = state.0.lock().unwrap();
                g.passwords = cfg.passwords;
                let _ = save_settings(&g);
            }
        })
        .ok();
}

#[tauri::command]
pub fn archive_settings_get(st: State<'_, ArchiveState>) -> ArchiveSettings {
    st.0.lock().unwrap().clone()
}

#[tauri::command]
pub fn archive_settings_set(
    st: State<'_, ArchiveState>,
    settings: ArchiveSettings,
) -> Result<ArchiveSettings, String> {
    let mut g = st.0.lock().unwrap();
    *g = settings.clone();
    save_settings(&g)?;
    Ok(settings)
}

#[tauri::command(async)]
pub fn archive_detect_7zip(st: State<'_, ArchiveState>) -> Option<String> {
    let custom = st.0.lock().unwrap().seven_zip_path.clone();
    extract::detect_7zip(custom.as_deref()).map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn archive_pick_7zip(app: AppHandle) -> Option<String> {
    let en = lang::is_en(&app);
    app.dialog()
        .file()
        .set_title(t(en, "7-Zip uygulamasını seçin", "Select 7-Zip executable"))
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn archive_extract_download(
    m: State<'_, Mgr>,
    st: State<'_, ArchiveState>,
    id: DownloadId,
    password: Option<String>,
) -> Result<ExtractOutcome, String> {
    let path = crate::files::done_path(&m, id)?;
    let state = st.inner().clone();
    let cfg_copy = state.0.lock().unwrap().clone();
    tokio::task::spawn_blocking(move || {
        let mut cfg = cfg_copy;
        let out = extract::extract_archive(&path, &mut cfg, password.as_deref(), None)?;
        if out.used_password.is_some() {
            let mut g = state.0.lock().unwrap();
            g.passwords = cfg.passwords;
            let _ = save_settings(&g);
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn archive_test_download(
    m: State<'_, Mgr>,
    st: State<'_, ArchiveState>,
    id: DownloadId,
    password: Option<String>,
) -> Result<ArchiveTestReport, String> {
    let path = crate::files::done_path(&m, id)?;
    let state = st.inner().clone();
    let cfg_copy = state.0.lock().unwrap().clone();
    tokio::task::spawn_blocking(move || {
        let mut cfg = cfg_copy;
        let rep = extract::test_archive(&path, &mut cfg, password.as_deref())?;
        if rep.used_password.is_some() {
            let mut g = state.0.lock().unwrap();
            g.passwords = cfg.passwords;
            let _ = save_settings(&g);
        }
        Ok(rep)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn archive_repair_zip(m: State<'_, Mgr>, id: DownloadId) -> Result<ZipRepairReport, String> {
    let rec = m
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("indirme bulunamadı")?;
    let path = crate::files::done_path(&m, id)?;
    m.repair_damaged_zip(&path, &rec.url).await
}
