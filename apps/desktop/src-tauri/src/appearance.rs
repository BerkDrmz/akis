//! Görünüm (O01): renk kipi, arayüz boyutu, yazı tipi ve boyutu, kenar yumuşatma, hareket.
//!
//! - Renk kipi uygulamanın temasıdır (`AppHandle::set_theme`): pencerelerin çerçevesi ve
//!   web görünümünün `prefers-color-scheme` değeri ondan gelir. Böylece açılışta yanlış
//!   renkte bir kare görünmez ve menü çubuğu paneli de aynı kipte açılır.
//! - Arayüz boyutu ana pencerenin web görünümü yakınlaştırmasıdır (%100–200, onar onar).
//!   Park edilip yeniden kurulan pencereye (P01) de uygulanır.
//! - Yazı tipi, yazı boyutu, kenar yumuşatma ve hareket arayüzde CSS ile uygulanır; burada
//!   yalnızca saklanır ve doğrulanır.
//!
//! Dosya veri klasöründe `gorunum.json`. Değişince `akis://appearance` olayı tüm pencerelere
//! gider.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter as _, Manager as _, State, Theme, WebviewWindow};

const FILE: &str = "gorunum.json";
pub const EVENT: &str = "akis://appearance";
pub const ZOOM: (u16, u16, u16) = (100, 200, 10);
pub const TEXT: (u16, u16) = (85, 140);
/// Kullanıcının yazdığı yazı tipi adının üst sınırı (karakter).
const FONT_MAX: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub scheme: Scheme,
    /// Etkin tema kimliği (O02); hazır temalardan biri ya da `temalar/<kimlik>.json`.
    pub theme: String,
    /// Arayüz boyutu, yüzde.
    pub zoom: u16,
    /// `system`, `rounded`, `serif`, `mono` ya da `custom`.
    pub font: String,
    /// `font` `custom` iken yazı tipinin adı.
    pub font_name: String,
    /// Yazı boyutu, yüzde.
    pub text: u16,
    /// `true`: sistemin kenar yumuşatması (macOS'ta alt piksel); `false`: ince, gri tonlu.
    pub system_smoothing: bool,
    /// `true`: sistem ayarından bağımsız olarak hareketi azalt.
    pub reduce_motion: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            scheme: Scheme::System,
            theme: "akis".into(),
            zoom: 100,
            font: "system".into(),
            font_name: String::new(),
            text: 100,
            system_smoothing: false,
            reduce_motion: false,
        }
    }
}

impl Appearance {
    /// Sınırların dışındaki ya da bilinmeyen değerleri düzeltir.
    fn normalize(mut self) -> Self {
        let (lo, hi, step) = ZOOM;
        self.zoom = (self.zoom.clamp(lo, hi) + step / 2) / step * step;
        self.text = self.text.clamp(TEXT.0, TEXT.1);
        if self.theme.trim().is_empty() || !crate::theme::exists(&self.theme) {
            self.theme = "akis".into();
        }
        if !matches!(
            self.font.as_str(),
            "system" | "rounded" | "serif" | "mono" | "custom"
        ) {
            self.font = "system".into();
        }
        // CSS'e giden ad: tırnak, ters bölü, noktalı virgül ve denetim karakterleri atılır.
        self.font_name = self
            .font_name
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '"' | '\'' | '\\' | ';' | '{' | '}'))
            .take(FONT_MAX)
            .collect::<String>()
            .trim()
            .to_string();
        if self.font == "custom" && self.font_name.is_empty() {
            self.font = "system".into();
        }
        self
    }

    fn theme(&self) -> Option<Theme> {
        match self.scheme {
            Scheme::System => None,
            Scheme::Light => Some(Theme::Light),
            Scheme::Dark => Some(Theme::Dark),
        }
    }
}

pub struct AppearanceState(Mutex<Appearance>);

impl AppearanceState {
    pub fn current_theme(&self) -> String {
        self.0.lock().unwrap().theme.clone()
    }
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

fn load() -> Appearance {
    file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Appearance>(&b).ok())
        .unwrap_or_default()
        .normalize()
}

fn store(a: &Appearance) -> std::io::Result<()> {
    let Some(f) = file() else { return Ok(()) };
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(a)?)?;
    std::fs::rename(&tmp, &f)
}

/// Pencereye özgü kısım: tema (yeniden kurulan pencereler için de) ve ana pencerede yakınlaştırma.
pub fn apply_to(w: &WebviewWindow, a: &Appearance) {
    let _ = w.set_theme(a.theme());
    if w.label() == "main" {
        let _ = w.set_zoom(f64::from(a.zoom) / 100.0);
    }
}

