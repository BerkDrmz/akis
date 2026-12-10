//! macOS menü çubuğu (P12, O05): Türkçe / İngilizce Akış, Düzen, Görünüm, Pencere ve Yardım
//! menüleri.
//!
//! Tauri'nin hazır menüsü sabit İngilizcedir ve Yardım menüsü boştur. Bu menüde hazır öğeler
//! (kes, kopyala, gizle, çık…) seçili dildeki adlarıyla durur; Akış'a özgü öğeler (`akis:` ile
//! başlayan kimlikler) ana pencereyi öne getirip arayüze `akis://menu` olayıyla eylemin adını
//! yollar. Pencere ve Yardım menüleri Tauri'nin kimlikleriyle kurulur; macOS onları pencere
//! listesi ve yardım araması için tanır.
//!
//! Windows ve Linux'ta menü çubuğu yoktur; aynı öğeler araç çubuğundaki Yardım düğmesindedir.

use tauri::menu::{
    HELP_SUBMENU_ID, Menu, MenuItem, PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID,
};
use tauri::{AppHandle, Emitter as _, Wry};

use crate::lang::t;

pub const EVENT: &str = "akis://menu";
const PREFIX: &str = "akis:";

/// Arayüzün tanıdığı eylemler (`App.tsx` `onMenu`).
const ACTIONS: &[&str] = &[
    "about",
    "general",
    "sidebar",
    "drop_target",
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

pub fn build(app: &AppHandle, en: bool) -> tauri::Result<Menu<Wry>> {
    let sep = || PredefinedMenuItem::separator(app);
    let akis = Submenu::with_items(
        app,
        "Akış",
        true,
        &[
            &item(app, "about", t(en, "Akış Hakkında", "About Akış"), None)?,
            &sep()?,
            &item(
                app,
                "general",
                t(en, "Ayarlar…", "Settings…"),
                Some("CmdOrCtrl+,"),
            )?,
            &sep()?,
            &PredefinedMenuItem::services(app, Some(t(en, "Hizmetler", "Services")))?,
            &sep()?,
            &PredefinedMenuItem::hide(app, Some(t(en, "Akış'ı Gizle", "Hide Akış")))?,
            &PredefinedMenuItem::hide_others(
                app,
                Some(t(en, "Diğerlerini Gizle", "Hide Others")),
            )?,
            &PredefinedMenuItem::show_all(app, Some(t(en, "Tümünü Göster", "Show All")))?,
            &sep()?,
            &PredefinedMenuItem::quit(app, Some(t(en, "Akış'tan Çık", "Quit Akış")))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        t(en, "Düzen", "Edit"),
        true,
        &[
            &PredefinedMenuItem::undo(app, Some(t(en, "Geri Al", "Undo")))?,
            &PredefinedMenuItem::redo(app, Some(t(en, "Yinele", "Redo")))?,
            &sep()?,
            &PredefinedMenuItem::cut(app, Some(t(en, "Kes", "Cut")))?,
            &PredefinedMenuItem::copy(app, Some(t(en, "Kopyala", "Copy")))?,
            &PredefinedMenuItem::paste(app, Some(t(en, "Yapıştır", "Paste")))?,
            &PredefinedMenuItem::select_all(app, Some(t(en, "Tümünü Seç", "Select All")))?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        t(en, "Görünüm", "View"),
        true,
        &[
            &item(
                app,
                "sidebar",
                t(en, "Kenar Çubuğunu Göster / Gizle", "Show / Hide Sidebar"),
                Some("Alt+CmdOrCtrl+S"),
            )?,
            &item(
                app,
                "drop_target",
                t(en, "Bırakma Hedefi Penceresi", "Floating Drop Target"),
                Some("Alt+CmdOrCtrl+D"),
            )?,
            &sep()?,
            &zoom(
                app,
                "zoom-reset",
                t(en, "Gerçek Boyut", "Actual Size"),
                "CmdOrCtrl+0",
            )?,
            &zoom(app, "zoom-in", t(en, "Büyüt", "Zoom In"), "CmdOrCtrl+=")?,
            &zoom(app, "zoom-out", t(en, "Küçült", "Zoom Out"), "CmdOrCtrl+-")?,
            &sep()?,
            &PredefinedMenuItem::fullscreen(
                app,
                Some(t(en, "Tam Ekran", "Toggle Full Screen")),
            )?,
        ],
    )?;
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        t(en, "Pencere", "Window"),
        true,
        &[
            &PredefinedMenuItem::minimize(
                app,
                Some(t(en, "Simge Durumuna Küçült", "Minimize")),
            )?,
            &PredefinedMenuItem::maximize(app, Some(t(en, "Pencereyi Büyüt", "Zoom")))?,
            &sep()?,
            &PredefinedMenuItem::close_window(
                app,
                Some(t(en, "Pencereyi Kapat", "Close Window")),
            )?,
        ],
    )?;
    let help = Submenu::with_id_and_items(
        app,
        HELP_SUBMENU_ID,
        t(en, "Yardım", "Help"),
        true,
        &[
            &item(
                app,
                "guide",
                t(en, "Kullanım Kılavuzu", "User Guide"),
                None,
            )?,
            &item(
                app,
                "shortcuts",
                t(en, "Klavye Kısayolları", "Keyboard Shortcuts"),
                Some("CmdOrCtrl+/"),
            )?,
            &item(
                app,
                "troubleshoot",
                t(en, "Sorun Giderme", "Troubleshooting"),
                None,
            )?,
            &sep()?,
            &item(
                app,
                "report",
                t(en, "Sorun Bildir…", "Report a Problem…"),
                None,
            )?,
            &item(
                app,
                "updates",
                t(en, "Güncellemeleri Denetle…", "Check for Updates…"),
                None,
            )?,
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
        Some("drop_target") => {
            crate::drop_target::toggle(app);
            return;
        }
        _ => {}
    }
    let Some(action) = id.strip_prefix(PREFIX).filter(|a| ACTIONS.contains(a)) else {
        return;
    };
    crate::shell::show_main(app);
    let _ = app.emit(EVENT, action);
}
