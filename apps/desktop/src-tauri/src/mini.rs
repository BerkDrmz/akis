//! Mini pencere (P01): süren indirmeleri gösteren, her zaman üstte duran küçük pencere.
//!
//! - Menü çubuğu paneli odağı kaybedince gizlenir; bu, kullanıcı kapatana dek ekranda kalır.
//! - Yüksekliği satır sayısına uyar (`mini_fit`): ekranın alt yarısındaysa yukarı, üst
//!   yarısındaysa aşağı büyür; iş alanının dışına taşmaz.
//! - Açık/kapalı durumu, yeri ve yüksekliği veri klasöründe `mini.json` (`0600`) olarak saklanır.

use std::path::PathBuf;
use std::sync::Mutex;

use akis_core::manager::torrent::{TorrentBrief, TorrentState};
use akis_core::{Record, Status};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter as _, LogicalPosition, LogicalSize, Manager as _, RunEvent, State,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

use crate::drop_target::{Area, area_of, work_areas, write_private};
use crate::{Mgr, err};

pub const LABEL: &str = "mini";
const FILE: &str = "mini.json";
const STATE_EVENT: &str = "akis://mini-state";
const WIDTH: f64 = 300.0;
const MIN_HEIGHT: f64 = 64.0;
const MAX_HEIGHT: f64 = 360.0;
const MARGIN: f64 = 20.0;
/// Listede en çok bu kadar süren / sıradaki indirme; kalanı sayı olarak yazılır.
const ACTIVE_ROWS: usize = 8;
/// Duraklatılanlardan en yenileri: pencereden durdurulan satır kaybolmaz, buradan sürdürülür.
const PAUSED_ROWS: usize = 2;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    open: bool,
    x: Option<f64>,
    y: Option<f64>,
    height: Option<f64>,
}

#[derive(Default)]
pub struct MiniState {
    saved: Mutex<Saved>,
}

#[derive(Serialize)]
pub struct MiniSnapshot {
    active: Vec<Record>,
    active_total: usize,
    paused: Vec<Record>,
    torrents: Vec<TorrentBrief>,
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

fn store(s: &Saved) {
    let Some(f) = file() else { return };
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension("json.tmp");
    if let Ok(bytes) = serde_json::to_vec_pretty(s)
        && write_private(&tmp, &bytes).is_ok()
    {
        let _ = std::fs::rename(&tmp, &f);
    }
}

pub fn restore(app: &AppHandle) {
    let saved = file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
        .unwrap_or_default();
    app.manage(MiniState {
        saved: Mutex::new(saved),
    });
}

/// Önceki oturumda açık bırakıldıysa başlangıçta geri açar.
pub fn maybe_reopen(app: &AppHandle) {
    if app.state::<MiniState>().saved.lock().unwrap().open {
        open(app);
    }
}

fn set_open(app: &AppHandle, open: bool) {
    let st = app.state::<MiniState>();
    let mut s = st.saved.lock().unwrap();
    if s.open != open {
        s.open = open;
        store(&s);
    }
}

pub fn open(app: &AppHandle) {
    set_open(app, true);
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.show();
        let _ = app.emit(STATE_EVENT, true);
        return;
    }
    let handle = app.clone();
    let _ = std::thread::Builder::new()
        .name("akis-mini".into())
        .spawn(move || match build(&handle) {
            Ok(w) => {
                let _ = w.show();
                let _ = handle.emit(STATE_EVENT, true);
            }
            Err(e) => log::warn!(target: "akis", "mini pencere açılamadı: {e}"),
        });
}

pub fn close(app: &AppHandle) {
    set_open(app, false);
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.destroy();
    }
    let _ = app.emit(STATE_EVENT, false);
}

pub fn toggle(app: &AppHandle) -> bool {
    let open_now = app.get_webview_window(LABEL).is_some();
    if open_now {
        close(app)
    } else {
        open(app)
    }
    !open_now
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let en = crate::lang::is_en(app);
    let saved = app.state::<MiniState>().saved.lock().unwrap().clone();
    let height = saved.height.unwrap_or(MIN_HEIGHT);
    let (x, y) = start_pos(saved.x.zip(saved.y), height, &work_areas(app));
    let b = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("mini.html".into()))
        .title(crate::lang::t(
            en,
            "Akış — Mini pencere",
            "Akış — Mini window",
        ))
        .inner_size(WIDTH, height.clamp(MIN_HEIGHT, MAX_HEIGHT))
        .position(x, y)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false);
    let b = match crate::render::browser_args() {
        Some(a) => b.additional_browser_args(a),
        None => b,
    };
    #[cfg(target_os = "macos")]
    let b = b
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    #[cfg(not(target_os = "macos"))]
    let b = b.decorations(false);
    let w = b.build()?;
    crate::appearance::apply_saved(&w);
    #[cfg(target_os = "macos")]
    crate::drop_target::hide_buttons(&w);
    Ok(w)
}

/// Kayıtlı yer bir ekranda görünüyorsa orası; değilse sol alt köşe (sağ üst bırakma hedefinin,
/// sağ alt "İndirme tamamlandı" penceresinin).
fn start_pos(saved: Option<(f64, f64)>, height: f64, areas: &[Area]) -> (f64, f64) {
    if let Some(p) = saved
        && area_of(p, (WIDTH, height), areas).is_some()
    {
        return p;
    }
    match areas.first() {
        Some(&(ax, ay, _, ah)) => (ax + MARGIN, (ay + ah - height - MARGIN).max(ay)),
        None => (MARGIN, MARGIN),
    }
}

