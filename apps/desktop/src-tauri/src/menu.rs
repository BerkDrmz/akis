//! macOS menü çubuğu (P12): Türkçe Akış, Düzen, Görünüm, Pencere ve Yardım menüleri.
//!
//! Tauri'nin hazır menüsü İngilizcedir ve Yardım menüsü boştur. Bu menüde hazır öğeler
//! (kes, kopyala, gizle, çık…) Türkçe adlarıyla durur; Akış'a özgü öğeler (`akis:` ile başlayan
//! kimlikler) ana pencereyi öne getirip arayüze `akis://menu` olayıyla eylemin adını yollar.
//! Pencere ve Yardım menüleri Tauri'nin kimlikleriyle kurulur; macOS onları pencere listesi
//! ve yardım araması için tanır.
//!
//! Windows ve Linux'ta menü çubuğu yoktur; aynı öğeler araç çubuğundaki Yardım düğmesindedir.

use tauri::menu::{
    HELP_SUBMENU_ID, Menu, MenuItem, PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID,
};
use tauri::{AppHandle, Emitter as _, Wry};

pub const EVENT: &str = "akis://menu";
const PREFIX: &str = "akis:";

/// Arayüzün tanıdığı eylemler (`App.tsx` `onMenu`).
const ACTIONS: &[&str] = &[
    "about",
    "general",
    "sidebar",
    "guide",
    "shortcuts",
    "troubleshoot",
    "report",
    "updates",
];

fn item(
    app: &AppHandle,
    action: &str,
    text: &str,
    accel: Option<&str>,
) -> tauri::Result<MenuItem<Wry>> {
    debug_assert!(ACTIONS.contains(&action));
    MenuItem::with_id(app, format!("{PREFIX}{action}"), text, true, accel)
}

/// Arayüz boyutu (O01): arayüze gitmeden burada uygulanır.
fn zoom(app: &AppHandle, id: &str, text: &str, accel: &str) -> tauri::Result<MenuItem<Wry>> {
    MenuItem::with_id(app, format!("{PREFIX}{id}"), text, true, Some(accel))
}

pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let sep = || PredefinedMenuItem::separator(app);
    let akis = Submenu::with_items(
        app,
        "Akış",
        true,
        &[
            &item(app, "about", "Akış Hakkında", None)?,
            &sep()?,
            &item(app, "general", "Ayarlar…", Some("CmdOrCtrl+,"))?,
            &sep()?,
            &PredefinedMenuItem::services(app, Some("Hizmetler"))?,
            &sep()?,
            &PredefinedMenuItem::hide(app, Some("Akış'ı Gizle"))?,
            &PredefinedMenuItem::hide_others(app, Some("Diğerlerini Gizle"))?,
            &PredefinedMenuItem::show_all(app, Some("Tümünü Göster"))?,
            &sep()?,
            &PredefinedMenuItem::quit(app, Some("Akış'tan Çık"))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Düzen",
        true,
        &[
            &PredefinedMenuItem::undo(app, Some("Geri Al"))?,
            &PredefinedMenuItem::redo(app, Some("Yinele"))?,
            &sep()?,
            &PredefinedMenuItem::cut(app, Some("Kes"))?,
            &PredefinedMenuItem::copy(app, Some("Kopyala"))?,
            &PredefinedMenuItem::paste(app, Some("Yapıştır"))?,
            &PredefinedMenuItem::select_all(app, Some("Tümünü Seç"))?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        "Görünüm",
        true,
        &[
            &item(
                app,
                "sidebar",
                "Kenar Çubuğunu Göster / Gizle",
                Some("Alt+CmdOrCtrl+S"),
            )?,
            &sep()?,
            &zoom(app, "zoom-reset", "Gerçek Boyut", "CmdOrCtrl+0")?,
            &zoom(app, "zoom-in", "Büyüt", "CmdOrCtrl+=")?,
            &zoom(app, "zoom-out", "Küçült", "CmdOrCtrl+-")?,
            &sep()?,
            &PredefinedMenuItem::fullscreen(app, Some("Tam Ekran"))?,
        ],
    )?;
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "Pencere",
        true,
        &[
            &PredefinedMenuItem::minimize(app, Some("Simge Durumuna Küçült"))?,
            &PredefinedMenuItem::maximize(app, Some("Pencereyi Büyüt"))?,
            &sep()?,
            &PredefinedMenuItem::close_window(app, Some("Pencereyi Kapat"))?,
        ],
    )?;
    let help = Submenu::with_id_and_items(
        app,
        HELP_SUBMENU_ID,
        "Yardım",
        true,
        &[
            &item(app, "guide", "Kullanım Kılavuzu", None)?,
            &item(app, "shortcuts", "Klavye Kısayolları", Some("CmdOrCtrl+/"))?,
            &item(app, "troubleshoot", "Sorun Giderme", None)?,
            &sep()?,
            &item(app, "report", "Sorun Bildir…", None)?,
            &item(app, "updates", "Güncellemeleri Denetle…", None)?,
        ],
    )?;
    Menu::with_items(app, &[&akis, &edit, &view, &window, &help])
}

/// Menü seçimi: Akış'a özgü öğeyse pencereyi öne getirip arayüze iletir.
pub fn on_event(app: &AppHandle, id: &str) {
    match id.strip_prefix(PREFIX) {
        Some("zoom-in") => return crate::appearance::zoom_step(app, 1),
        Some("zoom-out") => return crate::appearance::zoom_step(app, -1),
        Some("zoom-reset") => return crate::appearance::zoom_step(app, 0),
        _ => {}
    }
    let Some(action) = id.strip_prefix(PREFIX).filter(|a| ACTIONS.contains(a)) else {
        return;
    };
    crate::shell::show_main(app);
    let _ = app.emit(EVENT, action);
}
