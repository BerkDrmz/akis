//! Tarayıcı entegrasyonu (M3: L01, L02, L04, L09, L12, L13, §2.18, §10).
//!
//! - Hiçbir açılışta hiçbir tarayıcıya sorulmadan manifest yazılmaz (§2 satır 18).
//! - Kullanıcı Ayarlar → Tarayıcılar ekranından her tarayıcı için tek tıkla kurar ya da
//!   kaldırır; tam olarak hangi dosyanın yazıldığı gösterilir.
//! - Ayarlar veri klasöründe `tarayici.json` (`0600`) olarak saklanır ve IPC üzerinden
//!   uzantıyla paylaşılır.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter as _, Manager as _, State};

use crate::lang::{self, t};

pub const HOST_NAME: &str = "local.akis.downloads";
pub const GECKO_ID: &str = "akis@local.akis.downloads";
/// Akış'la gelen uzantının kimliği; kullanıcı özel kimlik ekleyebilir.
pub const DEFAULT_CHROMIUM_IDS: &[&str] = &[crate::extension::CHROMIUM_ID];
const CONFIG_FILE: &str = "tarayici.json";
pub const CONFIG_EVENT: &str = "akis://browsers-changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserFamily {
    Chromium,
    Firefox,
    Safari,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoBtnSize {
    Small,
    Medium,
    Large,
    Auto,
}

/// Tarayıcı yakalama ve uzantı ayarları (`tarayici.json`, `0600`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserConfig {
    /// Gelişmiş tarayıcı yakalaması açık mı (L02).
    pub enabled: bool,
    /// Yakalaması duraklatılmış tarayıcı kimlikleri (L05).
    pub paused_browsers: Vec<String>,
    /// Yakalanacak dosya uzantıları (küçük harf, noktasız; L02).
    pub extensions: Vec<String>,
    /// En küçük yakalama boyutu (KB; 0 = sınır yok, L02).
    pub min_size_kb: u64,
    /// Hariç tutulan siteler ve adres kalıpları (alt alan adları dahil; L02).
    pub excluded_sites: Vec<String>,
    /// Tarayıcının açacağı dosyaları (PDF, ses, video) yakala (L04).
    pub capture_inline: bool,
    /// Tarayıcının isteğindeki proxy'yi kullan (D02).
    pub use_browser_proxy: bool,
    /// Video üzerindeki indirme düğmesi boyutu (L09).
    pub video_button_size: VideoBtnSize,
    /// Tam ekranda video indirme düğmesini gizle (L09).
    pub hide_video_fullscreen: bool,
    /// Video düğmesi site istisnaları (joker karakterli, dışa/içe aktarılabilir; L09).
    pub video_site_rules: Vec<String>,
    /// Geliştirici / yan yükleme için ek Chromium uzantı kimlikleri (§10 köken doğrulaması).
    pub extra_chromium_ids: Vec<String>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            paused_browsers: Vec::new(),
            extensions: [
                "zip",
                "zipx",
                "rar",
                "7z",
                "tar",
                "gz",
                "tgz",
                "xz",
                "txz",
                "bz2",
                "tbz2",
                "zst",
                "iso",
                "img",
                "dmg",
                "pkg",
                "exe",
                "msi",
                "msix",
                "deb",
                "rpm",
                "appimage",
                "apk",
                "jar",
                "bin",
                "torrent",
                "pdf",
                "epub",
                "mobi",
                "azw3",
                "doc",
                "docx",
                "xls",
                "xlsx",
                "ppt",
                "pptx",
                "odt",
                "ods",
                "odp",
                "psd",
                "mp3",
                "flac",
                "wav",
                "m4a",
                "aac",
                "ogg",
                "opus",
                "mp4",
                "m4v",
                "mkv",
                "webm",
                "mov",
                "avi",
                "wmv",
                "flv",
                "safetensors",
                "gguf",
                "onnx",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            min_size_kb: 0,
            excluded_sites: Vec::new(),
            capture_inline: false,
            use_browser_proxy: true,
            video_button_size: VideoBtnSize::Auto,
            hide_video_fullscreen: true,
            video_site_rules: Vec::new(),
            extra_chromium_ids: Vec::new(),
        }
    }
}

