//! Masaüstü tarafında arayüz dili (O05, 2. aşama).
//!
//! `Preferences::language` (`system` / `tr` / `en`) sistem diliyle birlikte çözülür:
//! sistem dili Türkçeyse Türkçe, değilse İngilizce (`src/lib/i18n.ts` ile aynı kural).
//! Dil değişince macOS menü çubuğu, tepsi menüsü ve bildirim eylemleri anında yenilenir.

use akis_core::Language;
use akis_core::state::QueueKind;
use tauri::{AppHandle, Manager as _};

use crate::Mgr;

/// Sistem dili Türkçe mi?
pub fn system_is_tr() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSLocale;
        let langs = NSLocale::preferredLanguages();
        if let Some(first) = langs.firstObject() {
            return is_tr_tag(&first.to_string());
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
        // Birincil dil kimliği alt 10 bittedir; Türkçe = 0x1f (LANG_TURKISH).
        let primary = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
        if primary != 0 {
            return primary == 0x1f;
        }
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return is_tr_tag(trimmed);
            }
        }
    }
    false
}

fn is_tr_tag(tag: &str) -> bool {
    let lower = tag.trim().to_ascii_lowercase();
    lower == "tr" || lower.starts_with("tr-") || lower.starts_with("tr_") || lower.starts_with("tr.")
}

/// Tercihten İngilizce mi (`true`) Türkçe mi (`false`).
pub fn is_en_pref(pref: Language) -> bool {
    match pref {
        Language::Tr => false,
        Language::En => true,
        Language::System => !system_is_tr(),
    }
}

/// Uygulamanın geçerli dili İngilizce mi?
pub fn is_en(app: &AppHandle) -> bool {
    app.try_state::<Mgr>()
        .map(|m| is_en_pref(m.preferences().language))
        .unwrap_or_else(|| !system_is_tr())
}

/// Kısa çift metin seçici (`src/lib/i18n.ts`'teki `t(tr, en)` ile aynı sıra).
#[inline]
pub fn t<'a>(en: bool, tr: &'a str, en_text: &'a str) -> &'a str {
    if en { en_text } else { tr }
}

/// Yerleşik kuyruğun kullanıcıya gösterilecek adı (`src/lib/names.ts` ile aynı kural).
pub fn queue_name(en: bool, kind: QueueKind, name: &str) -> &str {
    if !en {
        return name;
    }
    match kind {
        QueueKind::Main if name == "Ana kuyruk" => "Main queue",
        QueueKind::Sync if name == "Senkronizasyon" => "Synchronization",
        _ => name,
    }
}

/// `QueueDone` olayındaki kuyruk adı (yalnızca yerleşik varsayılan adlarsa çevrilir).
pub fn queue_name_text(en: bool, name: &str) -> &str {
    if !en {
        return name;
    }
    match name {
        "Ana kuyruk" => "Main queue",
        "Senkronizasyon" => "Synchronization",
        _ => name,
    }
}

/// Dil değişince işletim sistemi yüzeylerini (menü çubuğu, tepsi, bildirim düğmeleri) yeniler.
pub fn apply(app: &AppHandle, m: &Mgr) {
    let en = is_en_pref(m.preferences().language);
    #[cfg(target_os = "macos")]
    match crate::menu::build(app, en) {
        Ok(menu) => {
            let _ = app.set_menu(menu);
        }
        Err(e) => log::warn!(target: "akis", "menü yenilenemedi: {e}"),
    }
    crate::shell::refresh_language(app, m, en);
    crate::notify::set_language(en);
    if let Some(w) = app.get_webview_window(crate::done::LABEL) {
        let _ = w.set_title(t(en, "İndirme tamamlandı", "Download finished"));
    }
    crate::progress::refresh_language(app, m, en);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_explicit_and_locale_tags() {
        assert!(!is_en_pref(Language::Tr));
        assert!(is_en_pref(Language::En));
        assert!(is_tr_tag("tr"));
        assert!(is_tr_tag("tr-TR"));
        assert!(is_tr_tag("tr_TR.UTF-8"));
        assert!(!is_tr_tag("en-US"));
        assert!(!is_tr_tag("trend"));
    }

    #[test]
    fn built_in_queue_names_translate_only_when_unmodified() {
        assert_eq!(queue_name(false, QueueKind::Main, "Ana kuyruk"), "Ana kuyruk");
        assert_eq!(queue_name(true, QueueKind::Main, "Ana kuyruk"), "Main queue");
        assert_eq!(
            queue_name(true, QueueKind::Sync, "Senkronizasyon"),
            "Synchronization"
        );
        assert_eq!(queue_name(true, QueueKind::Main, "Gece"), "Gece");
        assert_eq!(queue_name(true, QueueKind::User, "Ana kuyruk"), "Ana kuyruk");
    }
}
