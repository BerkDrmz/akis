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

use akis_core::Queue;
use tauri::menu::{
    HELP_SUBMENU_ID, Menu, MenuItem, PredefinedMenuItem, Submenu, WINDOW_SUBMENU_ID,
};
use tauri::{AppHandle, Emitter as _, Manager as _, Wry};

use crate::Mgr;
use crate::lang::{self, t};

pub const EVENT: &str = "akis://menu";
const PREFIX: &str = "akis:";

/// Arayüzün tanıdığı eylemler (`App.tsx` `onMenu`).
const ACTIONS: &[&str] = &[
    "about",
    "general",
    "sidebar",
    "drop_target",
    "mini",
    "guide",
    "recipes",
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

pub fn build(app: &AppHandle, queues: &[Queue], en: bool) -> tauri::Result<Menu<Wry>> {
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
            &item(
                app,
                "mini",
                t(en, "Mini Pencere", "Mini Window"),
                Some("Alt+CmdOrCtrl+M"),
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
    let queue_sub = {
        let sub = Submenu::new(app, t(en, "Kuyruklar", "Queues"), true)?;
        for q in queues {
            let qname = lang::queue_name(en, q.kind, &q.name);
            let text = if q.running {
                format!("{}: {qname}", t(en, "Durdur", "Stop"))
            } else {
                format!("{}: {qname}", t(en, "Başlat", "Start"))
            };
            sub.append(&MenuItem::with_id(
                app,
                format!("{PREFIX}queue:{}", q.id),
                text,
                true,
                None::<&str>,
            )?)?;
        }
        if !queues.is_empty() {
            sub.append(&sep()?)?;
        }
        sub.append(&MenuItem::with_id(
            app,
            format!("{PREFIX}pause_all"),
            t(en, "Tümünü Durdur", "Stop All"),
            true,
            None::<&str>,
        )?)?;
        sub
    };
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
                "recipes",
                t(en, "Ne Yapmak İstiyorsunuz?", "What Do You Want to Do?"),
                None,
            )?,
            &sep()?,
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
    Menu::with_items(app, &[&akis, &edit, &view, &queue_sub, &window, &help])
}

/// Kuyruk durumu ya da dil değişince macOS menü çubuğunu yeniler (E02, O05).
pub fn refresh(app: &AppHandle, queues: &[Queue], en: bool) {
    match build(app, queues, en) {
        Ok(m) => {
            let _ = app.set_menu(m);
        }
        Err(e) => log::warn!(target: "akis", "menü yenilenemedi: {e}"),
    }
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
        Some("mini") => {
            crate::mini::toggle(app);
            return;
        }
        Some("pause_all") => {
            if let Some(m) = app.try_state::<Mgr>() {
                for q in m.queues().unwrap_or_default() {
                    if q.running {
                        let _ = m.stop_queue(q.id);
                    }
                }
                m.pause_all();
            }
            return;
        }
        Some(rest) if rest.starts_with("queue:") => {
            if let Some(qid) = rest.strip_prefix("queue:").and_then(|s| s.parse().ok())
                && let Some(m) = app.try_state::<Mgr>()
            {
                let m = m.inner().clone();
                tauri::async_runtime::spawn(async move {
                    match m.queue(qid) {
                        Ok(q) if q.running => {
                            let _ = m.stop_queue(qid);
                        }
                        Ok(_) => {
                            let _ = m.start_queue(qid);
                        }
                        Err(_) => {}
                    }
                });
            }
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
