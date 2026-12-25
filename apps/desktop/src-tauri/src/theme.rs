//! Tema sistemi (O02): özgün hazır temalar, kullanıcı tema dosyaları (miras, tohum renkler,
//! renk rolleri, boyutlar, kontrol biçimleri, ikon kipi, yüksek kontrast), Base16 ve pywal içe
//! aktarma, tema paylaşma.
//!
//! - Hazır temalar başka işletim sistemlerinin ya da ürünlerin görünümünü kopyalamaz.
//! - Tüm renk değerleri sıkı biçimde doğrulanır (`#RGB`, `#RRGGBB`, `#RRGGBBAA`); ham CSS
//!   dizgeleri arayüze geçmez.
//! - Kullanıcı temaları veri klasöründe `temalar/<kimlik>.json` (`0600`) olarak saklanır.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::appearance::AppearanceState;
use crate::lang::{self, t};

pub const EVENT: &str = "akis://theme";
const DIR: &str = "temalar";
const MAX_THEME_BYTES: u64 = 256 * 1024;
const MAX_INHERIT_DEPTH: usize = 8;

/// 14 CSS renk rolü (`index.css` `--color-*`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorRoles {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub muted: Option<String>,
    pub muted_foreground: Option<String>,
    pub border: Option<String>,
    pub primary: Option<String>,
    pub primary_foreground: Option<String>,
    pub secondary: Option<String>,
    pub secondary_foreground: Option<String>,
    pub accent: Option<String>,
    pub accent_foreground: Option<String>,
    pub destructive: Option<String>,
    pub success: Option<String>,
    pub ring: Option<String>,
}

/// Tamamlanmış renk paleti (her rol dolu, doğrulanmış CSS rengi).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedPalette {
    pub background: String,
    pub foreground: String,
    pub muted: String,
    pub muted_foreground: String,
    pub border: String,
    pub primary: String,
    pub primary_foreground: String,
    pub secondary: String,
    pub secondary_foreground: String,
    pub accent: String,
    pub accent_foreground: String,
    pub destructive: String,
    pub success: String,
    pub ring: String,
}