impl BrowserConfig {
    pub fn normalize(mut self) -> Self {
        self.extensions = self
            .extensions
            .into_iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e.len() <= 24)
            .collect();
        self.extensions.sort();
        self.extensions.dedup();
        self.excluded_sites = self
            .excluded_sites
            .into_iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .collect();
        self.excluded_sites.sort();
        self.excluded_sites.dedup();
        self.paused_browsers.sort();
        self.paused_browsers.dedup();
        self.extra_chromium_ids = self
            .extra_chromium_ids
            .into_iter()
            .map(|id| id.trim().to_ascii_lowercase())
            .filter(|id| is_valid_chromium_id(id))
            .collect();
        self.extra_chromium_ids.sort();
        self.extra_chromium_ids.dedup();
        self
    }

    /// Native messaging manifestine ve köken denetimine girecek tüm izinli Chromium kökenleri.
    pub fn allowed_chromium_origins(&self) -> Vec<String> {
        let mut ids: Vec<String> = DEFAULT_CHROMIUM_IDS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        for extra in &self.extra_chromium_ids {
            if !ids.contains(extra) {
                ids.push(extra.clone());
            }
        }
        ids.into_iter()
            .map(|id| format!("chrome-extension://{id}/"))
            .collect()
    }
}

/// Chromium uzantı kimliği: 32 küçük harf a-p (veya geliştirme/test için 16-64 ASCII alfasayısal).
pub fn is_valid_chromium_id(id: &str) -> bool {
    (16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub struct BrowserState(Mutex<BrowserConfig>);

impl BrowserState {
    pub fn get(&self) -> BrowserConfig {
        self.0.lock().unwrap().clone()
    }

    pub fn update(&self, cfg: BrowserConfig) -> Result<BrowserConfig, String> {
        let clean = cfg.normalize();
        save_config(&clean)?;
        *self.0.lock().unwrap() = clean.clone();
        Ok(clean)
    }
}

fn config_file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(CONFIG_FILE))
}

fn write_private(path: &Path, bytes: &[u8], executable: bool) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(if executable { 0o700 } else { 0o600 });
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(
            path,
            std::fs::Permissions::from_mode(if executable { 0o700 } else { 0o600 }),
        );
    }
    Ok(())
}

pub fn load_config() -> BrowserConfig {
    config_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<BrowserConfig>(&b).ok())
        .unwrap_or_default()
        .normalize()
}

