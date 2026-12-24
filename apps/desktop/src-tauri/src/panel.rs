//! Menü çubuğu / tepsi paneli (P01): simgeye sol tıklayınca simgenin altında açılan küçük
//! pencere. Süren ve sıradaki indirmeleri canlı gösterir, son bitenleri açtırır. Sağ tık eski
//! menüyü açar.
//!
//! - Panel ilk tıklamada yaratılır; odağı kaybedince gizlenir, 2 dakika gizli kalırsa
//!   kapatılır (WebView'in belleği geri verilir, P01 "tepsideyken bellek düşsün").
//! - Dosyaya dokunan komutlar yol değil indirme kimliği alır.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use akis_core::{DownloadId, Panel};
use tauri::{
    AppHandle, Emitter, Manager as _, PhysicalPosition, Rect, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use crate::{Mgr, err, files};

pub const LABEL: &str = "panel";
/// Panel her gösterildiğinde arayüze gider; liste yeniden okunur.
const SHOWN_EVENT: &str = "akis://panel-shown";
const WIDTH: f64 = 360.0;
const HEIGHT: f64 = 468.0;
/// Simgeyle panel ve ekran kenarıyla panel arasındaki boşluk (nokta).
const GAP: f64 = 6.0;
/// Gizli panel bu kadar beklerse kapatılır.
const IDLE_CLOSE: Duration = Duration::from_secs(120);
/// Odağı kaybedip gizlenen panel: simgeye tıklama önce odağı alır, sonra tıklama gelir. Bu
/// süre içindeki tıklama paneli yeniden açmaz (simgeye ikinci tıklama paneli kapatır).
const REOPEN_GUARD: Duration = Duration::from_millis(350);
const ACTIVE_ROWS: usize = 12;
const RECENT_ROWS: usize = 6;

#[derive(Default)]
pub struct PanelState {
    hidden_at: Mutex<Option<Instant>>,
    /// Her gösterme / gizlemede artar; bekleyen "kapat" işi eskiyse hiçbir şey yapmaz.
    generation: AtomicU64,
}

/// Simgeye sol tıklama.
pub fn toggle(app: &AppHandle, anchor: Rect) {
    if app
        .get_webview_window(LABEL)
        .is_some_and(|w| w.is_visible().unwrap_or(false))
    {
        hide(app, true);
        return;
    }
    let recent = app
        .state::<PanelState>()
        .hidden_at
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed() < REOPEN_GUARD);
    if !recent {
        show(app, anchor);
    }
}

fn show(app: &AppHandle, anchor: Rect) {
    let w = match app.get_webview_window(LABEL) {
        Some(w) => w,
        None => match build(app) {
            Ok(w) => w,
            Err(e) => {
                log::warn!(target: "akis", "panel açılamadı: {e}");
                return;
            }
        },
    };
    place(app, &w, anchor);
    app.state::<PanelState>()
        .generation
        .fetch_add(1, Ordering::SeqCst);
    let _ = w.show();
    let _ = w.set_focus();
    let _ = app.emit_to(LABEL, SHOWN_EVENT, ());
    #[cfg(target_os = "macos")]
    {
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || outside::start(&app2));
    }
}

/// Paneli gizler. `restore_focus`: panel tıklamayla kapandıysa ve ana pencere de gizliyse
/// macOS'ta öndeki uygulama geri gelir (Akış boş menü çubuğuyla önde kalmaz).
pub fn hide(app: &AppHandle, restore_focus: bool) {
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    if !w.is_visible().unwrap_or(false) {
        return;
    }
    let _ = w.hide();
    #[cfg(target_os = "macos")]
    let _ = app.run_on_main_thread(outside::stop);
    let state = app.state::<PanelState>();
    *state.hidden_at.lock().unwrap() = Some(Instant::now());
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    #[cfg(target_os = "macos")]
    if restore_focus
        && !app
            .get_webview_window("main")
            .is_some_and(|m| m.is_visible().unwrap_or(false))
    {
        let _ = app.hide();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = restore_focus;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(IDLE_CLOSE).await;
        if app.state::<PanelState>().generation.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Some(w) = app.get_webview_window(LABEL)
            && !w.is_visible().unwrap_or(true)
        {
            let _ = w.destroy();
        }
    });
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let b = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("panel.html".into()))
        .title("Akış")
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        // macOS 14'ten beri uygulama simge tıklamasıyla her zaman öne geçemiyor; panel öne
        // geçmemiş olsa da ilk tıklama doğrudan düğmeye gider.
        .accept_first_mouse(true)
        .visible(false);
    // WebView2 aynı veri klasöründeki pencerelerde aynı bayrakları ister (P08).
    let b = match crate::render::browser_args() {
        Some(a) => b.additional_browser_args(a),
        None => b,
    };
    // macOS: başlıklı pencere yerel köşe yuvarlaması ve gölge verir; başlık çubuğu içerikle
    // örtüşür, düğmeler gizlenir. Diğerlerinde kenarsız.
    #[cfg(target_os = "macos")]
    let b = b
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    #[cfg(not(target_os = "macos"))]
    let b = b.decorations(false);
    let w = b.build()?;
    crate::appearance::apply_saved(&w);
    #[cfg(target_os = "macos")]
    bare_window(&w);
    let app2 = app.clone();
    w.on_window_event(move |e| {
        if let WindowEvent::Focused(false) = e {
            hide(&app2, false);
        }
    });
    Ok(w)
}