/// Tohum renkler: yalnızca birkaç renkten WCAG uyumlu tam palet üretilir.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seeds {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub accent: Option<String>,
    pub destructive: Option<String>,
    pub success: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Comfortable,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlStyle {
    #[default]
    Soft,
    Outline,
    Solid,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconMode {
    #[default]
    Outline,
    Bold,
    Minimal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    /// Köşe yarıçapı (px, 0..=16).
    pub radius: Option<u8>,
    pub density: Option<Density>,
    /// Kenarlık kalınlığı (px, 1..=2).
    pub border_width: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedMetrics {
    pub radius: u8,
    pub density: Density,
    pub border_width: u8,
}

impl Default for ResolvedMetrics {
    fn default() -> Self {
        Self {
            radius: 8,
            density: Density::Normal,
            border_width: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub style: Option<ControlStyle>,
    /// Odak halkası genişliği (px, 2..=4).
    pub focus_ring: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedControls {
    pub style: ControlStyle,
    pub focus_ring: u8,
}

impl Default for ResolvedControls {
    fn default() -> Self {
        Self {
            style: ControlStyle::Soft,
            focus_ring: 2,
        }
    }
}

/// Kullanıcı tema dosyası (`akis_theme: 1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeFile {
    pub akis_theme: Option<u32>,
    pub id: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_en: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherits: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high_contrast: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seeds: Option<Seeds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<ColorRoles>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<ColorRoles>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Metrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controls: Option<Controls>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icons: Option<IconMode>,
}

/// Miras ve tohumlar çözülmüş, doğrudan arayüze uygulanabilir tema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedTheme {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub author: Option<String>,
    pub builtin: bool,
    pub high_contrast: bool,
    pub light: ResolvedPalette,
    pub dark: ResolvedPalette,
    pub metrics: ResolvedMetrics,
    pub controls: ResolvedControls,
    pub icons: IconMode,
}

/// Tema listesindeki özet (Genel → Görünüm kartları için).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub author: Option<String>,
    pub builtin: bool,
    pub high_contrast: bool,
    pub light_bg: String,
    pub light_primary: String,
    pub light_border: String,
    pub dark_bg: String,
    pub dark_primary: String,
    pub dark_border: String,
}

impl From<&ResolvedTheme> for ThemeSummary {
    fn from(t: &ResolvedTheme) -> Self {
        Self {
            id: t.id.clone(),
            name: t.name.clone(),
            name_en: t.name_en.clone(),
            author: t.author.clone(),
            builtin: t.builtin,
            high_contrast: t.high_contrast,
            light_bg: t.light.background.clone(),
            light_primary: t.light.primary.clone(),
            light_border: t.light.border.clone(),
            dark_bg: t.dark.background.clone(),
            dark_primary: t.dark.primary.clone(),
            dark_border: t.dark.border.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rgb(u8, u8, u8);

/// `#RGB`, `#RRGGBB` ya da `#RRGGBBAA` hex rengini çözümler; geçersizse `None`.
fn parse_hex(s: &str) -> Option<(Rgb, u8)> {
    let h = s.trim().strip_prefix('#').unwrap_or(s.trim());
    let hex = |slice: &str| u8::from_str_radix(slice, 16).ok();
    match h.len() {
        3 => {
            let r = hex(&h[0..1])? * 17;
            let g = hex(&h[1..2])? * 17;
            let b = hex(&h[2..3])? * 17;
            Some((Rgb(r, g, b), 255))
        }
        6 => Some((Rgb(hex(&h[0..2])?, hex(&h[2..4])?, hex(&h[4..6])?), 255)),
        8 => Some((
            Rgb(hex(&h[0..2])?, hex(&h[2..4])?, hex(&h[4..6])?),
            hex(&h[6..8])?,
        )),
        _ => None,
    }
}

fn fmt_color(rgb: Rgb, alpha: u8) -> String {
    if alpha == 255 {
        format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
    } else {
        format!("#{:02x}{:02x}{:02x}{alpha:02x}", rgb.0, rgb.1, rgb.2)
    }
}

fn sanitize_color(s: &str) -> Option<String> {
    let (rgb, a) = parse_hex(s)?;
    Some(fmt_color(rgb, a))
}

/// WCAG 2.2 göreli parlaklık (0.0 siyah – 1.0 beyaz).
fn luminance(c: Rgb) -> f64 {
    let lin = |u: u8| {
        let v = f64::from(u) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (l1, l2) = (luminance(a), luminance(b));
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (f64::from(x) * (1.0 - t) + f64::from(y) * t).round() as u8;
    Rgb(lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2))
}

/// Arka plan üstünde daha yüksek kontrast veren ön plan (`#ffffff` ya da `#111111`).
fn on_color(bg: Rgb) -> Rgb {
    let white = Rgb(255, 255, 255);
    let black = Rgb(17, 17, 17);
    if contrast(bg, white) >= contrast(bg, black) {
        white
    } else {
        black
    }
}

/// İstenen en düşük kontrastı sağlamıyorsa rengi hedef yöne çek.
fn ensure_contrast(fg: Rgb, bg: Rgb, min_ratio: f64) -> Rgb {
    if contrast(fg, bg) >= min_ratio {
        return fg;
    }
    let target = on_color(bg);
    for step in 1..=20 {
        let cand = mix(fg, target, f64::from(step) / 20.0);
        if contrast(cand, bg) >= min_ratio {
            return cand;
        }
    }
    target
}

/// Tohum renklerden tam 14 rollü, okunaklı bir palet üretir.
fn palette_from_seeds(
    bg: Rgb,
    fg: Rgb,
    accent: Rgb,
    destructive: Option<Rgb>,
    success: Option<Rgb>,
    high_contrast: bool,
) -> ResolvedPalette {
    let dark = luminance(bg) < 0.35;
    let fg = ensure_contrast(fg, bg, if high_contrast { 9.0 } else { 7.0 });
    let muted = if high_contrast {
        mix(bg, fg, if dark { 0.14 } else { 0.09 })
    } else {
        mix(bg, fg, if dark { 0.08 } else { 0.045 })
    };
    let muted_fg = ensure_contrast(
        mix(fg, bg, if high_contrast { 0.18 } else { 0.38 }),
        bg,
        if high_contrast { 7.0 } else { 4.5 },
    );
    let border = if high_contrast {
        mix(bg, fg, if dark { 0.65 } else { 0.55 })
    } else {
        mix(bg, fg, if dark { 0.18 } else { 0.13 })
    };
    let primary = ensure_contrast(accent, bg, if high_contrast { 6.0 } else { 3.5 });
    let primary_fg = on_color(primary);
    let secondary = mix(bg, primary, if dark { 0.18 } else { 0.09 });
    let secondary_fg = ensure_contrast(fg, secondary, if high_contrast { 7.0 } else { 4.5 });
    let dest = ensure_contrast(
        destructive.unwrap_or(if dark { Rgb(239, 95, 95) } else { Rgb(200, 44, 44) }),
        bg,
        if high_contrast { 6.0 } else { 4.2 },
    );
    let succ = ensure_contrast(
        success.unwrap_or(if dark { Rgb(68, 200, 120) } else { Rgb(26, 136, 72) }),
        bg,
        if high_contrast { 6.0 } else { 4.2 },
    );
    ResolvedPalette {
        background: fmt_color(bg, 255),
        foreground: fmt_color(fg, 255),
        muted: fmt_color(muted, 255),
        muted_foreground: fmt_color(muted_fg, 255),
        border: fmt_color(border, 255),
        primary: fmt_color(primary, 255),
        primary_foreground: fmt_color(primary_fg, 255),
        secondary: fmt_color(secondary, 255),
        secondary_foreground: fmt_color(secondary_fg, 255),
        accent: fmt_color(secondary, 255),
        accent_foreground: fmt_color(secondary_fg, 255),
        destructive: fmt_color(dest, 255),
        success: fmt_color(succ, 255),
        ring: fmt_color(primary, if high_contrast { 230 } else { 128 }),
    }
}

fn apply_roles(base: &mut ResolvedPalette, r: &ColorRoles) {
    let set = |dst: &mut String, src: &Option<String>| {
        if let Some(v) = src.as_deref().and_then(sanitize_color) {
            *dst = v;
        }
    };
    set(&mut base.background, &r.background);
    set(&mut base.foreground, &r.foreground);
    set(&mut base.muted, &r.muted);
    set(&mut base.muted_foreground, &r.muted_foreground);
    set(&mut base.border, &r.border);
    set(&mut base.primary, &r.primary);
    set(&mut base.primary_foreground, &r.primary_foreground);
    set(&mut base.secondary, &r.secondary);
    set(&mut base.secondary_foreground, &r.secondary_foreground);
    set(&mut base.accent, &r.accent);
    set(&mut base.accent_foreground, &r.accent_foreground);
    set(&mut base.destructive, &r.destructive);
    set(&mut base.success, &r.success);
    set(&mut base.ring, &r.ring);
}

/// Özgün hazır temalar (6 set; başka ürünlerin ya da işletim sistemlerinin teması taklit edilmez).
pub fn builtins() -> Vec<ResolvedTheme> {
    vec![
        ResolvedTheme {
            id: "akis".into(),
            name: "Akış".into(),
            name_en: "Akış".into(),
            author: Some("Akış".into()),
            builtin: true,
            high_contrast: false,
            light: ResolvedPalette {
                background: "#ffffff".into(),
                foreground: "#14161a".into(),
                muted: "#eff0f3".into(),
                muted_foreground: "#5b616c".into(),
                border: "#dfe2e7".into(),
                primary: "#0069d9".into(),
                primary_foreground: "#ffffff".into(),
                secondary: "#ecf1f9".into(),
                secondary_foreground: "#1f2329".into(),
                accent: "#ecf1f9".into(),
                accent_foreground: "#1f2329".into(),
                destructive: "#d0342a".into(),
                success: "#178046".into(),
                ring: "#0069d980".into(),
            },
            dark: ResolvedPalette {
                background: "#17191e".into(),
                foreground: "#f3f4f6".into(),
                muted: "#25282f".into(),
                muted_foreground: "#a2a8b3".into(),
                border: "#33373f".into(),
                primary: "#4a9dff".into(),
                primary_foreground: "#06162b".into(),
                secondary: "#232b3a".into(),
                secondary_foreground: "#eaecf0".into(),
                accent: "#232b3a".into(),
                accent_foreground: "#eaecf0".into(),
                destructive: "#ff6a60".into(),
                success: "#3ccb80".into(),
                ring: "#4a9dff80".into(),
            },
            metrics: ResolvedMetrics {
                radius: 12,
                ..ResolvedMetrics::default()
            },
            controls: ResolvedControls::default(),
            icons: IconMode::Outline,
        },
        ResolvedTheme {
            id: "murekkep".into(),
            name: "Mürekkep".into(),
            name_en: "Midnight Ink".into(),
            author: Some("Akış".into()),
            builtin: true,
            high_contrast: false,
            light: palette_from_seeds(
                Rgb(243, 246, 250),
                Rgb(21, 31, 46),
                Rgb(14, 116, 144),
                Some(Rgb(196, 48, 66)),
                Some(Rgb(16, 128, 92)),
                false,
            ),
            dark: palette_from_seeds(
                Rgb(13, 19, 31),
                Rgb(229, 238, 248),
                Rgb(56, 189, 218),
                Some(Rgb(244, 104, 114)),
                Some(Rgb(66, 206, 152)),
                false,
            ),
            metrics: ResolvedMetrics {
                radius: 8,
                density: Density::Normal,
                border_width: 1,
            },
            controls: ResolvedControls::default(),
            icons: IconMode::Outline,
        },
        ResolvedTheme {
            id: "kagit".into(),
            name: "Kâğıt".into(),
            name_en: "Warm Paper".into(),
            author: Some("Akış".into()),
            builtin: true,
            high_contrast: false,
            light: palette_from_seeds(
                Rgb(249, 245, 238),
                Rgb(42, 34, 28),
                Rgb(180, 83, 32),
                Some(Rgb(186, 46, 38)),
                Some(Rgb(46, 125, 68)),
                false,
            ),
            dark: palette_from_seeds(
                Rgb(26, 22, 19),
                Rgb(241, 234, 224),
                Rgb(228, 134, 72),
                Some(Rgb(236, 98, 86)),
                Some(Rgb(96, 192, 118)),
                false,
            ),
            metrics: ResolvedMetrics {
                radius: 6,
                density: Density::Normal,
                border_width: 1,
            },
            controls: ResolvedControls {
                style: ControlStyle::Outline,
                focus_ring: 2,
            },
            icons: IconMode::Outline,
        },
        ResolvedTheme {
            id: "cam".into(),
            name: "Çam".into(),
            name_en: "Pine".into(),
            author: Some("Akış".into()),
            builtin: true,
            high_contrast: false,
            light: palette_from_seeds(
                Rgb(243, 247, 244),
                Rgb(22, 38, 30),
                Rgb(21, 128, 84),
                Some(Rgb(192, 52, 48)),
                Some(Rgb(21, 128, 84)),
                false,
            ),
            dark: palette_from_seeds(
                Rgb(14, 23, 19),
                Rgb(229, 240, 233),
                Rgb(66, 200, 138),
                Some(Rgb(242, 102, 96)),
                Some(Rgb(66, 200, 138)),
                false,
            ),
            metrics: ResolvedMetrics {
                radius: 10,
                density: Density::Normal,
                border_width: 1,
            },
            controls: ResolvedControls::default(),
            icons: IconMode::Outline,
        },
        ResolvedTheme {
            id: "mercan".into(),
            name: "Mercan".into(),
            name_en: "Coral".into(),
            author: Some("Akış".into()),
            builtin: true,
            high_contrast: false,
            light: palette_from_seeds(
                Rgb(252, 249, 249),
                Rgb(34, 24, 28),
                Rgb(204, 58, 88),
                Some(Rgb(192, 38, 48)),
                Some(Rgb(24, 134, 82)),
                false,
            ),
            dark: palette_from_seeds(
                Rgb(23, 17, 20),
                Rgb(246, 236, 239),
                Rgb(244, 114, 140),
                Some(Rgb(248, 102, 102)),
                Some(Rgb(72, 204, 132)),
                false,
            ),
            metrics: ResolvedMetrics {
                radius: 11,
                density: Density::Normal,
                border_width: 1,
            },
            controls: ResolvedControls {
                style: ControlStyle::Solid,
                focus_ring: 2,
            },
            icons: IconMode::Outline,
        },
        ResolvedTheme {
            id: "kontrast".into(),
            name: "Yüksek kontrast".into(),
            name_en: "High contrast".into(),
            author: Some("Akış".into()),
            builtin: true,
            high_contrast: true,
            light: palette_from_seeds(
                Rgb(255, 255, 255),
                Rgb(0, 0, 0),
                Rgb(0, 64, 196),
                Some(Rgb(170, 0, 0)),
                Some(Rgb(0, 104, 42)),
                true,
            ),
            dark: palette_from_seeds(
                Rgb(0, 0, 0),
                Rgb(255, 255, 255),
                Rgb(112, 182, 255),
                Some(Rgb(255, 118, 118)),
                Some(Rgb(102, 238, 148)),
                true,
            ),
            metrics: ResolvedMetrics {
                radius: 4,
                density: Density::Normal,
                border_width: 2,
            },
            controls: ResolvedControls {
                style: ControlStyle::Outline,
                focus_ring: 3,
            },
            icons: IconMode::Bold,
        },
    ]
}

/// Tema kimliğini güvenli dosya adına çevirir (`[a-z0-9-_]`, 1..=48).
pub fn slug(raw: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in raw.trim().chars() {
        let mapped = match ch {
            'ç' | 'Ç' => 'c',
            'ğ' | 'Ğ' => 'g',
            'ı' | 'İ' | 'I' => 'i',
            'ö' | 'Ö' => 'o',
            'ş' | 'Ş' => 's',
            'ü' | 'Ü' => 'u',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            '-' | '_' => ch,
            _ => {
                if !out.is_empty() && !dash {
                    out.push('-');
                    dash = true;
                }
                continue;
            }
        };
        if out.len() >= 48 {
            break;
        }
        out.push(mapped);
        dash = mapped == '-' || mapped == '_';
    }
    let trimmed = out.trim_matches(['-', '_']).to_string();
    if trimmed.is_empty() {
        "ozel-tema".into()
    } else {
        trimmed
    }
}

fn dir() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(DIR))
}

fn load_user_files_from(dir: &Path) -> HashMap<String, ThemeFile> {
    let mut out = HashMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        if meta.len() > MAX_THEME_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        let Ok(mut tf) = serde_json::from_slice::<ThemeFile>(&bytes) else {
            continue;
        };
        if tf.akis_theme.is_some_and(|v| v > 1) {
            continue;
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .map(slug)
            .unwrap_or_else(|| slug(&tf.name));
        if is_builtin_id(&stem) {
            continue;
        }
        tf.id = Some(stem.clone());
        out.insert(stem, tf);
    }
    out
}

fn is_builtin_id(id: &str) -> bool {
    builtins().iter().any(|b| b.id == id)
}

fn resolve_one(
    id: &str,
    builtin_map: &HashMap<String, ResolvedTheme>,
    users: &HashMap<String, ThemeFile>,
    visited: &mut HashSet<String>,
) -> ResolvedTheme {
    if let Some(b) = builtin_map.get(id) {
        return b.clone();
    }
    if visited.len() >= MAX_INHERIT_DEPTH || !visited.insert(id.to_string()) {
        return builtin_map["akis"].clone();
    }
    let Some(tf) = users.get(id) else {
        return builtin_map["akis"].clone();
    };
    let parent_id = tf.inherits.as_deref().unwrap_or("akis");
    let mut base = resolve_one(parent_id, builtin_map, users, visited);
    base.id = id.to_string();
    base.builtin = false;
    if !tf.name.trim().is_empty() {
        base.name = tf.name.trim().chars().take(64).collect();
        base.name_en = tf
            .name_en
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&base.name)
            .chars()
            .take(64)
            .collect();
    }
    if let Some(a) = tf.author.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        base.author = Some(a.chars().take(64).collect());
    }
    if let Some(hc) = tf.high_contrast {
        base.high_contrast = hc;
    }
    if let Some(seeds) = &tf.seeds {
        apply_seeds(&mut base, seeds);
    }
    if let Some(light) = &tf.light {
        apply_roles(&mut base.light, light);
    }
    if let Some(dark) = &tf.dark {
        apply_roles(&mut base.dark, dark);
    }
    if let Some(m) = tf.metrics {
        if let Some(r) = m.radius {
            base.metrics.radius = r.min(16);
        }
        if let Some(d) = m.density {
            base.metrics.density = d;
        }
        if let Some(bw) = m.border_width {
            base.metrics.border_width = bw.clamp(1, 2);
        }
    }
    if let Some(c) = tf.controls {
        if let Some(st) = c.style {
            base.controls.style = st;
        }
        if let Some(fr) = c.focus_ring {
            base.controls.focus_ring = fr.clamp(2, 4);
        }
    }
    if let Some(ic) = tf.icons {
        base.icons = ic;
    }
    if base.high_contrast {
        base.metrics.border_width = base.metrics.border_width.max(2);
        base.controls.focus_ring = base.controls.focus_ring.max(3);
    }
    base
}

fn apply_seeds(base: &mut ResolvedTheme, seeds: &Seeds) {
    let bg = seeds.background.as_deref().and_then(parse_hex).map(|x| x.0);
    let fg = seeds.foreground.as_deref().and_then(parse_hex).map(|x| x.0);
    let accent = seeds.accent.as_deref().and_then(parse_hex).map(|x| x.0);
    let dest = seeds.destructive.as_deref().and_then(parse_hex).map(|x| x.0);
    let succ = seeds.success.as_deref().and_then(parse_hex).map(|x| x.0);

    let hc = base.high_contrast;
    if let Some(bg_rgb) = bg {
        let dark_seed = luminance(bg_rgb) < 0.35;
        let fg_rgb = fg.unwrap_or_else(|| on_color(bg_rgb));
        let acc_rgb = accent.unwrap_or(if dark_seed {
            Rgb(76, 141, 255)
        } else {
            Rgb(37, 99, 235)
        });
        let built = palette_from_seeds(bg_rgb, fg_rgb, acc_rgb, dest, succ, hc);
        // Tohum arka planı koyuysa koyu kipi, açıksa açık kipi ondan üret; karşıt kipi aynı
        // vurgu rengiyle dengeli bir nötr yüzeyden türet.
        if dark_seed {
            base.dark = built;
            base.light = palette_from_seeds(
                Rgb(249, 249, 250),
                Rgb(23, 23, 26),
                acc_rgb,
                dest,
                succ,
                hc,
            );
        } else {
            base.light = built;
            base.dark = palette_from_seeds(
                Rgb(18, 18, 22),
                Rgb(240, 240, 244),
                acc_rgb,
                dest,
                succ,
                hc,
            );
        }
    } else if let Some(acc_rgb) = accent {
        // Yalnızca vurgu rengi tohumlandıysa hem açık hem koyu kipe uygula.
        let l_bg = parse_hex(&base.light.background)
            .map(|x| x.0)
            .unwrap_or(Rgb(250, 250, 250));
        let l_fg = parse_hex(&base.light.foreground)
            .map(|x| x.0)
            .unwrap_or(Rgb(23, 23, 23));
        base.light = palette_from_seeds(l_bg, l_fg, acc_rgb, dest, succ, hc);
        let d_bg = parse_hex(&base.dark.background)
            .map(|x| x.0)
            .unwrap_or(Rgb(18, 18, 20));
        let d_fg = parse_hex(&base.dark.foreground)
            .map(|x| x.0)
            .unwrap_or(Rgb(240, 240, 242));
        base.dark = palette_from_seeds(d_bg, d_fg, acc_rgb, dest, succ, hc);
    }
}

fn all_resolved_in(user_dir: Option<&Path>) -> Vec<ResolvedTheme> {
    let mut list = builtins();
    let bmap: HashMap<String, ResolvedTheme> =
        list.iter().map(|t| (t.id.clone(), t.clone())).collect();
    if let Some(d) = user_dir {
        let users = load_user_files_from(d);
        let mut keys: Vec<String> = users.keys().cloned().collect();
        keys.sort();
        for k in keys {
            let mut visited = HashSet::new();
            list.push(resolve_one(&k, &bmap, &users, &mut visited));
        }
    }
    list
}

/// Geçerli temanın çözülmüş halini döndürür (bilinmiyorsa `"akis"`).
pub fn resolve_by_id(id: &str) -> ResolvedTheme {
    let d = dir();
    let list = all_resolved_in(d.as_deref());
    list.iter()
        .find(|t| t.id == id)
        .cloned()
        .unwrap_or_else(|| list.into_iter().next().unwrap())
}

/// Verilen kimlik geçerli bir hazır ya da kullanıcı teması mı?
pub fn exists(id: &str) -> bool {
    if is_builtin_id(id) {
        return true;
    }
    let Some(d) = dir() else {
        return false;
    };
    load_user_files_from(&d).contains_key(id)
}

/// Akış JSON, Base16 YAML/JSON ya da pywal `colors.json` metnini `ThemeFile`'a çevirir.
pub fn parse_import(text: &str, en: bool) -> Result<ThemeFile, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(t(en, "Tema metni boş.", "Theme text is empty.").into());
    }
    // 1) JSON denemesi: Akış teması, pywal colors.json ya da Base16 JSON.
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(obj) = val.as_object()
    {
        if obj.contains_key("special") && obj.contains_key("colors") {
            return parse_pywal(obj, en);
        }
        if obj.contains_key("base00") && obj.contains_key("base05") {
            return parse_base16_map(
                &obj.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect(),
                en,
            );
        }
        if obj.get("akis_theme").is_some()
            || obj.contains_key("seeds")
            || obj.contains_key("light")
            || obj.contains_key("dark")
            || obj.contains_key("inherits")
        {
            let tf: ThemeFile = serde_json::from_value(val).map_err(|e| {
                if en {
                    format!("Invalid Akış theme JSON: {e}")
                } else {
                    format!("Geçersiz Akış tema dosyası: {e}")
                }
            })?;
            if tf.akis_theme.is_some_and(|v| v > 1) {
                return Err(t(
                    en,
                    "Bu tema dosyası Akış'ın daha yeni bir sürümü için yazılmış.",
                    "This theme file was written for a newer version of Akış.",
                )
                .into());
            }
            if tf.name.trim().is_empty() {
                return Err(t(en, "Tema adı eksik.", "Theme name is missing.").into());
            }
            return Ok(tf);
        }
    }
    // 2) Base16 YAML (yalın anahtar: değer satırları).
    let yaml_map = parse_simple_yaml(trimmed);
    if yaml_map.contains_key("base00") && yaml_map.contains_key("base05") {
        return parse_base16_map(&yaml_map, en);
    }
    Err(t(
        en,
        "Desteklenen bir tema biçimi tanınamadı (Akış JSON, Base16 YAML/JSON ya da pywal colors.json olmalı).",
        "Unrecognized theme format (expected Akış JSON, Base16 YAML/JSON, or pywal colors.json).",
    )
    .into())
}