fn save_config(cfg: &BrowserConfig) -> Result<(), String> {
    let Some(f) = config_file() else {
        return Ok(());
    };
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = f.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    write_private(&tmp, &bytes, false).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

pub fn restore(app: &AppHandle) {
    app.manage(BrowserState(Mutex::new(load_config())));
    crate::extension::refresh_unpacked();
}

/// Desteklenen tarayıcı tanımı (L01).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
struct Spec {
    id: &'static str,
    name: &'static str,
    family: BrowserFamily,
    /// macOS `~/Library/Application Support/<dir>/NativeMessagingHosts` (Firefox için `Mozilla/...`).
    mac_host_dir: &'static str,
    /// Linux `$HOME/<dir>/NativeMessagingHosts`.
    linux_host_dir: &'static str,
    /// Windows registry key (HKCU altında) ya da manifest klasör adı.
    win_reg_subkey: &'static str,
    /// Kurulu mu denetimi (macOS `.app` adları).
    mac_apps: &'static [&'static str],
    /// Kurulu mu denetimi (Linux ikili adları).
    linux_bins: &'static [&'static str],
    /// Kurulu mu denetimi (Windows göreli exe yolları).
    win_exes: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    Spec {
        id: "chrome",
        name: "Google Chrome",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Google/Chrome/NativeMessagingHosts",
        linux_host_dir: ".config/google-chrome/NativeMessagingHosts",
        win_reg_subkey: r"Software\Google\Chrome\NativeMessagingHosts",
        mac_apps: &["Google Chrome"],
        linux_bins: &["google-chrome", "google-chrome-stable"],
        win_exes: &[r"Google\Chrome\Application\chrome.exe"],
    },
    Spec {
        id: "edge",
        name: "Microsoft Edge",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Microsoft Edge/NativeMessagingHosts",
        linux_host_dir: ".config/microsoft-edge/NativeMessagingHosts",
        win_reg_subkey: r"Software\Microsoft\Edge\NativeMessagingHosts",
        mac_apps: &["Microsoft Edge"],
        linux_bins: &["microsoft-edge", "microsoft-edge-stable"],
        win_exes: &[r"Microsoft\Edge\Application\msedge.exe"],
    },
    Spec {
        id: "brave",
        name: "Brave",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts",
        linux_host_dir: ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts",
        win_reg_subkey: r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
        mac_apps: &["Brave Browser"],
        linux_bins: &["brave-browser", "brave"],
        win_exes: &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
    },
    Spec {
        id: "brave-origin",
        name: "Brave Origin",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/BraveSoftware/Brave-Browser-Origin/NativeMessagingHosts",
        linux_host_dir: ".config/BraveSoftware/Brave-Browser-Origin/NativeMessagingHosts",
        win_reg_subkey: r"Software\BraveSoftware\Brave-Browser-Origin\NativeMessagingHosts",
        mac_apps: &["Brave Browser Origin"],
        linux_bins: &["brave-browser-origin"],
        win_exes: &[r"BraveSoftware\Brave-Browser-Origin\Application\brave.exe"],
    },
    Spec {
        id: "opera",
        name: "Opera",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Google/Chrome/NativeMessagingHosts",
        linux_host_dir: ".config/opera/NativeMessagingHosts",
        win_reg_subkey: r"Software\Google\Chrome\NativeMessagingHosts",
        mac_apps: &["Opera", "Opera GX"],
        linux_bins: &["opera"],
        win_exes: &[r"Programs\Opera\opera.exe", r"Opera\opera.exe"],
    },
    Spec {
        id: "vivaldi",
        name: "Vivaldi",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Vivaldi/NativeMessagingHosts",
        linux_host_dir: ".config/vivaldi/NativeMessagingHosts",
        win_reg_subkey: r"Software\Vivaldi\NativeMessagingHosts",
        mac_apps: &["Vivaldi"],
        linux_bins: &["vivaldi", "vivaldi-stable"],
        win_exes: &[r"Vivaldi\Application\vivaldi.exe"],
    },
    Spec {
        id: "chromium",
        name: "Chromium",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Chromium/NativeMessagingHosts",
        linux_host_dir: ".config/chromium/NativeMessagingHosts",
        win_reg_subkey: r"Software\Chromium\NativeMessagingHosts",
        mac_apps: &["Chromium"],
        linux_bins: &["chromium", "chromium-browser"],
        win_exes: &[r"Chromium\Application\chrome.exe"],
    },
    Spec {
        id: "helium",
        name: "Helium",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/net.imput.helium/NativeMessagingHosts",
        linux_host_dir: ".config/net.imput.helium/NativeMessagingHosts",
        win_reg_subkey: r"Software\Helium\NativeMessagingHosts",
        mac_apps: &["Helium"],
        linux_bins: &["helium"],
        win_exes: &[r"Helium\Application\chrome.exe"],
    },
    Spec {
        id: "dia",
        name: "Dia",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Dia/User Data/NativeMessagingHosts",
        linux_host_dir: ".config/dia/NativeMessagingHosts",
        win_reg_subkey: r"Software\Dia\NativeMessagingHosts",
        mac_apps: &["Dia"],
        linux_bins: &["dia-browser"],
        win_exes: &[r"Dia\Application\dia.exe"],
    },
    Spec {
        id: "arc",
        name: "Arc",
        family: BrowserFamily::Chromium,
        mac_host_dir: "Application Support/Arc/User Data/NativeMessagingHosts",
        linux_host_dir: ".config/arc/NativeMessagingHosts",
        win_reg_subkey: r"Software\The Browser Company\Arc\NativeMessagingHosts",
        mac_apps: &["Arc"],
        linux_bins: &[],
        win_exes: &[r"Arc\Application\arc.exe"],
    },
    Spec {
        id: "firefox",
        name: "Firefox",
        family: BrowserFamily::Firefox,
        mac_host_dir: "Application Support/Mozilla/NativeMessagingHosts",
        linux_host_dir: ".mozilla/native-messaging-hosts",
        win_reg_subkey: r"Software\Mozilla\NativeMessagingHosts",
        mac_apps: &["Firefox", "Firefox Developer Edition"],
        linux_bins: &["firefox", "firefox-esr"],
        win_exes: &[r"Mozilla Firefox\firefox.exe"],
    },
    Spec {
        id: "zen",
        name: "Zen Browser",
        family: BrowserFamily::Firefox,
        mac_host_dir: "Application Support/Mozilla/NativeMessagingHosts",
        linux_host_dir: ".mozilla/native-messaging-hosts",
        win_reg_subkey: r"Software\Mozilla\NativeMessagingHosts",
        mac_apps: &["Zen Browser", "Zen"],
        linux_bins: &["zen-browser", "zen"],
        win_exes: &[r"Zen Browser\zen.exe"],
    },
    Spec {
        id: "librewolf",
        name: "LibreWolf",
        family: BrowserFamily::Firefox,
        mac_host_dir: "Application Support/LibreWolf/NativeMessagingHosts",
        linux_host_dir: ".librewolf/native-messaging-hosts",
        win_reg_subkey: r"Software\LibreWolf\NativeMessagingHosts",
        mac_apps: &["LibreWolf"],
        linux_bins: &["librewolf"],
        win_exes: &[r"LibreWolf\librewolf.exe"],
    },
    Spec {
        id: "waterfox",
        name: "Waterfox",
        family: BrowserFamily::Firefox,
        mac_host_dir: "Application Support/Mozilla/NativeMessagingHosts",
        linux_host_dir: ".mozilla/native-messaging-hosts",
        win_reg_subkey: r"Software\Mozilla\NativeMessagingHosts",
        mac_apps: &["Waterfox"],
        linux_bins: &["waterfox"],
        win_exes: &[r"Waterfox\waterfox.exe"],
    },
    Spec {
        id: "floorp",
        name: "Floorp",
        family: BrowserFamily::Firefox,
        mac_host_dir: "Application Support/Mozilla/NativeMessagingHosts",
        linux_host_dir: ".mozilla/native-messaging-hosts",
        win_reg_subkey: r"Software\Mozilla\NativeMessagingHosts",
        mac_apps: &["Floorp"],
        linux_bins: &["floorp"],
        win_exes: &[r"Ablaze Floorp\floorp.exe"],
    },
    Spec {
        id: "safari",
        name: "Safari",
        family: BrowserFamily::Safari,
        mac_host_dir: "",
        linux_host_dir: "",
        win_reg_subkey: "",
        mac_apps: &["Safari"],
        linux_bins: &[],
        win_exes: &[],
    },
];