/// Yükseklik değişince üst kenarın yeni yeri: alt yarıdaki pencerenin alt kenarı sabit kalır.
fn fit_y(y: f64, old: f64, new: f64, area: Option<Area>) -> f64 {
    let Some((_, ay, _, ah)) = area else { return y };
    let up = y + old * 0.5 > ay + ah * 0.5;
    let top = if up { y + old - new } else { y };
    top.min(ay + ah - new).max(ay)
}

pub fn on_event(app: &AppHandle, event: &RunEvent) {
    let RunEvent::WindowEvent { label, event, .. } = event else {
        return;
    };
    if label != LABEL {
        return;
    }
    match event {
        WindowEvent::Moved(pos) => {
            if let Some(w) = app.get_webview_window(LABEL)
                && let Ok(scale) = w.scale_factor()
            {
                let st = app.state::<MiniState>();
                let mut s = st.saved.lock().unwrap();
                s.x = Some(f64::from(pos.x) / scale);
                s.y = Some(f64::from(pos.y) / scale);
                store(&s);
            }
        }
        // ⌘W ya da sistemin kapatması: yeniden açılışta geri gelmesin.
        WindowEvent::CloseRequested { .. } => set_open(app, false),
        WindowEvent::Destroyed => {
            let _ = app.emit(STATE_EVENT, false);
        }
        _ => {}
    }
}

#[tauri::command]
pub fn mini_toggle(app: AppHandle) -> bool {
    toggle(&app)
}

#[tauri::command]
pub fn mini_close(app: AppHandle) {
    close(&app);
}

#[tauri::command]
pub fn mini_is_open(app: AppHandle) -> bool {
    app.get_webview_window(LABEL).is_some()
}

#[tauri::command]
pub fn mini_snapshot(m: State<'_, Mgr>) -> Result<MiniSnapshot, String> {
    let p = m.panel(ACTIVE_ROWS, PAUSED_ROWS * 2).map_err(err)?;
    let mut torrents = m.unfinished_torrents();
    torrents.sort_by_key(|t| (t.state != TorrentState::Downloading, t.id));
    let live = torrents
        .iter()
        .filter(|t| t.state == TorrentState::Downloading)
        .count();
    torrents.truncate(live.min(ACTIVE_ROWS) + PAUSED_ROWS);
    Ok(MiniSnapshot {
        active: p.active,
        active_total: p.active_total,
        paused: p
            .recent
            .into_iter()
            .filter(|r| r.status == Status::Paused)
            .take(PAUSED_ROWS)
            .collect(),
        torrents,
    })
}

/// Arayüz içeriğinin yüksekliğini bildirir; pencere ona uyar.
#[tauri::command]
pub fn mini_fit(app: AppHandle, height: f64) -> Result<(), String> {
    let Some(w) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    if !height.is_finite() {
        return Ok(());
    }
    // Ölçü mantıksal noktadadır.
    let new = height.ceil().clamp(MIN_HEIGHT, MAX_HEIGHT);
    let scale = w.scale_factor().map_err(err)?;
    let size = w.inner_size().map_err(err)?.to_logical::<f64>(scale);
    if (size.height - new).abs() < 1.0 {
        return Ok(());
    }
    let pos = w.outer_position().map_err(err)?.to_logical::<f64>(scale);
    let area = area_of((pos.x, pos.y), (size.width, size.height), &work_areas(&app));
    let y = fit_y(pos.y, size.height, new, area);
    app.state::<MiniState>().saved.lock().unwrap().height = Some(new);
    w.set_size(LogicalSize::new(WIDTH, new)).map_err(err)?;
    w.set_position(LogicalPosition::new(pos.x, y)).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Area = (0.0, 24.0, 1440.0, 876.0);

    #[test]
    fn starts_bottom_left_and_keeps_visible_place() {
        let corner = (MARGIN, 900.0 - 120.0 - MARGIN);
        assert_eq!(start_pos(None, 120.0, &[AREA]), corner);
        assert_eq!(start_pos(Some((40.0, 60.0)), 120.0, &[AREA]), (40.0, 60.0));
        // Çıkarılmış ekrandaki yer.
        assert_eq!(start_pos(Some((3000.0, 60.0)), 120.0, &[AREA]), corner);
    }

    #[test]
    fn grows_up_in_lower_half_and_stays_on_screen() {
        // Üst yarı: üst kenar sabit. Alt yarı: alt kenar sabit; küçülünce eski yerine döner.
        assert_eq!(fit_y(100.0, 80.0, 300.0, Some(AREA)), 100.0);
        assert_eq!(fit_y(800.0, 80.0, 300.0, Some(AREA)), 580.0);
        assert_eq!(fit_y(580.0, 300.0, 80.0, Some(AREA)), 800.0);
        // Ortaya yakın pencere büyürken iş alanının altına taşmaz.
        assert_eq!(
            fit_y(420.0, 64.0, 360.0, Some((0.0, 0.0, 1440.0, 700.0))),
            124.0
        );
        assert_eq!(
            fit_y(330.0, 40.0, 360.0, Some((0.0, 0.0, 800.0, 600.0))),
            10.0
        );
    }

    #[test]
    fn saved_tolerates_partial_and_unknown_json() {
        let s: Saved = serde_json::from_str(r#"{"open":true,"fazla":1}"#).unwrap();
        assert!(s.open);
        assert_eq!((s.x, s.height), (None, None));
    }
}
