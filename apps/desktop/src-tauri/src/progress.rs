//! İlerleme penceresi (C01): indirme başına isteğe bağlı ayrı pencere.
//!
//! - Durum, devam edilebilirlik, sunucu konumu (C03), canlı bağlantı haritası çubuğu ve bağlantı
//!   tablosu, Duraklat / Sürdür, İptal, simge durumunda başlatma ve tepsiye gizleme.
//! - Ayar veri klasöründe `ilerleme.json` (`0600`): `show_on_start` (varsayılan açık),
//!   `start_minimized` (varsayılan kapalı).
//! - Kapatılınca pencere yok edilir (WebView belleği geri verilir); indirme arka planda sürer.
//! - Her ilerleme penceresi kendi görev çubuğu ilerlemesini de günceller (B15).
//! - Başka bir uygulama tam ekrandayken kendiliğinden açılmaz (O08).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use akis_core::download::LiveDetail;
use akis_core::{DownloadId, Manager, Record, Status};
use serde::{Deserialize, Serialize};
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Manager as _, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::lang::{self, t};
use crate::{Mgr, err};

const FILE: &str = "ilerleme.json";
const PREFIX: &str = "progress-";
const WIDTH: f64 = 560.0;
const HEIGHT: f64 = 430.0;
const MIN_WIDTH: f64 = 460.0;
const MIN_HEIGHT: f64 = 320.0;
/// Kendiliğinden aynı anda en çok bu kadar ilerleme penceresi açılır (toplu eklemede boğmasın).
const MAX_AUTO: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgressSettings {
    /// İndirme başlayınca ilerleme penceresini kendiliğinden aç.
    pub show_on_start: bool,
    /// Kendiliğinden açılan ilerleme penceresi simge durumunda başlasın.
    pub start_minimized: bool,
}

impl Default for ProgressSettings {
    fn default() -> Self {
        Self {
            show_on_start: true,
            start_minimized: false,
        }
    }
}

#[derive(Default)]
pub struct ProgressState {
    saved: Mutex<ProgressSettings>,
    /// Son pencere başlığı / ilerleme yüzdesi (gereksiz OS çağrısını önler).
    last_bar: Mutex<HashMap<DownloadId, Option<u64>>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressSnapshot {
    pub record: Record,
    pub detail: Option<LiveDetail>,
    pub bps: f64,
    pub connections: usize,
    pub settings: ProgressSettings,
}

pub fn label(id: DownloadId) -> String {
    format!("{PREFIX}{id}")
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

pub fn restore(app: &AppHandle) {
    let saved = file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<ProgressSettings>(&b).ok())
        .unwrap_or_default();
    app.manage(ProgressState {
        saved: Mutex::new(saved),
        ..Default::default()
    });
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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

fn save(st: &ProgressState, next: ProgressSettings) -> Result<(), String> {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(err)?;
        }
        let tmp = f.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&next).map_err(err)?;
        write_private(&tmp, &bytes).map_err(err)?;
        std::fs::rename(&tmp, &f).map_err(err)?;
    }
    *st.saved.lock().unwrap() = next;
    Ok(())
}

fn open_count(app: &AppHandle) -> usize {
    app.webview_windows()
        .keys()
        .filter(|k| k.starts_with(PREFIX))
        .count()
}

fn title_for(name: &str, pct: Option<u64>, en: bool) -> String {
    match pct {
        Some(p) if p <= 100 => {
            if en {
                format!("{p}% — {name}")
            } else {
                format!("%{p} — {name}")
            }
        }
        _ => format!("{name} — Akış"),
    }
}

fn record_name(r: &Record) -> String {
    r.name.clone().unwrap_or_else(|| {
        let path = r.url.split(['?', '#']).next().unwrap_or(&r.url);
        match path.rsplit('/').next() {
            Some(last) if !last.is_empty() => last.to_string(),
            _ => r.url.clone(),
        }
    })
}

