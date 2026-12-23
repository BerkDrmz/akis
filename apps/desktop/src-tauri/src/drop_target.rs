//! Yüzen bırakma hedefi penceresi (A10).
//!
//! - Her zaman üstte duran küçük bir pencere; tarayıcıdan ya da başka bir uygulamadan sürüklenen
//!   bağlantılar ve `.ef2` / `.txt` / `.lst` liste dosyaları üstüne bırakılabilir.
//! - Bırakılan içerik ana pencereyi öne getirir (`shell::show_main`) ve `akis://drop` olayıyla
//!   ekleme akışını açar; ana pencere park edilmişse (P01) `drop_target_take` ilk yüklemede alır.
//! - Açık/kapalı durumu ve son konumu veri klasöründe `birakma.json` (`0600`) olarak saklanır.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter as _, LogicalPosition, Manager as _, RunEvent, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

pub const LABEL: &str = "drop-target";
const FILE: &str = "birakma.json";
const DROP_EVENT: &str = "akis://drop";
const STATE_EVENT: &str = "akis://drop-target-state";
const WIDTH: f64 = 168.0;
const HEIGHT: f64 = 116.0;
const MARGIN: f64 = 20.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    open: bool,
    x: Option<f64>,
    y: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropPayload {
    pub text: Option<String>,
    pub file: Option<PathBuf>,
}

#[derive(Default)]
pub struct DropTargetState {
    saved: Mutex<Saved>,
    pending: Mutex<Option<DropPayload>>,
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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
    app.manage(DropTargetState {
        saved: Mutex::new(saved),
        pending: Mutex::new(None),
    });
}

/// Önceki oturumda açık bırakıldıysa başlangıçta geri açar.
pub fn maybe_reopen(app: &AppHandle) {
    let should = app
        .try_state::<DropTargetState>()
        .is_some_and(|st| st.saved.lock().unwrap().open);
    if should {
        open(app);
    }
}

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL).is_some()
}

pub fn open(app: &AppHandle) {
    if let Some(st) = app.try_state::<DropTargetState>() {
        let mut s = st.saved.lock().unwrap();
        s.open = true;
        store(&s);
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.show();
        let _ = app.emit(STATE_EVENT, true);
        return;
    }
    let handle = app.clone();
    let _ = std::thread::Builder::new()
        .name("akis-birakma".into())
        .spawn(move || match build(&handle) {
            Ok(w) => {
                place(&handle, &w);
                let _ = w.show();
                let _ = handle.emit(STATE_EVENT, true);
            }
            Err(e) => log::warn!(target: "akis", "bırakma hedefi açılamadı: {e}"),
        });
}

pub fn close(app: &AppHandle) {
    if let Some(st) = app.try_state::<DropTargetState>() {
        let mut s = st.saved.lock().unwrap();
        s.open = false;
        store(&s);
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.destroy();
    }
    let _ = app.emit(STATE_EVENT, false);
}

pub fn toggle(app: &AppHandle) -> bool {
    if is_open(app) {
        close(app);
        false
    } else {
        open(app);
        true
    }
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let en = crate::lang::is_en(app);
    let b = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("drop.html".into()))
        .title(crate::lang::t(
            en,
            "Akış — Bırakma hedefi",
            "Akış — Drop target",
        ))
        .inner_size(WIDTH, HEIGHT)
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
    hide_buttons(&w);
    Ok(w)
}

#[cfg(target_os = "macos")]
pub(crate) fn hide_buttons(w: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    let Ok(ptr) = w.ns_window() else {
        return;
    };
    let ns = ptr as usize;
    let _ = w.run_on_main_thread(move || {
        let ns: &NSWindow = unsafe { &*(ns as *const NSWindow) };
        for b in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(btn) = ns.standardWindowButton(b) {
                btn.setHidden(true);
            }
        }
    });
}

/// Ekran iş alanı: x, y, genişlik, yükseklik (mantıksal nokta).
pub(crate) type Area = (f64, f64, f64, f64);