/// Yeni kurulan pencereye kayıtlı görünümü uygular.
pub fn apply_saved(w: &WebviewWindow) {
    if let Some(st) = w.app_handle().try_state::<AppearanceState>() {
        let a = st.0.lock().unwrap().clone();
        apply_to(w, &a);
    }
}

fn apply(app: &AppHandle, a: &Appearance) {
    app.set_theme(a.theme());
    for w in app.webview_windows().values() {
        apply_to(w, a);
    }
}

/// Açılışta: kaydı okur, uygular ve durumu yönetime verir.
pub fn restore(app: &AppHandle) {
    let a = load();
    apply(app, &a);
    app.manage(AppearanceState(Mutex::new(a)));
}

impl AppearanceState {
    pub(crate) fn current(&self) -> Appearance {
        self.0.lock().unwrap().clone()
    }
}

#[tauri::command]
pub fn appearance(st: State<'_, AppearanceState>) -> Appearance {
    st.0.lock().unwrap().clone()
}

pub(crate) fn set(
    app: &AppHandle,
    st: &AppearanceState,
    value: Appearance,
) -> Result<Appearance, String> {
    let a = value.normalize();
    store(&a).map_err(|e| {
        if crate::lang::is_en(app) {
            format!("Could not save appearance: {e}")
        } else {
            format!("Görünüm kaydedilemedi: {e}")
        }
    })?;
    *st.0.lock().unwrap() = a.clone();
    apply(app, &a);
    let _ = app.emit(EVENT, &a);
    crate::theme::emit_active(app, &a.theme);
    Ok(a)
}

/// Etkin kullanıcı teması silindiğinde varsayılan `"akis"` temasına dön.
pub fn reset_theme(app: &AppHandle, st: &AppearanceState) -> Result<Appearance, String> {
    let mut a = st.0.lock().unwrap().clone();
    a.theme = "akis".into();
    set(app, st, a)
}

#[tauri::command]
pub fn set_appearance(
    app: AppHandle,
    st: State<'_, AppearanceState>,
    value: Appearance,
) -> Result<Appearance, String> {
    set(&app, &st, value)
}

/// Menü çubuğundan (P12 menüsü): `step` 0 gerçek boyut, artı / eksi bir adım büyüt / küçült.
pub fn zoom_step(app: &AppHandle, step: i32) {
    let Some(st) = app.try_state::<AppearanceState>() else {
        return;
    };
    let mut a = st.0.lock().unwrap().clone();
    a.zoom = match step {
        0 => 100,
        s => (i32::from(a.zoom) + s * i32::from(ZOOM.2)).clamp(0, i32::from(u16::MAX)) as u16,
    };
    if let Err(e) = set(app, &st, a) {
        log::warn!(target: "akis", "{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_is_clamped_and_stepped() {
        let n = |z| {
            Appearance {
                zoom: z,
                ..Default::default()
            }
            .normalize()
            .zoom
        };
        assert_eq!(n(0), 100);
        assert_eq!(n(104), 100);
        assert_eq!(n(105), 110);
        assert_eq!(n(173), 170);
        assert_eq!(n(400), 200);
    }

    #[test]
    fn font_name_is_sanitized() {
        let a = Appearance {
            font: "custom".into(),
            font_name: "  Inter\"; color: red } \u{7} ".into(),
            ..Default::default()
        }
        .normalize();
        assert_eq!(a.font, "custom");
        assert_eq!(a.font_name, "Inter color: red");
        let empty = Appearance {
            font: "custom".into(),
            font_name: " ;; ".into(),
            ..Default::default()
        }
        .normalize();
        assert_eq!(empty.font, "system");
        let unknown = Appearance {
            font: "comic".into(),
            ..Default::default()
        }
        .normalize();
        assert_eq!(unknown.font, "system");
    }

    #[test]
    fn text_is_clamped_and_old_files_load() {
        assert_eq!(
            Appearance {
                text: 300,
                ..Default::default()
            }
            .normalize()
            .text,
            TEXT.1
        );
        let a: Appearance = serde_json::from_str(r#"{"scheme":"dark","bilinmeyen":1}"#).unwrap();
        assert_eq!(a.scheme, Scheme::Dark);
        assert_eq!(a.theme, "akis");
        assert_eq!(a.zoom, 100);
        assert_eq!(a.theme(), Some(Theme::Dark));
        let bad_theme = Appearance {
            theme: "olmayan-tema-xyz".into(),
            ..Default::default()
        }
        .normalize();
        assert_eq!(bad_theme.theme, "akis");
        let builtin = Appearance {
            theme: "kagit".into(),
            ..Default::default()
        }
        .normalize();
        assert_eq!(builtin.theme, "kagit");
    }
}