/// Arayüzde gösterilen tarayıcı durumu.
#[derive(Debug, Clone, Serialize)]
pub struct BrowserStatus {
    pub id: String,
    pub name: String,
    pub family: BrowserFamily,
    pub detected: bool,
    pub installed: bool,
    pub manifest_path: Option<String>,
    pub sandbox_note: Option<String>,
    /// Uzantı bu tarayıcıdan ses verdiyse sürümü (`extension::linked`).
    pub linked: Option<String>,
    /// Uzantının yüklendiği sayfa ve klasör; Safari'de yok.
    pub extensions_page: Option<&'static str>,
    pub extension_dir: Option<String>,
}

/// "Tarayıcı entegrasyonunu test et" teşhis adımı (L12).
#[derive(Debug, Clone, Serialize)]
pub struct DiagCheck {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserDiagnostic {
    pub checks: Vec<DiagCheck>,
    pub can_repair: bool,
    pub host_path: String,
    pub socket_path: String,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn manifest_path_for(spec: &Spec) -> Option<PathBuf> {
    if spec.family == BrowserFamily::Safari {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let h = home_dir()?;
        Some(
            h.join("Library")
                .join(spec.mac_host_dir)
                .join(format!("{HOST_NAME}.json")),
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let h = home_dir()?;
        Some(
            h.join(spec.linux_host_dir)
                .join(format!("{HOST_NAME}.json")),
        )
    }
    #[cfg(windows)]
    {
        let d = crate::crash::data_dir()?;
        Some(
            d.join("native-manifests")
                .join(format!("{}-{HOST_NAME}.json", spec.id)),
        )
    }
}

/// Native host çalıştırılabilir dosyasının kalıcı yolu.
/// AppImage (L13) ve macOS/Linux'ta `<data_dir>/akis-nmhost` sarmalayıcı betiği üretilir;
/// AppImage'da `APPIMAGE` yolunu kullanır böylece geçici bağlama noktası değişse de bozulmaz.
pub fn host_launcher_path() -> Option<PathBuf> {
    let d = crate::crash::data_dir()?;
    #[cfg(windows)]
    {
        Some(d.join("akis-nmhost.cmd"))
    }
    #[cfg(not(windows))]
    {
        Some(d.join("akis-nmhost"))
    }
}

fn current_app_exe() -> Result<PathBuf, String> {
    if let Ok(appimage) = std::env::var("APPIMAGE")
        && !appimage.trim().is_empty()
    {
        return Ok(PathBuf::from(appimage));
    }
    std::env::current_exe().map_err(|e| e.to_string())
}

/// Native host başlatıcı betiğini yazar (`0700`); AppImage dahil kalıcı yol sağlar (L13).
pub fn ensure_host_launcher() -> Result<PathBuf, String> {
    let launcher = host_launcher_path().ok_or("Veri klasörü bulunamadı")?;
    if let Some(parent) = launcher.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let exe = current_app_exe()?;
    #[cfg(windows)]
    let script = format!(
        "@echo off\r\n\"{}\" {} %*\r\n",
        exe.display(),
        crate::nmhost::SWITCH
    );
    #[cfg(not(windows))]
    let script = {
        let escaped = exe.to_string_lossy().replace('\'', "'\\''");
        format!(
            "#!/bin/sh\nexec '{escaped}' {} \"$@\"\n",
            crate::nmhost::SWITCH
        )
    };
    write_private(&launcher, script.as_bytes(), true).map_err(|e| e.to_string())?;
    Ok(launcher)
}

/// Chromium veya Firefox için native messaging manifest JSON'u üretir (§10).
pub fn manifest_json(spec_family: BrowserFamily, host_path: &Path, cfg: &BrowserConfig) -> String {
    let obj = match spec_family {
        BrowserFamily::Firefox => serde_json::json!({
            "name": HOST_NAME,
            "description": "Akış tarayıcı köprüsü",
            "path": host_path.to_string_lossy(),
            "type": "stdio",
            "allowed_extensions": [GECKO_ID],
        }),
        BrowserFamily::Chromium | BrowserFamily::Safari => serde_json::json!({
            "name": HOST_NAME,
            "description": "Akış tarayıcı köprüsü",
            "path": host_path.to_string_lossy(),
            "type": "stdio",
            "allowed_origins": cfg.allowed_chromium_origins(),
        }),
    };
    serde_json::to_string_pretty(&obj).unwrap_or_default()
}

fn is_detected(spec: &Spec) -> bool {
    #[cfg(target_os = "macos")]
    {
        let roots: Vec<PathBuf> = [
            Some(PathBuf::from("/Applications")),
            Some(PathBuf::from("/System/Applications")),
            home_dir().map(|h| h.join("Applications")),
        ]
        .into_iter()
        .flatten()
        .collect();
        spec.mac_apps.iter().any(|app| {
            let bundle = format!("{app}.app");
            roots.iter().any(|r| r.join(&bundle).exists())
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
        spec.linux_bins
            .iter()
            .any(|b| dirs.iter().any(|d| d.join(b).is_file()))
    }
    #[cfg(windows)]
    {
        let roots: Vec<PathBuf> = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect();
        spec.win_exes
            .iter()
            .any(|rel| roots.iter().any(|r| r.join(rel).is_file()))
    }
}

fn no_safari(en: bool) -> String {
    t(
        en,
        "Bu Akış kopyasında Safari uzantısı yok.",
        "This copy of Akış does not include the Safari extension.",
    )
    .into()
}

/// Linux'ta Snap/Flatpak kısıtlarını algılar ve açıklayıcı not üretir (L13).
fn sandbox_note(spec: &Spec, en: bool) -> Option<String> {
    if spec.family == BrowserFamily::Safari && !crate::extension::safari_bundled() {
        return Some(no_safari(en));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(h) = home_dir() {
            let snap_dir = h.join("snap").join(spec.id);
            if snap_dir.is_dir() {
                return Some(
                    t(
                        en,
                        "Snap kurulumu algılandı: Snap koruması native messaging için xdg-desktop-portal (WebExtensions) gerektirir.",
                        "Snap installation detected: Snap confinement requires xdg-desktop-portal WebExtensions for native messaging.",
                    )
                    .into(),
                );
            }
            let flatpak_dir = h.join(".var/app");
            if flatpak_dir.is_dir()
                && std::fs::read_dir(&flatpak_dir).ok().is_some_and(|rd| {
                    rd.flatten().any(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .contains(spec.id)
                    })
                })
            {
                return Some(
                    t(
                        en,
                        "Flatpak tarayıcı algılandı: Flatpak içinden köprü kurmak için xdg-desktop-portal veya flatpak-spawn izni gerekir.",
                        "Flatpak browser detected: bridging from Flatpak requires xdg-desktop-portal or flatpak-spawn permission.",
                    )
                    .into(),
                );
            }
        }
    }
    let _ = (spec, en);
    None
}

fn manifest_installed(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| v.get("name")?.as_str().map(|s| s == HOST_NAME))
        .unwrap_or(false)
}

#[cfg(windows)]
fn register_windows_host(subkey: &str, manifest: &Path) -> Result<(), String> {
    let full = format!(r"HKCU\{subkey}\{HOST_NAME}");
    let status = std::process::Command::new("reg")
        .args([
            "add",
            &full,
            "/ve",
            "/t",
            "REG_SZ",
            "/d",
            &manifest.to_string_lossy(),
            "/f",
        ])
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Windows kayıt defteri güncellenemedi".into());
    }
    Ok(())
}

#[cfg(windows)]
fn unregister_windows_host(subkey: &str) {
    let full = format!(r"HKCU\{subkey}\{HOST_NAME}");
    let _ = std::process::Command::new("reg")
        .args(["delete", &full, "/f"])
        .status();
}

/// Uzantıların yönetildiği sayfa; Chromium kökenlilerin hepsi `chrome://` adresini tanır.
fn extensions_page(family: BrowserFamily) -> Option<&'static str> {
    match family {
        BrowserFamily::Chromium => Some("chrome://extensions"),
        BrowserFamily::Firefox => Some("about:debugging#/runtime/this-firefox"),
        BrowserFamily::Safari => None,
    }
}

fn status_of(s: &Spec, en: bool) -> BrowserStatus {
    let mp = manifest_path_for(s);
    BrowserStatus {
        id: s.id.into(),
        name: s.name.into(),
        family: s.family,
        detected: is_detected(s),
        installed: match s.family {
            BrowserFamily::Safari => crate::extension::safari_wanted(),
            _ => mp.as_deref().is_some_and(manifest_installed),
        },
        manifest_path: mp.map(|p| p.to_string_lossy().into_owned()),
        sandbox_note: sandbox_note(s, en),
        linked: crate::extension::linked(s.id),
        extensions_page: extensions_page(s.family),
        extension_dir: crate::extension::folder(s.family).map(|p| p.to_string_lossy().into_owned()),
    }
}

pub fn list_statuses(en: bool) -> Vec<BrowserStatus> {
    SPECS.iter().map(|s| status_of(s, en)).collect()
}

pub fn install_for(id: &str, cfg: &BrowserConfig, en: bool) -> Result<BrowserStatus, String> {
    let spec = SPECS
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| t(en, "Bilinmeyen tarayıcı.", "Unknown browser.").to_string())?;
    if spec.family == BrowserFamily::Safari {
        // Uzantı Akış.app'in içindedir; Safari onu kendisi bulur, yazılacak dosya yok.
        if !crate::extension::safari_bundled() {
            return Err(no_safari(en));
        }
        crate::extension::want_safari(true)?;
        return Ok(status_of(spec, en));
    }
    let path = manifest_path_for(spec).ok_or_else(|| {
        t(
            en,
            "Manifest konumu belirlenemedi.",
            "Could not determine manifest path.",
        )
        .to_string()
    })?;
    let launcher = ensure_host_launcher()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = manifest_json(spec.family, &launcher, cfg);
    write_private(&path, json.as_bytes(), false).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    register_windows_host(spec.win_reg_subkey, &path)?;
    // Uzantının kendisi de hazır olsun; tarayıcı onu bu klasörden yükler.
    crate::extension::unpack(spec.family)?;
    Ok(status_of(spec, en))
}

