//! "İndirme tamamlandı" penceresi (C05).
//!
//! - İndirme bitince ekranın sağ altında küçük bir pencere açılır: Aç, Birlikte aç, Klasörde
//!   göster ve dosyayı başka bir uygulamaya sürükleme kutusu. Pencere odağı çalmaz; Akış öne
//!   gelmez. Fare üstünde değilken ve pencere etkin değilken 10 saniye sonra kendiliğinden kapanır.
//! - Birlikte eklenenler (eklenme anları birbirine 2 saniyeden yakın) tek özet olarak gösterilir:
//!   grupta süren indirme varken beklenir, son biten pencereyi açar. Pencere açıkken biten
//!   başka indirmeler aynı pencereye eklenir.
//! - Pencere gösterilince "İndirme bitti" sistem bildirimi gitmez (aynı şeyi iki kez söylemez).
//!   Susturma (30 dakika, 1 saat, 8 saat ya da Akış yeniden açılana kadar) pencereyi ve bu
//!   bildirimi birlikte susturur; bellekte tutulur.
//! - Ayar (açık / kapalı, varsayılan açık) veri klasöründe `tamamlandi.json`.
//! - Pencere kapatılınca yok edilir (WebView belleği geri verilir).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use akis_core::{DownloadId, Manager, Record, Status};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter as _, LogicalPosition, Manager as _, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::{Mgr, err, files};

pub const LABEL: &str = "done";
const FILE: &str = "tamamlandi.json";
/// Pencere açıkken yeni biten eklenince arayüze gider.
const CHANGED: &str = "akis://done-changed";
const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 232.0;
/// Ekran kenarından boşluk (nokta).
const MARGIN: f64 = 16.0;
/// Bu kadar yakın anlarda eklenenler bir grup sayılır (milisaniye).
const BATCH_MS: i64 = 2_000;
/// Özette en çok bu kadar indirme listelenir.
const MAX_ITEMS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    enabled: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mute {
    Until(Instant),
    /// Akış yeniden açılana kadar.
    Session,
}

