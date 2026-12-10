//! Tepsideyken bellek (P01): ana pencere `PARK_AFTER` (5 dk) boyunca gizli kalırsa yok edilir; WebView'in
//! (WebContent süreci) belleği geri verilir. İndirmeler, kuyruklar ve zamanlayıcı çekirdekte
//! sürer. Pencere istenince (`shell::show_main`) yapılandırmadan yeniden kurulur, eski konum ve
//! boyutuyla açılır.
//!
//! - Arayüzde açık bir pencere (diyalog) ya da bağlantı kutusunda yazı varsa park ertelenir;
//!   kullanıcının girdisi kaybolmaz (`set_ui_busy`).
//! - Park edilmiş pencerenin yok edilmesi uygulamayı kapatmaz (`is_parked`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tauri::{
    AppHandle, Manager as _, PhysicalPosition, PhysicalSize, State, WebviewWindow,
    WebviewWindowBuilder,
};

const LABEL: &str = "main";
/// Gizli ana pencere bu kadar beklerse park edilir. Test için `AKIS_PARK_SECS`.
const PARK_AFTER: Duration = Duration::from_secs(5 * 60);

/// Dış konum, iç boyut, büyütülmüş mü.
type Geometry = (PhysicalPosition<i32>, PhysicalSize<u32>, bool);

#[derive(Default)]
pub struct Park {
    /// Pencere kasıtlı olarak yok edildi (ya da ediliyor): çıkış sayılmaz.
    parked: AtomicBool,
    /// Her gizleme / göstermede artar; bekleyen park işi eskiyse hiçbir şey yapmaz.
    generation: AtomicU64,
    /// Arayüzde kaybolmaması gereken girdi var (açık diyalog, yazılmış bağlantı).
    busy: AtomicBool,
    /// Park edilen pencerenin dış konumu, iç boyutu ve büyütülmüş olup olmadığı.
    geometry: Mutex<Option<Geometry>>,
    /// Ana pencere her yeniden kurulduğunda artar (Dock ilerlemesi yeniden uygulanır).
    window_generation: AtomicU64,
}

fn park_after() -> Duration {
    std::env::var("AKIS_PARK_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(PARK_AFTER, Duration::from_secs)
}

pub fn is_parked(app: &AppHandle) -> bool {
    app.try_state::<Park>()
        .is_some_and(|p| p.parked.load(Ordering::SeqCst))
}

pub fn window_generation(app: &AppHandle) -> u64 {
    app.try_state::<Park>()
        .map_or(0, |p| p.window_generation.load(Ordering::SeqCst))
}

/// Pencere gizlendi: park sayacı başlar.
pub fn schedule(app: &AppHandle) {
    let Some(park) = app.try_state::<Park>() else {
        return;
    };
    let generation = park.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(park_after()).await;
        let park = app.state::<Park>();
        if park.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        if park.busy.load(Ordering::SeqCst) {
            // Girdi kaybolmasın; bir süre sonra yeniden bakılır.
            schedule(&app);
            return;
        }
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || park_now(&app2, generation));
    });
}

/// Pencere gösterildi: bekleyen park iptal.
pub fn cancel(app: &AppHandle) {
    if let Some(park) = app.try_state::<Park>() {
        park.generation.fetch_add(1, Ordering::SeqCst);
    }
}

fn park_now(app: &AppHandle, generation: u64) {
    let park = app.state::<Park>();
    if park.generation.load(Ordering::SeqCst) != generation {
        return;
    }
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    if w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false) {
        return;
    }
    if let (Ok(pos), Ok(size)) = (w.outer_position(), w.inner_size()) {
        *park.geometry.lock().unwrap() = Some((pos, size, w.is_maximized().unwrap_or(false)));
    }
    park.parked.store(true, Ordering::SeqCst);
    park.busy.store(false, Ordering::SeqCst);
    if let Err(e) = w.destroy() {
        park.parked.store(false, Ordering::SeqCst);
        log::warn!(target: "akis", "pencere park edilemedi: {e}");
    }
}

/// Ana pencere; park edildiyse yeniden kurulur (gizli). `None`: kurulamadı.
pub fn ensure_main(app: &AppHandle) -> Option<WebviewWindow> {
    if let Some(w) = app.get_webview_window(LABEL) {
        return Some(w);
    }
    let park = app.try_state::<Park>()?;
    if !park.parked.load(Ordering::SeqCst) {
        return None;
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|c| c.label == LABEL)?
        .clone();
    let w = match WebviewWindowBuilder::from_config(app, &config).and_then(|b| b.build()) {
        Ok(w) => w,
        Err(e) => {
            log::warn!(target: "akis", "pencere yeniden kurulamadı: {e}");
            return None;
        }
    };
    if let Some((pos, size, maximized)) = park.geometry.lock().unwrap().take() {
        let _ = w.set_size(size);
        let _ = w.set_position(pos);
        if maximized {
            let _ = w.maximize();
        }
    }
    crate::appearance::apply_saved(&w);
    park.parked.store(false, Ordering::SeqCst);
    park.window_generation.fetch_add(1, Ordering::SeqCst);
    // Küçültme kancası yeni pencerenin adresini öğrenir (ana iş parçacığında).
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || crate::shell::watch_minimize(&app2));
    Some(w)
}

/// Arayüz: kaybolmaması gereken girdi var mı (açık diyalog, yazılmış bağlantı)?
#[tauri::command]
pub fn set_ui_busy(park: State<'_, Park>, busy: bool) {
    park.busy.store(busy, Ordering::SeqCst);
}