pub fn uninstall_for(id: &str, en: bool) -> Result<BrowserStatus, String> {
    let spec = SPECS
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| t(en, "Bilinmeyen tarayıcı.", "Unknown browser.").to_string())?;
    let path = manifest_path_for(spec);
    crate::extension::forget(spec.id);
    if spec.family == BrowserFamily::Safari {
        crate::extension::want_safari(false)?;
    }
    if let Some(p) = &path
        && p.exists()
    {
        std::fs::remove_file(p).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    if !spec.win_reg_subkey.is_empty() {
        unregister_windows_host(spec.win_reg_subkey);
    }
    Ok(status_of(spec, en))
}

/// Kurulu tüm tarayıcı manifestlerini güncel yol ve uzantı kimlikleriyle yeniler (L12 onarım).
pub fn repair_installed(cfg: &BrowserConfig, en: bool) -> Result<usize, String> {
    let mut repaired = 0usize;
    let mut seen_paths = HashSet::new();
    for spec in SPECS {
        let Some(p) = manifest_path_for(spec) else {
            continue;
        };
        if manifest_installed(&p) && seen_paths.insert(p) {
            install_for(spec.id, cfg, en)?;
            repaired += 1;
        }
    }
    if repaired == 0 {
        let _ = ensure_host_launcher()?;
    }
    Ok(repaired)
}