#[derive(Default)]
pub struct DoneState {
    saved: Mutex<Saved>,
    mute: Mutex<Option<Mute>>,
    /// Grubun ilk eklenme anı → bitip pencereyi bekleyenler.
    waiting: Mutex<HashMap<i64, Vec<DownloadId>>>,
    /// Pencerede gösterilenler.
    shown: Mutex<Vec<DownloadId>>,
    /// Pencere açılmayı bekliyor (O08: başka bir uygulama tam ekranda).
    deferred: AtomicBool,
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

pub fn restore(app: &AppHandle) {
    let saved = file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
        .unwrap_or_default();
    app.manage(DoneState {
        saved: Mutex::new(saved),
        ..Default::default()
    });
}

impl DoneState {
    fn muted(&self) -> bool {
        let mut m = self.mute.lock().unwrap();
        match *m {
            Some(Mute::Session) => true,
            Some(Mute::Until(t)) if Instant::now() < t => true,
            Some(Mute::Until(_)) => {
                *m = None;
                false
            }
            None => false,
        }
    }
}

/// Grup üyesi: kimlik, eklenme anı (ms), sürüyor mu.
type Member = (DownloadId, i64, bool);

/// Grubun anahtarı (ilk eklenme anı) ve grupta başka süren indirme olup olmadığı. Grup, eklenme
/// anları zincirleme birbirine `BATCH_MS`'ten yakın olan indirmelerdir.
fn batch(id: DownloadId, created_at: i64, all: &[Member]) -> (i64, bool) {
    let mut times: Vec<Member> = all.to_vec();
    times.sort_by_key(|m| m.1);
    let Some(pos) = times.iter().position(|m| m.0 == id) else {
        return (created_at, false);
    };
    let mut lo = pos;
    while lo > 0 && times[lo].1 - times[lo - 1].1 <= BATCH_MS {
        lo -= 1;
    }
    let mut hi = pos;
    while hi + 1 < times.len() && times[hi + 1].1 - times[hi].1 <= BATCH_MS {
        hi += 1;
    }
    let running = times[lo..=hi].iter().any(|m| m.0 != id && m.2);
    (times[lo].1, running)
}

/// Bir indirme bitti. `true`: pencere gösterildi ya da grup bekleniyor, ya da susturuldu; sistem
/// bildirimi gönderilmez. `false`: pencere kapalı, bildirim her zamanki gibi.
pub fn finished(app: &AppHandle, m: &Manager, rec: &Record) -> bool {
    let Some(st) = app.try_state::<DoneState>() else {
        return false;
    };
    if !st.saved.lock().unwrap().enabled {
        return false;
    }
    if st.muted() {
        return true;
    }
    let (key, running) = batch(rec.id, rec.created_at, &members(m));
    let ids = {
        let mut w = st.waiting.lock().unwrap();
        let group = w.entry(key).or_default();
        group.push(rec.id);
        if running {
            return true;
        }
        w.remove(&key).unwrap_or_default()
    };
    show(app, &st, ids);
    true
}

fn members(m: &Manager) -> Vec<Member> {
    m.list()
        .unwrap_or_default()
        .iter()
        .map(|r| (r.id, r.created_at, r.status == Status::Running))
        .collect()
}

/// Süren bir indirme başarısız oldu ya da durduruldu: grubunda bitmiş ve bekleyenler varsa ve
/// başka süren kalmadıysa özet şimdi gösterilir.
pub fn stopped(app: &AppHandle, m: &Manager, rec: &Record) {
    let Some(st) = app.try_state::<DoneState>() else {
        return;
    };
    if st.waiting.lock().unwrap().is_empty() {
        return;
    }
    let (key, running) = batch(rec.id, rec.created_at, &members(m));
    if running {
        return;
    }
    let Some(ids) = st.waiting.lock().unwrap().remove(&key) else {
        return;
    };
    if st.saved.lock().unwrap().enabled && !st.muted() {
        show(app, &st, ids);
    }
}

fn show(app: &AppHandle, st: &DoneState, ids: Vec<DownloadId>) {
    let existing = app.get_webview_window(LABEL);
    let deferred = st.deferred.load(Ordering::SeqCst);
    {
        let mut shown = st.shown.lock().unwrap();
        if existing.is_none() && !deferred {
            shown.clear();
        }
        for id in ids {
            if !shown.contains(&id) {
                shown.push(id);
            }
        }
        let n = shown.len();
        if n > MAX_ITEMS {
            shown.drain(..n - MAX_ITEMS);
        }
    }
    if let Some(w) = existing {
        let _ = app.emit_to(LABEL, CHANGED, ());
        show_quietly(&w);
        return;
    }
    if deferred {
        // Bekleyen pencere açılınca bunları da gösterir.
        return;
    }
    // O08: başka bir uygulama tam ekrandayken (oyun, sunum, film) pencere açılmaz; tam ekran
    // bitince biriken hepsi tek pencerede gösterilir.
    st.deferred.store(true, Ordering::SeqCst);
    crate::fullscreen::after_free(app, Duration::MAX, "tamamlandı penceresi", |app| {
        let st = app.state::<DoneState>();
        st.deferred.store(false, Ordering::SeqCst);
        let enabled = st.saved.lock().unwrap().enabled;
        if !enabled || st.muted() || st.shown.lock().unwrap().is_empty() {
            st.shown.lock().unwrap().clear();
            return;
        }
        open(app);
    });
}

fn open(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = app.emit_to(LABEL, CHANGED, ());
        show_quietly(&w);
        return;
    }
    match build(app) {
        Ok(w) => {
            place(app, &w);
            show_quietly(&w);
        }
        Err(e) => log::warn!(target: "akis", "tamamlandı penceresi açılamadı: {e}"),
    }
}