/// Pencerenin ortası hangi iş alanındaysa o.
pub(crate) fn area_of(pos: (f64, f64), size: (f64, f64), areas: &[Area]) -> Option<Area> {
    let (cx, cy) = (pos.0 + size.0 * 0.5, pos.1 + size.1 * 0.5);
    areas
        .iter()
        .copied()
        .find(|&(ax, ay, aw, ah)| cx >= ax && cx <= ax + aw && cy >= ay && cy <= ay + ah)
}

pub(crate) fn work_areas(app: &AppHandle) -> Vec<Area> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let s = m.scale_factor();
            let a = m.work_area();
            (
                f64::from(a.position.x) / s,
                f64::from(a.position.y) / s,
                f64::from(a.size.width) / s,
                f64::from(a.size.height) / s,
            )
        })
        .collect()
}

/// Kayıtlı konum bir ekranın iş alanında görünüyorsa orası; değilse sağ üst köşe.
fn resolve_pos(saved: Option<(f64, f64)>, areas: &[Area]) -> (f64, f64) {
    if let Some(p) = saved
        && area_of(p, (WIDTH, HEIGHT), areas).is_some()
    {
        return p;
    }
    if let Some(&(ax, ay, aw, _ah)) = areas.first() {
        let x = (ax + aw - WIDTH - MARGIN).max(ax + MARGIN);
        let y = ay + MARGIN;
        return (x, y);
    }
    (MARGIN, MARGIN)
}

fn place(app: &AppHandle, w: &WebviewWindow) {
    let saved = app
        .try_state::<DropTargetState>()
        .and_then(|st| {
            let s = st.saved.lock().unwrap();
            Some((s.x?, s.y?))
        });
    let (x, y) = resolve_pos(saved, &work_areas(app));
    let _ = w.set_position(LogicalPosition::new(x, y));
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
                && let Some(st) = app.try_state::<DropTargetState>()
            {
                let mut s = st.saved.lock().unwrap();
                s.x = Some(pos.x as f64 / scale);
                s.y = Some(pos.y as f64 / scale);
                store(&s);
            }
        }
        WindowEvent::Destroyed => {
            let _ = app.emit(STATE_EVENT, false);
        }
        _ => {}
    }
}

#[tauri::command]
pub fn drop_target_open(app: AppHandle) {
    open(&app);
}

#[tauri::command]
pub fn drop_target_close(app: AppHandle) {
    close(&app);
}

#[tauri::command]
pub fn drop_target_toggle(app: AppHandle) -> bool {
    toggle(&app)
}

#[tauri::command]
pub fn drop_target_is_open(app: AppHandle) -> bool {
    is_open(&app)
}

#[tauri::command]
pub fn drop_target_submit(
    app: AppHandle,
    st: State<'_, DropTargetState>,
    text: Option<String>,
    file: Option<PathBuf>,
) {
    let payload = DropPayload { text, file };
    if payload.text.as_deref().is_none_or(|s| s.trim().is_empty()) && payload.file.is_none() {
        return;
    }
    *st.pending.lock().unwrap() = Some(payload.clone());
    crate::shell::show_main(&app);
    let _ = app.emit(DROP_EVENT, payload);
}

#[tauri::command]
pub fn drop_target_take(st: State<'_, DropTargetState>) -> Option<DropPayload> {
    st.pending.lock().unwrap().take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_saved_pos_when_on_screen_else_top_right() {
        let areas = vec![(0.0, 24.0, 1440.0, 876.0)];
        assert_eq!(resolve_pos(Some((400.0, 300.0)), &areas), (400.0, 300.0));
        // Çıkarılmış ekrandaki eski konum sağ üst köşeye düşer.
        let (x, y) = resolve_pos(Some((3000.0, 200.0)), &areas);
        assert_eq!(x, 1440.0 - WIDTH - MARGIN);
        assert_eq!(y, 24.0 + MARGIN);
        assert_eq!(resolve_pos(None, &areas), (1440.0 - WIDTH - MARGIN, 24.0 + MARGIN));
    }

    #[test]
    fn saved_tolerates_partial_and_unknown_json() {
        let s: Saved = serde_json::from_str(r#"{"open":true,"fazla":1}"#).unwrap();
        assert!(s.open);
        assert_eq!(s.x, None);
        assert_eq!(s.y, None);
    }
}