#[tauri::command(async)]
pub fn browser_list(app: AppHandle) -> Vec<BrowserStatus> {
    list_statuses(lang::is_en(&app))
}

#[tauri::command]
pub fn browser_config_get(st: State<'_, BrowserState>) -> BrowserConfig {
    st.get()
}

#[tauri::command]
pub fn browser_config_set(
    app: AppHandle,
    st: State<'_, BrowserState>,
    config: BrowserConfig,
) -> Result<BrowserConfig, String> {
    let saved = st.update(config)?;
    // Kurulu manifestlerde extra_chromium_ids güncellensin.
    let _ = repair_installed(&saved, lang::is_en(&app));
    let _ = app.emit(CONFIG_EVENT, &saved);
    Ok(saved)
}

#[tauri::command]
pub fn browser_install(
    app: AppHandle,
    st: State<'_, BrowserState>,
    id: String,
) -> Result<BrowserStatus, String> {
    let res = install_for(&id, &st.get(), lang::is_en(&app))?;
    let _ = app.emit(CONFIG_EVENT, &st.get());
    Ok(res)
}

#[tauri::command]
pub fn browser_uninstall(
    app: AppHandle,
    st: State<'_, BrowserState>,
    id: String,
) -> Result<BrowserStatus, String> {
    let res = uninstall_for(&id, lang::is_en(&app))?;
    let _ = app.emit(CONFIG_EVENT, &st.get());
    Ok(res)
}