fn parse_simple_yaml(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().trim_matches(['"', '\'']).to_string();
        // Satır içi yorumu (` # ...`) at ama `"#1d1f21"` tırnak içindeki `#`'i koru.
        let raw = v.trim();
        let val = if let Some(rest) = raw.strip_prefix('"') {
            rest.split('"').next().unwrap_or("").to_string()
        } else if let Some(rest) = raw.strip_prefix('\'') {
            rest.split('\'').next().unwrap_or("").to_string()
        } else {
            raw.split(" #").next().unwrap_or(raw).trim().to_string()
        };
        if !key.is_empty() && !val.is_empty() {
            map.insert(key, val);
        }
    }
    map
}

fn parse_base16_map(map: &HashMap<String, String>, en: bool) -> Result<ThemeFile, String> {
    let hex = |k: &str| map.get(k).and_then(|v| sanitize_color(v));
    let bg = hex("base00").ok_or_else(|| {
        t(
            en,
            "Base16 temasında base00 rengi geçersiz.",
            "Invalid base00 color in Base16 theme.",
        )
    })?;
    let fg = hex("base05").ok_or_else(|| {
        t(
            en,
            "Base16 temasında base05 rengi geçersiz.",
            "Invalid base05 color in Base16 theme.",
        )
    })?;
    let accent = hex("base0D")
        .or_else(|| hex("base0d"))
        .or_else(|| hex("base0C"))
        .or_else(|| hex("base0c"))
        .unwrap_or_else(|| "#2563eb".into());
    let destructive = hex("base08");
    let success = hex("base0B").or_else(|| hex("base0b"));
    let muted = hex("base01");
    let border = hex("base02");
    let muted_fg = hex("base04").or_else(|| hex("base03"));
    let dark = parse_hex(&bg).is_some_and(|(rgb, _)| luminance(rgb) < 0.35);

    let overrides = ColorRoles {
        muted,
        border,
        muted_foreground: muted_fg,
        ..Default::default()
    };
    let name = map
        .get("scheme")
        .or_else(|| map.get("name"))
        .cloned()
        .unwrap_or_else(|| "Base16".into());
    let author = map.get("author").cloned();

    Ok(ThemeFile {
        akis_theme: Some(1),
        id: Some(slug(&name)),
        name,
        name_en: None,
        author,
        inherits: Some("akis".into()),
        high_contrast: Some(false),
        seeds: Some(Seeds {
            background: Some(bg),
            foreground: Some(fg),
            accent: Some(accent),
            destructive,
            success,
        }),
        light: (!dark).then_some(overrides.clone()),
        dark: dark.then_some(overrides),
        metrics: None,
        controls: None,
        icons: None,
    })
}