/// Pencereyi odak almadan öne getirir. `show()` macOS'ta `makeKeyAndOrderFront` çağırır: Akış
/// öndeyken bu pencere etkin olur ve ana pencerede yazılanlar (⌘K, bağlantı kutusu) buraya gider.
/// `orderFrontRegardless` pencereyi yalnızca gösterir; tıklanınca her zamanki gibi etkinleşir.
fn show_quietly(w: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    if let Ok(ptr) = w.ns_window() {
        use objc2_app_kit::NSWindow;
        let ns = ptr as usize;
        // SAFETY: Tauri'nin verdiği işaretçi bu pencerenin canlı `NSWindow`'udur; ana iş
        // parçacığında kullanılır.
        let _ = w.run_on_main_thread(move || {
            let ns: &NSWindow = unsafe { &*(ns as *const NSWindow) };
            ns.orderFrontRegardless();
        });
        return;
    }
    let _ = w.show();
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let en = crate::lang::is_en(app);
    let b = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("done.html".into()))
        .title(crate::lang::t(
            en,
            "İndirme tamamlandı",
            "Download finished",
        ))
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        // Klavyeyi alamaz: başka bir Akış penceresi (ör. simge durumunda açılan ilerleme
        // penceresi) kapanınca ya da küçülünce macOS klavyeyi en öndeki bu pencereye verirdi.
        // İmleç üstüne gelince `done_focusable` ile açılır; ilk tıklama da düğmeye gider.
        .focusable(false)
        .accept_first_mouse(true)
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

/// macOS: pencere düğmeleri gizlenir; kapatma arayüzdedir. Pencere sürüklenebilir kalır.
#[cfg(target_os = "macos")]
fn hide_buttons(w: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    let Ok(ptr) = w.ns_window() else {
        return;
    };
    // SAFETY: Tauri'nin verdiği işaretçi bu pencerenin canlı `NSWindow`'udur. Pencere ana iş
    // parçacığında kurulduğu için düğmeler orada değiştirilir.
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

/// Ana pencerenin bulunduğu (yoksa ana) ekranın iş alanında sağ alt köşe.
fn place(app: &AppHandle, w: &WebviewWindow) {
    let monitor = app
        .get_webview_window("main")
        .and_then(|m| m.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else {
        return;
    };
    let s = m.scale_factor();
    let a = m.work_area();
    let (x, y) = corner(
        (
            a.position.x as f64 / s,
            a.position.y as f64 / s,
            a.size.width as f64 / s,
            a.size.height as f64 / s,
        ),
        (WIDTH, HEIGHT),
    );
    let _ = w.set_position(LogicalPosition::new(x, y));
}

fn corner(area: (f64, f64, f64, f64), size: (f64, f64)) -> (f64, f64) {
    let (x, y, w, h) = area;
    (
        (x + w - size.0 - MARGIN).max(x),
        (y + h - size.1 - MARGIN).max(y),
    )
}

#[derive(Serialize)]
pub struct DoneItem {
    id: DownloadId,
    name: String,
    size: Option<u64>,
    dir: String,
    /// Dosya hâlâ diskte mi.
    exists: bool,
    category: Option<String>,
}

#[tauri::command]
pub fn done_items(st: State<'_, DoneState>, m: State<'_, Mgr>) -> Vec<DoneItem> {
    let ids = st.shown.lock().unwrap().clone();
    ids.into_iter()
        .filter_map(|id| m.store().get(id).ok())
        .filter(|r| r.status == Status::Done)
        .map(|r| {
            let path = r.path.clone().unwrap_or_else(|| r.dir.clone());
            DoneItem {
                id: r.id,
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .or(r.name.clone())
                    .unwrap_or_default(),
                size: r.size.or(Some(r.downloaded)),
                dir: path
                    .parent()
                    .unwrap_or(&r.dir)
                    .to_string_lossy()
                    .into_owned(),
                exists: path.is_file(),
                category: r.category.clone(),
            }
        })
        .collect()
}

fn close(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.destroy();
    }
}

/// İmleç pencerenin üstündeyken klavye alabilir (Esc, Sekme); ayrılınca yine alamaz.
#[tauri::command]
pub fn done_focusable(app: AppHandle, on: bool) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_focusable(on);
    }
}