#[tauri::command]
pub async fn browser_diagnose(
    app: AppHandle,
    st: State<'_, BrowserState>,
) -> Result<BrowserDiagnostic, String> {
    let en = lang::is_en(&app);
    let cfg = st.get();
    let sock_path = crate::ipc::socket_display();
    let launcher = host_launcher_path();
    let host_str = launcher
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut checks = Vec::new();
    let mut can_repair = false;

    // 1) IPC soketi erişilebilir mi?
    let ping_ok = crate::ipc::self_ping().await.is_ok();
    checks.push(DiagCheck {
        id: "ipc".into(),
        label: t(en, "Yerel IPC köprüsü", "Local IPC bridge").into(),
        ok: ping_ok,
        detail: if ping_ok {
            t(
                en,
                "Çalışıyor (0600 kullanıcı soketi ve eş kimlik denetimi aktif).",
                "Running (0600 user socket with peer UID verification).",
            )
            .into()
        } else {
            t(
                en,
                "IPC soketine ulaşılamadı.",
                "Could not reach the IPC socket.",
            )
            .into()
        },
    });

    // 2) Native host başlatıcısı mevcut ve çalıştırılabilir mi?
    let host_ok = launcher.as_ref().is_some_and(|p| p.is_file());
    if !host_ok {
        can_repair = true;
    }
    checks.push(DiagCheck {
        id: "host".into(),
        label: t(en, "Native host ikilisi", "Native host launcher").into(),
        ok: host_ok,
        detail: if host_ok {
            host_str.clone()
        } else {
            t(
                en,
                "Henüz oluşturulmadı — bir tarayıcı kurduğunuzda ya da Onar'a bastığınızda yazılır.",
                "Not created yet — written when you install for a browser or click Repair.",
            )
            .into()
        },
    });

    // 3) Kurulu manifestlerin geçerliliği.
    let statuses = list_statuses(en);
    let installed: Vec<&BrowserStatus> = statuses.iter().filter(|s| s.installed).collect();
    let mut stale = Vec::new();
    for s in &installed {
        if let Some(mp) = &s.manifest_path
            && let Ok(bytes) = std::fs::read(mp)
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            let p = val.get("path").and_then(|v| v.as_str()).unwrap_or("");
            if p != host_str || !Path::new(p).is_file() {
                stale.push(s.name.clone());
            }
        }
    }
    if !stale.is_empty() {
        can_repair = true;
    }
    let manifest_ok = !installed.is_empty() && stale.is_empty();
    checks.push(DiagCheck {
        id: "manifests".into(),
        label: t(en, "Tarayıcı manifestleri", "Browser manifests").into(),
        ok: manifest_ok,
        detail: if installed.is_empty() {
            t(
                en,
                "Henüz hiçbir tarayıcıya kurulmadı. Yukarıdan istediğiniz tarayıcı için Kur'a basın.",
                "Not installed for any browser yet. Click Install next to a browser above.",
            )
            .into()
        } else if stale.is_empty() {
            let names: Vec<&str> = installed.iter().map(|s| s.name.as_str()).collect();
            format!(
                "{}: {}",
                t(en, "Kurulu ve geçerli", "Installed and valid"),
                names.join(", ")
            )
        } else {
            format!(
                "{}: {}",
                t(en, "Eski yol içeriyor (Onar ile düzelir)", "Outdated path (click Repair)"),
                stale.join(", ")
            )
        },
    });

    // 4) Uzantının kendisi bir tarayıcıdan ses verdi mi?
    let linked: Vec<String> = statuses
        .iter()
        .filter_map(|s| Some(format!("{} ({})", s.name, s.linked.as_ref()?)))
        .collect();
    checks.push(DiagCheck {
        id: "extension".into(),
        label: t(en, "Tarayıcıdaki uzantı", "Extension in the browser").into(),
        ok: !linked.is_empty(),
        detail: if linked.is_empty() {
            t(
                en,
                "Hiçbir tarayıcıdaki uzantı Akış'a ulaşmadı. Tarayıcılar sekmesindeki adımları tamamla.",
                "No browser extension has reached Akış yet. Finish the steps in the Browsers tab.",
            )
            .into()
        } else {
            linked.join(", ")
        },
    });

    // 5) Uçtan uca native host üzerinden ping testi.
    let roundtrip = if host_ok && ping_ok {
        crate::nmhost::self_test_host(launcher.as_deref().unwrap(), &cfg)
    } else {
        Err(t(
            en,
            "Önce IPC ve native host hazır olmalı.",
            "IPC and native host must be ready first.",
        )
        .into())
    };
    checks.push(DiagCheck {
        id: "roundtrip".into(),
        label: t(
            en,
            "Native messaging uçtan uca sınama",
            "End-to-end native messaging test",
        )
        .into(),
        ok: roundtrip.is_ok(),
        detail: match roundtrip {
            Ok(ver) => format!(
                "{} ({ver})",
                t(en, "Başarılı yanıt alındı", "Round-trip succeeded")
            ),
            Err(e) => e,
        },
    });

    Ok(BrowserDiagnostic {
        checks,
        can_repair,
        host_path: host_str,
        socket_path: sock_path,
    })
}

