//! Pencere durumunun geri yüklenmesi (P11).
//!
//! - Ana pencerenin konumu, iç boyutu ve büyütülmüş olup olmadığı mantıksal piksellerle
//!   saklanır. Açılışta pencere gösterilmeden yerine konur. Kayıtlı yer bugünkü ekranlardan
//!   birinde değilse (ekran çıkarıldı, çözünürlük değişti) pencere ana ekranın ortasına, ekrana
//!   sığan boyutla açılır.
//! - Büyütülmüşken normal boyut ezilmez: büyütme kalkınca eski boyuta dönülür. Simge
//!   durumundaki, gizli ya da tam ekran pencere kaydedilmez.
//! - Kayıt taşıma ve boyutlandırma bitince (kısa bir beklemeyle), kapatırken ve çıkarken yapılır.
//! - Arayüzün kendi durumu (kenar çubuğu genişliği ve görünürlüğü, seçili görünüm, sıralama)
//!   aynı dosyada `ui` altında, arayüzün verdiği biçimde durur.
//!
//! Dosya veri klasöründe `pencere.json`; ekrana özgü olduğu için ayar aktarımına girmez.
//! Park edilip yeniden kurulan pencere (P01) `park` modülünün bellekteki konumunu kullanır.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager as _, RunEvent, State, WindowEvent};

const FILE: &str = "pencere.json";
const LABEL: &str = "main";
/// `tauri.conf.json` ile aynı en küçük boyut.
const MIN: (f64, f64) = (820.0, 440.0);
/// Başlık çubuğundan en az bu kadarı bir ekranda görünmeli.
const VISIBLE: (f64, f64) = (120.0, 32.0);
/// Arayüz durumunun üst sınırı (bayt).
const UI_MAX: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Normal (büyütülmemiş) pencerenin dış konumu ve iç boyutu.
    window: Option<Rect>,
    maximized: bool,
    ui: serde_json::Value,
}

#[derive(Default)]
pub struct WinState {
    saved: Mutex<Saved>,
    generation: AtomicU64,
}

/// Kayıtlı yeri bugünkü ekranlara (mantıksal, iş alanı) uydurur. `None`: ekran bilgisi yok.
/// İlk ekran ana ekran sayılır.
fn fit(r: Rect, screens: &[Rect]) -> Option<Rect> {
    let main = *screens.first()?;
    let w = r.w.max(MIN.0);
    let h = r.h.max(MIN.1);
    // Başlık çubuğu şeridi bir ekranda yeterince görünüyor mu?
    let shows = |s: &Rect| {
        let ox = (r.x + w).min(s.x + s.w) - r.x.max(s.x);
        let oy = (r.y + VISIBLE.1).min(s.y + s.h) - r.y.max(s.y);
        ox >= VISIBLE.0 && oy >= VISIBLE.1
    };
    if screens.iter().any(shows) {
        return Some(Rect {
            x: r.x,
            y: r.y,
            w,
            h,
        });
    }
    let w = w.min(main.w).max(MIN.0.min(main.w));
    let h = h.min(main.h).max(MIN.1.min(main.h));
    Some(Rect {
        x: main.x + (main.w - w) / 2.0,
        y: main.y + (main.h - h) / 2.0,
        w,
        h,
    })
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

fn load() -> Saved {
    file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn store(s: &Saved) {
    let Some(f) = file() else { return };
    let write = || -> std::io::Result<()> {
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = f.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
        std::fs::rename(&tmp, &f)
    };
    if let Err(e) = write() {
        log::warn!(target: "akis", "pencere durumu yazılamadı: {e}");
    }
}

fn screens(app: &AppHandle) -> Vec<Rect> {
    let mut list: Vec<Rect> = Vec::new();
    let primary = app.primary_monitor().ok().flatten();
    let all = app.available_monitors().unwrap_or_default();
    for m in primary.iter().chain(all.iter()) {
        let s = m.scale_factor();
        let a = m.work_area();
        let r = Rect {
            x: a.position.x as f64 / s,
            y: a.position.y as f64 / s,
            w: a.size.width as f64 / s,
            h: a.size.height as f64 / s,
        };
        if !list.contains(&r) {
            list.push(r);
        }
    }
    list
}

/// Açılışta, pencere gösterilmeden önce.
pub fn restore(app: &AppHandle) {
    let saved = load();
    let (rect, maximized) = (saved.window, saved.maximized);
    app.manage(WinState {
        saved: Mutex::new(saved),
        generation: AtomicU64::new(0),
    });
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    if let Some(r) = rect.and_then(|r| fit(r, &screens(app))) {
        let _ = w.set_size(LogicalSize::new(r.w, r.h));
        let _ = w.set_position(LogicalPosition::new(r.x, r.y));
    }
    if maximized {
        let _ = w.maximize();
    }
}

/// Pencerenin bugünkü durumunu kayda geçirir; değiştiyse yazar.
fn capture(app: &AppHandle) {
    let (Some(st), Some(w)) = (app.try_state::<WinState>(), app.get_webview_window(LABEL)) else {
        return;
    };
    if !w.is_visible().unwrap_or(false)
        || w.is_minimized().unwrap_or(true)
        || w.is_fullscreen().unwrap_or(true)
    {
        return;
    }
    let maximized = w.is_maximized().unwrap_or(false);
    let mut s = st.saved.lock().unwrap();
    let mut next = s.clone();
    next.maximized = maximized;
    if !maximized
        && let (Ok(scale), Ok(pos), Ok(size)) =
            (w.scale_factor(), w.outer_position(), w.inner_size())
    {
        next.window = Some(Rect {
            x: pos.x as f64 / scale,
            y: pos.y as f64 / scale,
            w: size.width as f64 / scale,
            h: size.height as f64 / scale,
        });
    }
    if next != *s {
        *s = next;
        store(&s);
    }
}

/// Taşıma ve boyutlandırma bitince kaydeder (her adımda yazılmaz).
fn changed(app: &AppHandle) {
    let Some(st) = app.try_state::<WinState>() else {
        return;
    };
    let generation = st.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        if app.state::<WinState>().generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || capture(&app2));
    });
}