fn parse_pywal(
    obj: &serde_json::Map<String, serde_json::Value>,
    en: bool,
) -> Result<ThemeFile, String> {
    let special = obj
        .get("special")
        .and_then(|v| v.as_object())
        .ok_or_else(|| t(en, "pywal special alanı eksik.", "Missing pywal special field."))?;
    let colors = obj
        .get("colors")
        .and_then(|v| v.as_object())
        .ok_or_else(|| t(en, "pywal colors alanı eksik.", "Missing pywal colors field."))?;
    let get = |m: &serde_json::Map<String, serde_json::Value>, k: &str| {
        m.get(k).and_then(|v| v.as_str()).and_then(sanitize_color)
    };
    let bg = get(special, "background").ok_or_else(|| {
        t(
            en,
            "pywal arka plan rengi geçersiz.",
            "Invalid pywal background color.",
        )
    })?;
    let fg = get(special, "foreground").ok_or_else(|| {
        t(
            en,
            "pywal ön plan rengi geçersiz.",
            "Invalid pywal foreground color.",
        )
    })?;
    let accent = get(colors, "color4")
        .or_else(|| get(colors, "color6"))
        .or_else(|| get(colors, "color5"))
        .or_else(|| get(special, "cursor"))
        .unwrap_or_else(|| "#2563eb".into());
    let destructive = get(colors, "color1");
    let success = get(colors, "color2");
    let name = obj
        .get("wallpaper")
        .and_then(|v| v.as_str())
        .and_then(|p| Path::new(p).file_stem()?.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("pywal · {s}"))
        .unwrap_or_else(|| "pywal".into());

    Ok(ThemeFile {
        akis_theme: Some(1),
        id: Some(slug(&name)),
        name,
        name_en: None,
        author: Some("pywal".into()),
        inherits: Some("akis".into()),
        high_contrast: Some(false),
        seeds: Some(Seeds {
            background: Some(bg),
            foreground: Some(fg),
            accent: Some(accent),
            destructive,
            success,
        }),
        light: None,
        dark: None,
        metrics: None,
        controls: None,
        icons: None,
    })
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn save_user_theme(mut tf: ThemeFile, en: bool) -> Result<ResolvedTheme, String> {
    let d = dir().ok_or_else(|| {
        t(
            en,
            "Veri klasörü bulunamadı.",
            "Data folder not found.",
        )
        .to_string()
    })?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut id = slug(tf.id.as_deref().unwrap_or(&tf.name));
    if is_builtin_id(&id) {
        id = format!("{id}-ozel");
    }
    tf.akis_theme = Some(1);
    tf.id = Some(id.clone());
    let path = d.join(format!("{id}.json"));
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&tf).map_err(|e| e.to_string())?;
    write_private(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(resolve_by_id(&id))
}

fn export_json_for(id: &str) -> Result<String, String> {
    if let Some(d) = dir() {
        let users = load_user_files_from(&d);
        if let Some(mut tf) = users.get(id).cloned() {
            tf.akis_theme = Some(1);
            return serde_json::to_string_pretty(&tf).map_err(|e| e.to_string());
        }
    }
    let r = resolve_by_id(id);
    let to_roles = |p: &ResolvedPalette| ColorRoles {
        background: Some(p.background.clone()),
        foreground: Some(p.foreground.clone()),
        muted: Some(p.muted.clone()),
        muted_foreground: Some(p.muted_foreground.clone()),
        border: Some(p.border.clone()),
        primary: Some(p.primary.clone()),
        primary_foreground: Some(p.primary_foreground.clone()),
        secondary: Some(p.secondary.clone()),
        secondary_foreground: Some(p.secondary_foreground.clone()),
        accent: Some(p.accent.clone()),
        accent_foreground: Some(p.accent_foreground.clone()),
        destructive: Some(p.destructive.clone()),
        success: Some(p.success.clone()),
        ring: Some(p.ring.clone()),
    };
    let tf = ThemeFile {
        akis_theme: Some(1),
        id: Some(r.id.clone()),
        name: r.name,
        name_en: Some(r.name_en),
        author: r.author,
        inherits: None,
        high_contrast: Some(r.high_contrast),
        seeds: None,
        light: Some(to_roles(&r.light)),
        dark: Some(to_roles(&r.dark)),
        metrics: Some(Metrics {
            radius: Some(r.metrics.radius),
            density: Some(r.metrics.density),
            border_width: Some(r.metrics.border_width),
        }),
        controls: Some(Controls {
            style: Some(r.controls.style),
            focus_ring: Some(r.controls.focus_ring),
        }),
        icons: Some(r.icons),
    };
    serde_json::to_string_pretty(&tf).map_err(|e| e.to_string())
}

pub fn emit_active(app: &AppHandle, id: &str) {
    let resolved = resolve_by_id(id);
    let _ = app.emit(EVENT, &resolved);
}

#[tauri::command]
pub fn themes_list() -> Vec<ThemeSummary> {
    let d = dir();
    all_resolved_in(d.as_deref())
        .iter()
        .map(ThemeSummary::from)
        .collect()
}

#[tauri::command]
pub fn theme_active(st: State<'_, AppearanceState>) -> ResolvedTheme {
    let id = st.current_theme();
    resolve_by_id(&id)
}

#[tauri::command]
pub async fn theme_import_file(app: AppHandle) -> Result<Option<ThemeSummary>, String> {
    let en = lang::is_en(&app);
    let picked = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "Tema içe aktar (Akış, Base16, pywal)",
            "Import theme (Akış, Base16, pywal)",
        ))
        .add_filter(t(en, "Tema", "Theme"), &["json", "yaml", "yml"])
        .blocking_pick_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let len = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if len > MAX_THEME_BYTES {
        return Err(t(
            en,
            "Tema dosyası çok büyük (en fazla 256 KB).",
            "Theme file is too large (maximum 256 KB).",
        )
        .into());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| {
        t(
            en,
            "Tema dosyası okunamadı (UTF-8 metin olmalı).",
            "Could not read theme file (must be UTF-8 text).",
        )
        .to_string()
    })?;
    let tf = parse_import(&text, en)?;
    let resolved = save_user_theme(tf, en)?;
    Ok(Some(ThemeSummary::from(&resolved)))
}