/// İmleç pencerenin içinde mi? Klavye alamayan pencereye macOS fare olayı göndermez; arayüz
/// "üstündeyken kapanma" için bunu sorar.
#[tauri::command]
pub fn done_pointer_inside(app: AppHandle) -> bool {
    let Some(w) = app.get_webview_window(LABEL) else {
        return false;
    };
    let (Ok(c), Ok(p), Ok(s)) = (w.cursor_position(), w.outer_position(), w.outer_size()) else {
        return false;
    };
    let (x, y) = (p.x as f64, p.y as f64);
    c.x >= x && c.y >= y && c.x < x + s.width as f64 && c.y < y + s.height as f64
}

#[tauri::command]
pub fn done_close(app: AppHandle) {
    close(&app);
}

/// `action`: `open`, `reveal`. Başarıyla yapılınca pencere kapanır (`keep` değilse).
#[tauri::command]
pub async fn done_act(
    app: AppHandle,
    m: State<'_, Mgr>,
    id: DownloadId,
    action: String,
    keep: bool,
) -> Result<(), String> {
    let path = files::done_path(&m, id)?;
    match action.as_str() {
        "open" => crate::open_path(&path, crate::lang::is_en(&app))?,
        "reveal" => crate::reveal(&path).map_err(err)?,
        _ => return Err("Bilinmeyen eylem.".into()),
    }
    if !keep {
        close(&app);
    }
    Ok(())
}

/// Susturma: `minutes` yoksa Akış yeniden açılana kadar. Pencere kapanır.
#[tauri::command]
pub fn done_mute(app: AppHandle, st: State<'_, DoneState>, minutes: Option<u32>) {
    *st.mute.lock().unwrap() = Some(match minutes {
        Some(n) => Mute::Until(Instant::now() + Duration::from_secs(u64::from(n) * 60)),
        None => Mute::Session,
    });
    close(&app);
}

#[tauri::command]
pub fn done_enabled(st: State<'_, DoneState>) -> bool {
    st.saved.lock().unwrap().enabled
}

#[tauri::command]
pub fn set_done_enabled(st: State<'_, DoneState>, enabled: bool) -> Result<(), String> {
    let s = Saved { enabled };
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(err)?;
        }
        let tmp = f.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&s).map_err(err)?).map_err(err)?;
        std::fs::rename(&tmp, &f).map_err(err)?;
    }
    *st.saved.lock().unwrap() = s;
    if !enabled {
        *st.mute.lock().unwrap() = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_chain_and_wait_for_running() {
        let all: Vec<Member> = vec![
            (1, 100_000, false),
            (2, 101_500, true),
            (3, 103_000, false),
            (4, 200_000, false),
        ];
        // 1–2–3 zincir: 2 sürüyor, beklenir; anahtar ilk eklenme anı.
        assert_eq!(batch(1, 100_000, &all), (100_000, true));
        assert_eq!(batch(3, 103_000, &all), (100_000, true));
        // 2 bitince (artık sürmüyor sayılır) kendisi hesaba katılmaz.
        assert_eq!(batch(2, 101_500, &all), (100_000, false));
        // Tek başına eklenen.
        assert_eq!(batch(4, 200_000, &all), (200_000, false));
        // Listede yoksa kendi grubu.
        assert_eq!(batch(9, 5, &all), (5, false));
    }

    #[test]
    fn corner_stays_inside_the_work_area() {
        assert_eq!(
            corner((0.0, 25.0, 1440.0, 875.0), (400.0, 232.0)),
            (1024.0, 652.0)
        );
        // Küçük ekranda sol üstten taşmaz.
        assert_eq!(
            corner((10.0, 20.0, 300.0, 200.0), (400.0, 232.0)),
            (10.0, 20.0)
        );
    }
}