/// `RunEvent`'ler: taşıma ve boyutlandırma, kapatma ve çıkış.
pub fn on_event(app: &AppHandle, event: &RunEvent) {
    match event {
        RunEvent::WindowEvent { label, event, .. } if label == LABEL => match event {
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => changed(app),
            WindowEvent::CloseRequested { .. } => capture(app),
            _ => {}
        },
        RunEvent::ExitRequested { .. } => capture(app),
        _ => {}
    }
}

#[tauri::command]
pub fn ui_state(st: State<'_, WinState>) -> serde_json::Value {
    st.saved.lock().unwrap().ui.clone()
}

#[tauri::command]
pub fn set_ui_state(st: State<'_, WinState>, state: serde_json::Value) -> Result<(), String> {
    if !state.is_object() {
        return Err("arayüz durumu bir nesne olmalı".into());
    }
    if serde_json::to_vec(&state).map_or(usize::MAX, |b| b.len()) > UI_MAX {
        return Err("arayüz durumu çok büyük".into());
    }
    let mut s = st.saved.lock().unwrap();
    if s.ui != state {
        s.ui = state;
        store(&s);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Rect = Rect {
        x: 0.0,
        y: 25.0,
        w: 1512.0,
        h: 920.0,
    };
    const RIGHT: Rect = Rect {
        x: 1512.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };

    #[test]
    fn ekrandaki_yer_aynen_kalir() {
        let r = Rect {
            x: 1700.0,
            y: 100.0,
            w: 1200.0,
            h: 800.0,
        };
        assert_eq!(fit(r, &[MAIN, RIGHT]), Some(r));
        // Kısmen taşan pencere de yerinde kalır; başlık çubuğu görünüyor.
        let r = Rect {
            x: -900.0,
            y: 300.0,
            w: 1100.0,
            h: 700.0,
        };
        assert_eq!(fit(r, &[MAIN]), Some(r));
    }

    #[test]
    fn cikarilan_ekrandaki_pencere_ana_ekrana_ortalanir() {
        let r = Rect {
            x: 1700.0,
            y: 100.0,
            w: 1200.0,
            h: 800.0,
        };
        let got = fit(r, &[MAIN]).unwrap();
        assert_eq!((got.w, got.h), (1200.0, 800.0));
        assert_eq!((got.x, got.y), (156.0, 85.0));
        // Ekrandan büyük boyut ekrana sığdırılır.
        let r = Rect {
            x: 5000.0,
            y: 0.0,
            w: 3000.0,
            h: 2000.0,
        };
        let got = fit(r, &[MAIN]).unwrap();
        assert_eq!((got.x, got.y, got.w, got.h), (0.0, 25.0, 1512.0, 920.0));
    }

    #[test]
    fn baslik_cubugu_gorunmuyorsa_tasinir() {
        // Yalnızca alt kenarı ekranda: başlık çubuğu menü çubuğunun üstünde kalmış.
        let r = Rect {
            x: 100.0,
            y: -700.0,
            w: 1000.0,
            h: 720.0,
        };
        assert_ne!(fit(r, &[MAIN]).unwrap().y, -700.0);
        // Çok dar bir şerit yetmez.
        let r = Rect {
            x: 1512.0 - 50.0,
            y: 100.0,
            w: 1000.0,
            h: 720.0,
        };
        assert_ne!(fit(r, &[MAIN]).unwrap().x, r.x);
    }

    #[test]
    fn en_kucuk_boyut_ve_ekran_yoksa() {
        let r = Rect {
            x: 10.0,
            y: 40.0,
            w: 300.0,
            h: 200.0,
        };
        let got = fit(r, &[MAIN]).unwrap();
        assert_eq!((got.w, got.h), MIN);
        assert_eq!(fit(r, &[]), None);
    }

    #[test]
    fn eski_ya_da_bozuk_dosya() {
        let s: Saved = serde_json::from_str(r#"{"window":{"x":1,"y":2,"w":900,"h":500}}"#).unwrap();
        assert_eq!(s.window.unwrap().w, 900.0);
        assert!(!s.maximized && s.ui.is_null());
        assert!(serde_json::from_str::<Saved>(r#"{"window":"x"}"#).is_err());
    }
}