fn spec_by_id(id: &str, en: bool) -> Result<&'static Spec, String> {
    SPECS
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| t(en, "Bilinmeyen tarayıcı.", "Unknown browser.").to_string())
}

/// Tarayıcının uzantılar sayfasını açar. Açılamazsa arayüz adresi kopyalamayı önerir.
#[tauri::command(async)]
pub fn browser_open_extensions(app: AppHandle, id: String) -> Result<(), String> {
    let en = lang::is_en(&app);
    let spec = spec_by_id(&id, en)?;
    #[cfg(target_os = "macos")]
    if spec.family == BrowserFamily::Safari {
        return app
            .run_on_main_thread(crate::extension::open_safari_settings)
            .map_err(|e| e.to_string());
    }
    let missing = || t(en, "Tarayıcı açılamadı.", "Could not open the browser.").to_string();
    let page = extensions_page(spec.family).ok_or_else(missing)?;
    #[cfg(target_os = "macos")]
    let done = spec.mac_apps.iter().any(|a| {
        std::process::Command::new("open")
            .args(["-a", a, page])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    #[cfg(windows)]
    let done = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|r| spec.win_exes.iter().map(move |e| PathBuf::from(&r).join(e)))
        .find(|p| p.is_file())
        .is_some_and(|p| std::process::Command::new(p).arg(page).spawn().is_ok());
    #[cfg(all(unix, not(target_os = "macos")))]
    let done = spec
        .linux_bins
        .iter()
        .any(|b| std::process::Command::new(b).arg(page).spawn().is_ok());
    if done { Ok(()) } else { Err(missing()) }
}

/// Uzantı klasörünü dosya yöneticisinde seçili gösterir (tarayıcı sayfasına sürüklemek için).
#[tauri::command(async)]
pub fn browser_reveal_extension(app: AppHandle, id: String) -> Result<(), String> {
    let spec = spec_by_id(&id, lang::is_en(&app))?;
    let dir = crate::extension::unpack(spec.family)?;
    crate::reveal(&dir).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn browser_repair(app: AppHandle, st: State<'_, BrowserState>) -> Result<usize, String> {
    let count = repair_installed(&st.get(), lang::is_en(&app))?;
    let _ = app.emit(CONFIG_EVENT, &st.get());
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_json_differs_cleanly_for_chromium_and_firefox() {
        let cfg = BrowserConfig {
            extra_chromium_ids: vec!["abcdefghijklmnopabcdefghijklmnop".into()],
            ..Default::default()
        }
        .normalize();
        let ch: serde_json::Value = serde_json::from_str(&manifest_json(
            BrowserFamily::Chromium,
            Path::new("/tmp/akis-nmhost"),
            &cfg,
        ))
        .unwrap();
        assert_eq!(ch["name"], HOST_NAME);
        assert_eq!(ch["type"], "stdio");
        assert!(
            ch["allowed_origins"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "chrome-extension://abcdefghijklmnopabcdefghijklmnop/")
        );

        let ff: serde_json::Value = serde_json::from_str(&manifest_json(
            BrowserFamily::Firefox,
            Path::new("/tmp/akis-nmhost"),
            &cfg,
        ))
        .unwrap();
        assert_eq!(ff["allowed_extensions"][0], GECKO_ID);
        assert!(ff.get("allowed_origins").is_none());
    }

    #[test]
    fn config_normalizes_extensions_sites_and_ids() {
        let cfg = BrowserConfig {
            extensions: vec![".ZIP".into(), "zip".into(), "".into()],
            excluded_sites: vec![" Example.COM ".into(), "example.com".into()],
            extra_chromium_ids: vec!["bad id!".into(), "abcdefghijklmnop".into()],
            ..Default::default()
        }
        .normalize();
        assert_eq!(cfg.extensions, vec!["zip"]);
        assert_eq!(cfg.excluded_sites, vec!["example.com"]);
        assert_eq!(cfg.extra_chromium_ids, vec!["abcdefghijklmnop"]);
    }
}