fn build_window(
    app: &AppHandle,
    id: DownloadId,
    title: &str,
    minimized: bool,
) -> tauri::Result<WebviewWindow> {
    let lbl = label(id);
    let url = format!("progress.html?id={id}");
    let mut b = WebviewWindowBuilder::new(app, &lbl, WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .resizable(true)
        .focused(!minimized)
        .visible(false);
    if let Some(a) = crate::render::browser_args() {
        b = b.additional_browser_args(a);
    }
    let w = b.build()?;
    crate::appearance::apply_saved(&w);
    // Aynı anda birden çok pencere açıldığında hafif basamaklı yerleşim.
    if let Some(m) = w
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
    {
        let scale = m.scale_factor();
        let area = m.work_area();
        let ox = f64::from(area.position.x) / scale;
        let oy = f64::from(area.position.y) / scale;
        let aw = f64::from(area.size.width) / scale;
        let ah = f64::from(area.size.height) / scale;
        let step = (open_count(app).saturating_sub(1) % 6) as f64 * 28.0;
        let x = ox + ((aw - WIDTH) / 2.0 + step).max(16.0).min((aw - WIDTH - 16.0).max(16.0));
        let y = oy + ((ah - HEIGHT) / 2.0 + step).max(16.0).min((ah - HEIGHT - 16.0).max(16.0));
        let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    }
    if minimized {
        let _ = w.show();
        let _ = w.minimize();
    } else {
        let _ = w.show();
        let _ = w.set_focus();
    }
    Ok(w)
}

fn open_or_focus(app: &AppHandle, id: DownloadId, title: String, minimized: bool) {
    let lbl = label(id);
    if let Some(w) = app.get_webview_window(&lbl) {
        if !minimized {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
        return;
    }
    let app2 = app.clone();
    // Pencereyi olay döngüsünden ve eşzamansız yürütücüden ayrı bir iş parçacığında kur
    // (macOS'ta eşzamansız görev içinden kurulan pencereler görünmeyebiliyor, bkz. done.rs).
    let _ = std::thread::Builder::new()
        .name("akis-ilerleme".into())
        .spawn(move || {
            if let Some(w) = app2.get_webview_window(&lbl) {
                if !minimized {
                    let _ = w.unminimize();
                    let _ = w.show();
                    let _ = w.set_focus();
                }
                return;
            }
            if let Err(e) = build_window(&app2, id, &title, minimized) {
                log::warn!(target: "akis", "ilerleme penceresi açılamadı: {e}");
            }
        });
}

/// İndirme çalışmaya başladı: ayar açıksa (ve tam ekran değilse) ilerleme penceresini aç.
pub fn on_started(app: &AppHandle, r: &Record) {
    if std::env::var_os("AKIS_PERF").is_some() {
        return;
    }
    let Some(st) = app.try_state::<ProgressState>() else {
        return;
    };
    let cfg = *st.saved.lock().unwrap();
    if !cfg.show_on_start {
        return;
    }
    // Zaten açıksa ya da çok pencere biriktiyse yenisini açma.
    if app.get_webview_window(&label(r.id)).is_some() || open_count(app) >= MAX_AUTO {
        return;
    }
    let en = lang::is_en(app);
    let title = title_for(&record_name(r), None, en);
    let id = r.id;
    let app2 = app.clone();
    let _ = std::thread::Builder::new()
        .name("akis-ilerleme".into())
        .spawn(move || {
            // Başka uygulama tam ekrandayken kullanıcıyı bölme (O08).
            if tauri::async_runtime::block_on(crate::fullscreen::busy(&app2)) {
                return;
            }
            // Kontrolden sonra indirme bitmiş ya da durdurulmuş olabilir.
            let still_running = app2
                .try_state::<Mgr>()
                .and_then(|m| m.store().get(id).ok())
                .is_some_and(|rec| rec.status == Status::Running);
            if !still_running || open_count(&app2) >= MAX_AUTO {
                return;
            }
            if app2.get_webview_window(&label(id)).is_some() {
                return;
            }
            if let Err(e) = build_window(&app2, id, &title, cfg.start_minimized) {
                log::warn!(target: "akis", "ilerleme penceresi açılamadı: {e}");
            }
        });
}

/// İndirme ilerlerken açık ilerleme penceresinin başlığını ve görev çubuğu çubuğunu günceller (B15).
pub fn on_progress(app: &AppHandle, id: DownloadId, downloaded: u64, total: Option<u64>, name: Option<&str>) {
    let lbl = label(id);
    let Some(w) = app.get_webview_window(&lbl) else {
        return;
    };
    let bar = match total.filter(|&t| t > 0) {
        Some(t) => Some((downloaded.saturating_mul(100) / t).min(100)),
        None => Some(u64::MAX),
    };
    let changed = app.try_state::<ProgressState>().is_none_or(|st| {
        let mut map = st.last_bar.lock().unwrap();
        if map.get(&id).copied() == Some(bar) {
            false
        } else {
            map.insert(id, bar);
            true
        }
    });
    if !changed {
        return;
    }
    let state = match bar {
        None => ProgressBarState {
            status: Some(ProgressBarStatus::None),
            progress: None,
        },
        Some(u64::MAX) => ProgressBarState {
            status: Some(ProgressBarStatus::Indeterminate),
            progress: None,
        },
        Some(p) => ProgressBarState {
            status: Some(ProgressBarStatus::Normal),
            progress: Some(p),
        },
    };
    let _ = w.set_progress_bar(state);
    let en = lang::is_en(app);
    let pct = bar.filter(|&p| p <= 100);
    let display = name
        .map(str::to_string)
        .or_else(|| {
            app.try_state::<Mgr>()
                .and_then(|m| m.store().get(id).ok())
                .map(|r| record_name(&r))
        })
        .unwrap_or_else(|| "Akış".into());
    let _ = w.set_title(&title_for(&display, pct, en));
}

/// İndirme bitti / duraklatıldı / başarısız oldu: bittiyse pencereyi kapat (C05 devralır);
/// duraklatıldıysa görev çubuğu ilerlemesini duraklatılmış göster.
pub fn on_status(app: &AppHandle, r: &Record) {
    let lbl = label(r.id);
    let Some(w) = app.get_webview_window(&lbl) else {
        return;
    };
    if let Some(st) = app.try_state::<ProgressState>() {
        st.last_bar.lock().unwrap().remove(&r.id);
    }
    match r.status {
        Status::Done => {
            let _ = w.destroy();
        }
        Status::Paused | Status::Queued => {
            let _ = w.set_progress_bar(ProgressBarState {
                status: Some(ProgressBarStatus::Paused),
                progress: r
                    .size
                    .filter(|&s| s > 0)
                    .map(|s| (r.downloaded.saturating_mul(100) / s).min(100)),
            });
        }
        Status::Failed => {
            let _ = w.set_progress_bar(ProgressBarState {
                status: Some(ProgressBarStatus::Error),
                progress: r
                    .size
                    .filter(|&s| s > 0)
                    .map(|s| (r.downloaded.saturating_mul(100) / s).min(100)),
            });
        }
        Status::Running => {}
    }
}

pub fn on_removed(app: &AppHandle, id: DownloadId) {
    if let Some(st) = app.try_state::<ProgressState>() {
        st.last_bar.lock().unwrap().remove(&id);
    }
    if let Some(w) = app.get_webview_window(&label(id)) {
        let _ = w.destroy();
    }
}

/// Dil değişince açık ilerleme pencerelerinin başlığını yeniler.
pub fn refresh_language(app: &AppHandle, m: &Manager, en: bool) {
    for (lbl, w) in app.webview_windows() {
        if let Some(id) = lbl.strip_prefix(PREFIX).and_then(|s| s.parse().ok())
            && let Ok(r) = m.store().get(id)
        {
            let pct = r
                .size
                .filter(|&s| s > 0)
                .map(|s| (r.downloaded.saturating_mul(100) / s).min(100));
            let _ = w.set_title(&title_for(&record_name(&r), pct, en));
        }
    }
}

#[tauri::command]
pub fn progress_open(app: AppHandle, m: State<'_, Mgr>, id: DownloadId) -> Result<(), String> {
    let en = lang::is_en(&app);
    let rec = m.store().get(id).map_err(|_| {
        t(en, "İndirme bulunamadı.", "Download not found.").to_string()
    })?;
    let pct = rec
        .size
        .filter(|&s| s > 0)
        .map(|s| (rec.downloaded.saturating_mul(100) / s).min(100));
    open_or_focus(&app, id, title_for(&record_name(&rec), pct, en), false);
    Ok(())
}

#[tauri::command]
pub fn progress_close(app: AppHandle, id: DownloadId) {
    if let Some(st) = app.try_state::<ProgressState>() {
        st.last_bar.lock().unwrap().remove(&id);
    }
    if let Some(w) = app.get_webview_window(&label(id)) {
        let _ = w.destroy();
    }
}

#[tauri::command]
pub fn progress_snapshot(
    app: AppHandle,
    m: State<'_, Mgr>,
    st: State<'_, ProgressState>,
    id: DownloadId,
) -> Result<ProgressSnapshot, String> {
    let en = lang::is_en(&app);
    let record = m.store().get(id).map_err(|_| {
        t(en, "İndirme bulunamadı.", "Download not found.").to_string()
    })?;
    let detail = m.live_detail(id);
    let (bps, connections) = match &detail {
        Some(d) if record.status == Status::Running => (
            d.conns.iter().map(|c| c.bps).sum(),
            d.conns.len(),
        ),
        _ => (0.0, 0),
    };
    Ok(ProgressSnapshot {
        record,
        detail,
        bps,
        connections,
        settings: *st.saved.lock().unwrap(),
    })
}

#[tauri::command]
pub fn progress_settings_get(st: State<'_, ProgressState>) -> ProgressSettings {
    *st.saved.lock().unwrap()
}

#[tauri::command]
pub fn progress_settings_set(
    st: State<'_, ProgressState>,
    settings: ProgressSettings,
) -> Result<ProgressSettings, String> {
    save(&st, settings)?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_and_partial_json_load() {
        let d = ProgressSettings::default();
        assert!(d.show_on_start);
        assert!(!d.start_minimized);
        let parsed: ProgressSettings =
            serde_json::from_str(r#"{"start_minimized":true}"#).unwrap();
        assert!(parsed.show_on_start);
        assert!(parsed.start_minimized);
    }

    #[test]
    fn title_formats_percentage_by_language() {
        assert_eq!(title_for("arsiv.zip", Some(42), false), "%42 — arsiv.zip");
        assert_eq!(title_for("arsiv.zip", Some(42), true), "42% — arsiv.zip");
        assert_eq!(title_for("arsiv.zip", None, false), "arsiv.zip — Akış");
    }

    #[test]
    fn label_uses_download_id() {
        assert_eq!(label(17), "progress-17");
    }
}
