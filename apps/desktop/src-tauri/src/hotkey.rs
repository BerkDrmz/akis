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

use crate::lang::{self, t};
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
fn parse(s: &str, en: bool) -> Result<Shortcut, String> {
    let sc: Shortcut = s.parse().map_err(|_| {
        if en {
            format!("\"{s}\" could not be understood as a shortcut")
        } else {
            format!("\"{s}\" bir kısayol olarak anlaşılmadı")
        }
    })?;
    use tauri_plugin_global_shortcut::Modifiers as M;
    let strong = M::ALT | M::CONTROL | M::SUPER;
    if !sc.mods.intersects(strong) {
        return Err(t(
            en,
            "Kısayolda ⌘, ⌥ ya da ⌃ tuşlarından biri olmalı.",
            "The shortcut must include ⌘, ⌥ or ⌃ (Ctrl / Alt).",
        )
        .into());
    }
    Ok(sc)
}

/// Sistemdeki kaydı verilen kısayola getirir.
fn apply(app: &AppHandle, s: Option<&str>, en: bool) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if let Some(s) = s {
        gs.register(parse(s, en)?).map_err(|_| {
            t(
                en,
                "Bu kısayol kaydedilemedi; başka bir uygulama ya da sistem kullanıyor olabilir.",
                "Could not register this shortcut; another app or the system may already use it.",
            )
            .to_string()
        })?;
    }
    Ok(())
}

/// Açılışta kayıtlı kısayolu etkinleştirir. Kaydedilemezse (ör. başka uygulama aldı) sessizce
/// kapalı kalır; Genel penceresi bunu gösterir.
pub fn install(app: &AppHandle, prefs: &Preferences) {
    let en = lang::is_en_pref(prefs.language);
    if let Err(e) = apply(app, prefs.toggle_shortcut.as_deref(), en) {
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
    let en = lang::is_en_pref(p.language);
    if let Err(e) = apply(&app, shortcut.as_deref(), en) {
        let _ = apply(&app, p.toggle_shortcut.as_deref(), en);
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
        .and_then(|s| parse(&s, false).ok())
        .is_some_and(|sc| app.global_shortcut().is_registered(sc))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn needs_a_strong_modifier() {
        assert!(parse("Alt+Shift+KeyD", false).is_ok());
        assert!(parse("Cmd+Digit1", false).is_ok());
        assert!(parse("Control+Space", true).is_ok());
        assert!(parse("Shift+KeyD", false).is_err());
        assert!(parse("KeyD", true).is_err());
        assert!(parse("Alt+Nope", true).is_err());
    }
}