/// Pencere düğmelerini gizler ve sürüklenmeyi kapatır.
#[cfg(target_os = "macos")]
fn bare_window(w: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    let Ok(ptr) = w.ns_window() else {
        return;
    };
    // SAFETY: Tauri'nin verdiği işaretçi bu pencerenin canlı `NSWindow`'udur; bu işlev ana
    // iş parçacığında (tepsi olayında) çağrılır.
    let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
    for b in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(btn) = ns.standardWindowButton(b) {
            btn.setHidden(true);
        }
    }
    ns.setMovable(false);
}

/// macOS: panel açıkken başka uygulamaya yapılan tıklama paneli gizler. Akış öne geçemediyse
/// panel odak almaz ve odak kaybı olayı da gelmez; bu yüzden sistem genelinde fare tıklaması
/// dinlenir (yalnızca tıklama olduğu bilgisi; tuş vuruşu dinlenmez, izin gerekmez).
#[cfg(target_os = "macos")]
mod outside {
    use std::cell::RefCell;
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSEvent, NSEventMask};
    use tauri::AppHandle;

    thread_local! {
        static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }

    /// Ana iş parçacığında çağrılır.
    pub fn start(app: &AppHandle) {
        stop();
        let app = app.clone();
        let block = RcBlock::new(move |_: NonNull<NSEvent>| super::hide(&app, false));
        let mask =
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        let m = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block);
        MONITOR.with(|c| *c.borrow_mut() = m);
    }

    /// Ana iş parçacığında çağrılır.
    pub fn stop() {
        if let Some(m) = MONITOR.with(|c| c.borrow_mut().take()) {
            // SAFETY: `addGlobalMonitor…` dönüşü olan gözlemci.
            unsafe { NSEvent::removeMonitor(&m) };
        }
    }
}

/// Paneli simgenin altına (simge ekranın alt yarısındaysa üstüne) yerleştirir.
fn place(app: &AppHandle, w: &WebviewWindow, anchor: Rect) {
    let scale = w.scale_factor().unwrap_or(1.0);
    let pos = anchor.position.to_physical::<f64>(scale);
    let size = anchor.size.to_physical::<f64>(scale);
    let monitor = app
        .monitor_from_point(pos.x + size.width / 2.0, pos.y)
        .ok()
        .flatten()
        .or_else(|| w.current_monitor().ok().flatten());
    let s = monitor.as_ref().map_or(scale, |m| m.scale_factor());
    let screen = monitor.map(|m| {
        let (p, z) = (m.position(), m.size());
        (p.x as f64, p.y as f64, z.width as f64, z.height as f64)
    });
    let (x, y) = position(
        (pos.x, pos.y, size.width, size.height),
        screen,
        (WIDTH * s, HEIGHT * s),
        GAP * s,
    );
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}

/// Saf hesap (fiziksel piksel): simgenin ortasına hizalı, ekrandan taşmaz.
fn position(
    anchor: (f64, f64, f64, f64),
    screen: Option<(f64, f64, f64, f64)>,
    panel: (f64, f64),
    gap: f64,
) -> (f64, f64) {
    let (ax, ay, aw, ah) = anchor;
    let (pw, ph) = panel;
    let mut x = ax + aw / 2.0 - pw / 2.0;
    let mut y = ay + ah + gap;
    if let Some((sx, sy, sw, sh)) = screen {
        x = x.min(sx + sw - pw - gap).max(sx + gap);
        if ay - sy > sh / 2.0 {
            // Görev çubuğu altta (Windows, bazı Linux masaüstleri): panel simgenin üstünde.
            y = ay - ph - gap;
        }
        y = y.min(sy + sh - ph - gap).max(sy);
    }
    (x, y)
}

#[tauri::command]
pub fn panel_snapshot(m: State<'_, Mgr>) -> Result<Panel, String> {
    m.panel(ACTIVE_ROWS, RECENT_ROWS).map_err(err)
}

#[tauri::command]
pub fn panel_hide(app: AppHandle) {
    hide(&app, true);
}

#[tauri::command]
pub fn panel_open_main(app: AppHandle) {
    hide(&app, false);
    crate::shell::show_main(&app);
}

#[tauri::command]
pub async fn panel_open_file(
    app: AppHandle,
    m: State<'_, Mgr>,
    id: DownloadId,
) -> Result<(), String> {
    let path = files::done_path(&m, id)?;
    hide(&app, false);
    crate::open_path(&path, crate::lang::is_en(&app))
}

#[tauri::command]
pub async fn panel_reveal(app: AppHandle, m: State<'_, Mgr>, id: DownloadId) -> Result<(), String> {
    let path = files::done_path(&m, id)?;
    hide(&app, false);
    crate::reveal(&path).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::position;

    const SCREEN: Option<(f64, f64, f64, f64)> = Some((0.0, 0.0, 3024.0, 1964.0));

    #[test]
    fn centres_under_the_icon() {
        let (x, y) = position((1500.0, 0.0, 60.0, 48.0), SCREEN, (720.0, 936.0), 12.0);
        assert_eq!((x, y), (1170.0, 60.0));
    }

    #[test]
    fn stays_on_screen_near_the_right_edge() {
        let (x, _) = position((2990.0, 0.0, 30.0, 48.0), SCREEN, (720.0, 936.0), 12.0);
        assert_eq!(x, 3024.0 - 720.0 - 12.0);
    }

    #[test]
    fn opens_above_a_bottom_taskbar() {
        let (_, y) = position((2800.0, 1920.0, 40.0, 40.0), SCREEN, (720.0, 936.0), 12.0);
        assert_eq!(y, 1920.0 - 936.0 - 12.0);
    }
}