#[tauri::command]
pub fn theme_import_clipboard(app: AppHandle) -> Result<ThemeSummary, String> {
    let en = lang::is_en(&app);
    let text = arboard::Clipboard::new()
        .and_then(|mut c| c.get_text())
        .map_err(|_| t(en, "Panoda metin yok.", "No text on the clipboard.").to_string())?;
    let tf = parse_import(&text, en)?;
    let resolved = save_user_theme(tf, en)?;
    Ok(ThemeSummary::from(&resolved))
}

#[tauri::command]
pub async fn theme_export_file(app: AppHandle, id: String) -> Result<Option<PathBuf>, String> {
    let en = lang::is_en(&app);
    let json = export_json_for(&id)?;
    let file_name = format!("{}.akis-theme.json", slug(&id));
    let picked = app
        .dialog()
        .file()
        .set_title(t(en, "Temayı dosyaya aktar", "Export theme to file"))
        .set_file_name(&file_name)
        .add_filter(t(en, "Akış teması", "Akış theme"), &["json"])
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(Some(path))
}

#[tauri::command]
pub fn theme_copy(app: AppHandle, id: String) -> Result<(), String> {
    let en = lang::is_en(&app);
    let json = export_json_for(&id)?;
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(json))
        .map_err(|e| {
            if en {
                format!("Could not copy to clipboard: {e}")
            } else {
                format!("Panoya yazılamadı: {e}")
            }
        })
}

