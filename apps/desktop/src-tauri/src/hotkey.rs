//! Pencereyi göster/gizle genel kısayolu (P01).
//!
//! Kısayol tercihlerde `toggle_shortcut` olarak durur (ör. `Alt+Shift+KeyD`) ve yalnızca
//! `set_toggle_shortcut` ile değişir: önce sisteme kaydedilir, başarılıysa yazılır. Başka bir
//! uygulama aynı kısayolu tutuyorsa kayıt başarısız olur ve eski kısayol geri yüklenir.
//! macOS'ta Carbon `RegisterEventHotKey` kullanılır; Erişilebilirlik izni gerekmez.

use akis_core::Preferences;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, State, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::{Mgr, shell};

pub fn plugin() -> TauriPlugin<Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                shell::toggle_main(app);
            }
        })
        .build()
}

/// Kısayolu çözümler ve tek başına ⇧ ya da hiç değiştirici olmayan kısayolları reddeder:
/// bunlar her uygulamada yazmayı bozar.
fn parse(s: &str) -> Result<Shortcut, String> {
    let sc: Shortcut = s
        .parse()
        .map_err(|_| format!("\"{s}\" bir kısayol olarak anlaşılmadı"))?;
    use tauri_plugin_global_shortcut::Modifiers as M;
    let strong = M::ALT | M::CONTROL | M::SUPER;
    if !sc.mods.intersects(strong) {
        return Err("Kısayolda ⌘, ⌥ ya da ⌃ tuşlarından biri olmalı.".into());
    }
    Ok(sc)
}

/// Sistemdeki kaydı verilen kısayola getirir.
fn apply(app: &AppHandle, s: Option<&str>) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if let Some(s) = s {
        gs.register(parse(s)?).map_err(|_| {
            "Bu kısayol kaydedilemedi; başka bir uygulama ya da sistem kullanıyor olabilir."
                .to_string()
        })?;
    }
    Ok(())
}

/// Açılışta kayıtlı kısayolu etkinleştirir. Kaydedilemezse (ör. başka uygulama aldı) sessizce
/// kapalı kalır; Genel penceresi bunu gösterir.
pub fn install(app: &AppHandle, prefs: &Preferences) {
    if let Err(e) = apply(app, prefs.toggle_shortcut.as_deref()) {
        log::warn!(target: "akis", "genel kısayol etkinleştirilemedi: {e}");
    }
}

/// Kısayolu değiştirir ya da (`None`) kaldırır; güncel tercihleri döndürür.
#[tauri::command]
pub fn set_toggle_shortcut(
    app: AppHandle,
    m: State<'_, Mgr>,
    shortcut: Option<String>,
) -> Result<Preferences, String> {
    let shortcut = shortcut
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let mut p = m.preferences();
    if let Err(e) = apply(&app, shortcut.as_deref()) {
        let _ = apply(&app, p.toggle_shortcut.as_deref());
        return Err(e);
    }
    p.toggle_shortcut = shortcut;
    m.set_preferences(p).map_err(|e| e.to_string())?;
    Ok(m.preferences())
}

/// Kısayol şu an sistemde kayıtlı mı (başka uygulama almış olabilir)?
#[tauri::command]
pub fn toggle_shortcut_active(app: AppHandle, m: State<'_, Mgr>) -> bool {
    m.preferences()
        .toggle_shortcut
        .and_then(|s| parse(&s).ok())
        .is_some_and(|sc| app.global_shortcut().is_registered(sc))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn needs_a_strong_modifier() {
        assert!(parse("Alt+Shift+KeyD").is_ok());
        assert!(parse("Cmd+Digit1").is_ok());
        assert!(parse("Control+Space").is_ok());
        assert!(parse("Shift+KeyD").is_err());
        assert!(parse("KeyD").is_err());
        assert!(parse("Alt+Nope").is_err());
    }
}