#[tauri::command]
pub fn theme_delete(
    app: AppHandle,
    st: State<'_, AppearanceState>,
    id: String,
) -> Result<(), String> {
    let en = lang::is_en(&app);
    if is_builtin_id(&id) {
        return Err(t(
            en,
            "Yerleşik temalar silinemez.",
            "Built-in themes cannot be deleted.",
        )
        .into());
    }
    let clean = slug(&id);
    if let Some(d) = dir() {
        let p = d.join(format!("{clean}.json"));
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| e.to_string())?;
        }
    }
    if st.current_theme() == clean {
        let _ = crate::appearance::reset_theme(&app, &st);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_have_unique_ids_and_wcag_contrast() {
        let list = builtins();
        assert!(list.len() >= 6);
        let ids: HashSet<_> = list.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids.len(), list.len());
        for theme in &list {
            for pal in [&theme.light, &theme.dark] {
                let bg = parse_hex(&pal.background).unwrap().0;
                let fg = parse_hex(&pal.foreground).unwrap().0;
                let mfg = parse_hex(&pal.muted_foreground).unwrap().0;
                let min_fg = if theme.high_contrast { 9.0 } else { 7.0 };
                let min_muted = if theme.high_contrast { 7.0 } else { 4.5 };
                assert!(
                    contrast(fg, bg) >= min_fg,
                    "{} fg contrast {:.2}",
                    theme.id,
                    contrast(fg, bg)
                );
                assert!(
                    contrast(mfg, bg) >= min_muted,
                    "{} muted_fg contrast {:.2}",
                    theme.id,
                    contrast(mfg, bg)
                );
            }
        }
    }

    #[test]
    fn inheritance_overrides_and_blocks_cycles() {
        let bmap: HashMap<String, ResolvedTheme> = builtins()
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect();
        let mut users = HashMap::new();
        users.insert(
            "child".into(),
            ThemeFile {
                name: "Alt Tema".into(),
                inherits: Some("kagit".into()),
                metrics: Some(Metrics {
                    radius: Some(14),
                    ..Default::default()
                }),
                light: Some(ColorRoles {
                    primary: Some("#112233".into()),
                    // Geçersiz CSS enjeksiyonu sessizce yok sayılmalı.
                    background: Some("red; background: url(evil)".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let r = resolve_one("child", &bmap, &users, &mut HashSet::new());
        assert_eq!(r.light.primary, "#112233");
        assert_eq!(r.light.background, bmap["kagit"].light.background);
        assert_eq!(r.metrics.radius, 14);

        // Döngüsel miras güvenle varsayılana düşer.
        users.insert(
            "loop-a".into(),
            ThemeFile {
                name: "A".into(),
                inherits: Some("loop-b".into()),
                ..Default::default()
            },
        );
        users.insert(
            "loop-b".into(),
            ThemeFile {
                name: "B".into(),
                inherits: Some("loop-a".into()),
                ..Default::default()
            },
        );
        let looped = resolve_one("loop-a", &bmap, &users, &mut HashSet::new());
        assert_eq!(looped.light.background, bmap["akis"].light.background);
    }

    #[test]
    fn imports_base16_yaml_and_pywal_json() {
        let base16 = r#"
scheme: "Kuzey Gece"
author: "Deneme"
base00: "1a1b26"
base01: "24283b"
base02: "414868"
base04: "a9b1d6"
base05: "c0caf5"
base08: "f7768e"
base0B: "9ece6a"
base0D: "7aa2f7"
"#;
        let tf = parse_import(base16, false).unwrap();
        assert_eq!(tf.name, "Kuzey Gece");
        assert_eq!(tf.id.as_deref(), Some("kuzey-gece"));
        assert!(tf.seeds.as_ref().unwrap().accent.as_deref() == Some("#7aa2f7"));

        let pywal = r##"{
            "wallpaper": "/home/user/daglar.jpg",
            "special": { "background": "#101418", "foreground": "#e6edf3" },
            "colors": { "color1": "#e06c75", "color2": "#98c379", "color4": "#61afef" }
        }"##;
        let tf2 = parse_import(pywal, true).unwrap();
        assert_eq!(tf2.name, "pywal · daglar");
        assert_eq!(
            tf2.seeds.as_ref().unwrap().background.as_deref(),
            Some("#101418")
        );
        assert_eq!(
            tf2.seeds.as_ref().unwrap().accent.as_deref(),
            Some("#61afef")
        );
    }

    #[test]
    fn rejects_newer_version_and_garbage() {
        assert!(parse_import(r#"{"akis_theme": 99, "name": "Yeni"}"#, false).is_err());
        assert!(parse_import("rastgele metin", true).is_err());
    }
}
