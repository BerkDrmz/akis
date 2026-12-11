//! Yardımcı araç yöneticisi: yt-dlp, ffmpeg/ffprobe, gallery-dl, JS çalışma zamanları (I11).
//!
//! - Göreli PATH girdileri asla taranmaz; yalnızca bilinen mutlak sistem/paket yöneticisi
//!   klasörleri ve mutlak `PATH` girdileri aranır (§10).
//! - SHA-256 doğrulamalı güncelleme, kullanımdayken ikiliyi değiştirmeme kilidi (`ToolGuard`),
//!   önceki sürüme geri dönme (`.prev`), ölçülü bağlantıda otomatik güncelleme atlama,
//!   kullanıcı özel yolları ve kullanıcı `yt-dlp` yapılandırma dosyası desteklenir.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{Manager, ManagerError};

pub const TOOLS_CONFIG_KEY: &str = "helper_tools";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    YtDlp,
    Ffmpeg,
    Ffprobe,
    GalleryDl,
    JsRuntime,
}

impl ToolKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::YtDlp => "yt-dlp",
            Self::Ffmpeg => "FFmpeg",
            Self::Ffprobe => "FFprobe",
            Self::GalleryDl => "gallery-dl",
            Self::JsRuntime => "JavaScript (Deno / Node / Bun / QuickJS)",
        }
    }

    pub fn bin_names(self) -> &'static [&'static str] {
        if cfg!(target_os = "windows") {
            match self {
                Self::YtDlp => &["yt-dlp.exe"],
                Self::Ffmpeg => &["ffmpeg.exe"],
                Self::Ffprobe => &["ffprobe.exe"],
                Self::GalleryDl => &["gallery-dl.exe"],
                Self::JsRuntime => &["deno.exe", "node.exe", "bun.exe", "qjs.exe"],
            }
        } else {
            match self {
                Self::YtDlp => &["yt-dlp"],
                Self::Ffmpeg => &["ffmpeg"],
                Self::Ffprobe => &["ffprobe"],
                Self::GalleryDl => &["gallery-dl"],
                Self::JsRuntime => &["deno", "node", "bun", "qjs"],
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolsConfig {
    pub custom_paths: HashMap<ToolKind, String>,
    pub yt_dlp_config_path: Option<String>,
    pub auto_update: bool,
    /// Ölçülü bağlantıda yardımcı araç güncellemelerini atla (§8, I11).
    pub skip_update_on_metered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStatus {
    pub kind: ToolKind,
    pub name: String,
    pub path: Option<String>,
    pub source: String,
    pub version: Option<String>,
    pub can_rollback: bool,
    pub in_use: bool,
}

/// Kullanımdayken bir yardımcı aracın değiştirilmesini engelleyen süreç içi sayaç (I11).
static IN_USE: OnceLock<Mutex<HashMap<ToolKind, usize>>> = OnceLock::new();

fn in_use_map() -> &'static Mutex<HashMap<ToolKind, usize>> {
    IN_USE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct ToolUseGuard(ToolKind);

impl ToolUseGuard {
    pub fn acquire(kind: ToolKind) -> Self {
        let mut g = in_use_map().lock().unwrap();
        *g.entry(kind).or_insert(0) += 1;
        Self(kind)
    }
}

impl Drop for ToolUseGuard {
    fn drop(&mut self) {
        let mut g = in_use_map().lock().unwrap();
        if let Some(c) = g.get_mut(&self.0) {
            *c = c.saturating_sub(1);
            if *c == 0 {
                g.remove(&self.0);
            }
        }
    }
}

pub fn is_tool_in_use(kind: ToolKind) -> bool {
    in_use_map()
        .lock()
        .unwrap()
        .get(&kind)
        .copied()
        .unwrap_or(0)
        > 0
}

/// Yönetilen yardımcı araçlar klasörü (`<data_dir>/araclar`).
pub fn managed_tools_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("araclar")
}

/// Güvenli mutlak arama yolları (göreli PATH girdileri atlanır).
pub fn find_tool(
    kind: ToolKind,
    cfg: &ToolsConfig,
    managed_dir: Option<&Path>,
) -> Option<(PathBuf, &'static str)> {
    // 1. Kullanıcının seçtiği özel yol.
    if let Some(raw) = cfg.custom_paths.get(&kind) {
        let p = PathBuf::from(raw.trim());
        if p.is_absolute() && p.is_file() {
            return Some((p, "custom"));
        }
    }
    // 2. Akış'ın kendi doğrulayıp kurduğu kopya (`<data_dir>/araclar`).
    if let Some(mdir) = managed_dir {
        for bin in kind.bin_names() {
            let p = mdir.join(bin);
            if p.is_file() {
                return Some((p, "managed"));
            }
        }
    }
    // 3. Bilinen mutlak sistem / paket yöneticisi klasörleri.
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/opt/local/bin"),
            PathBuf::from("/usr/bin"),
        ]);
    } else if cfg!(target_os = "windows") {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            dirs.push(base.join("Microsoft/WinGet/Links"));
        }
        if let Some(prof) = std::env::var_os("USERPROFILE") {
            dirs.push(PathBuf::from(prof).join("scoop/shims"));
        }
    } else {
        dirs.extend([
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/snap/bin"),
        ]);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        dirs.extend([
            h.join(".local/bin"),
            h.join(".deno/bin"),
            h.join(".bun/bin"),
            h.join(".volta/bin"),
        ]);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path_var) {
            if d.is_absolute() && !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    for d in dirs {
        for bin in kind.bin_names() {
            let cand = d.join(bin);
            if cand.is_file() {
                return Some((cand, "system"));
            }
        }
    }
    None
}

/// İkili dosyanın SHA-256 özetini hesaplar ve beklenen özetle karşılaştırır (I11 tedarik güvenliği).
pub fn verify_sha256_bytes(bytes: &[u8], expected_hex: &str) -> Result<String, String> {
    let actual = hex::encode(Sha256::digest(bytes));
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Beklenen SHA-256 özeti 64 hex karakter olmalı.".into());
    }
    if actual != expected {
        return Err(format!(
            "SHA-256 doğrulaması başarısız (beklenen {expected}, gelen {actual})."
        ));
    }
    Ok(actual)
}

/// Özet doğrulamalı atomik kurulum / güncelleme:
/// - Araç o an çalışıyorsa değiştirmeyi reddeder (`is_tool_in_use`).
/// - Eski kopyayı `.prev` olarak yedekler (geri alma için).
pub fn install_verified_binary(
    kind: ToolKind,
    managed_dir: &Path,
    bytes: &[u8],
    expected_sha256: &str,
) -> Result<PathBuf, String> {
    if is_tool_in_use(kind) {
        return Err(format!(
            "{} şu an kullanımda; işlem bitince tekrar deneyin.",
            kind.display_name()
        ));
    }
    verify_sha256_bytes(bytes, expected_sha256)?;
    fs::create_dir_all(managed_dir).map_err(|e| e.to_string())?;
    let bin_name = kind.bin_names()[0];
    let target = managed_dir.join(bin_name);
    let backup = managed_dir.join(format!("{bin_name}.prev"));
    let tmp = managed_dir.join(format!("{bin_name}.new"));

    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700));
    }
    if target.is_file() {
        let _ = fs::copy(&target, &backup);
    }
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Önceki sürüme geri döner (`.prev` → etkin ikili).
pub fn rollback_binary(kind: ToolKind, managed_dir: &Path) -> Result<PathBuf, String> {
    if is_tool_in_use(kind) {
        return Err(format!(
            "{} şu an kullanımda; geri alınamadı.",
            kind.display_name()
        ));
    }
    let bin_name = kind.bin_names()[0];
    let target = managed_dir.join(bin_name);
    let backup = managed_dir.join(format!("{bin_name}.prev"));
    if !backup.is_file() {
        return Err("Geri dönülecek önceki sürüm yedeği bulunamadı.".into());
    }
    let swap = managed_dir.join(format!("{bin_name}.swap"));
    if target.is_file() {
        fs::rename(&target, &swap).map_err(|e| e.to_string())?;
    }
    if let Err(e) = fs::rename(&backup, &target) {
        let _ = fs::rename(&swap, &target);
        return Err(e.to_string());
    }
    if swap.is_file() {
        let _ = fs::rename(&swap, &backup);
    }
    Ok(target)
}

/// Dış araç için sınırlı ortam değişkenleriyle güvenli `Command` kurar (§10).
pub fn safe_tool_command(bin: &Path, work_dir: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.current_dir(work_dir).env_clear();
    for key in [
        "HOME",
        "USERPROFILE",
        "TMPDIR",
        "TEMP",
        "TMP",
        "SYSTEMROOT",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    // Alt araçların (ör. yt-dlp → ffmpeg / deno) yalnız güvenli sistem yollarını görebilmesi için.
    let safe_path = if cfg!(target_os = "macos") {
        "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
    } else if cfg!(target_os = "windows") {
        r"C:\Windows\System32;C:\Windows"
    } else {
        "/usr/local/bin:/usr/bin:/bin"
    };
    cmd.env("PATH", safe_path);
    cmd
}

pub fn probe_tool_version(kind: ToolKind, bin: &Path) -> Option<String> {
    let arg = match kind {
        ToolKind::Ffmpeg | ToolKind::Ffprobe => "-version",
        _ => "--version",
    };
    let out = safe_tool_command(bin, &std::env::temp_dir())
        .arg(arg)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .next()
        .map(|l| l.trim().chars().take(80).collect())
        .filter(|s: &String| !s.is_empty())
}

/// D03: Akış'ın proxy ve ağ bağdaştırıcısı ayarını `yt-dlp` / `gallery-dl` yardımcı süreçlerine aktarır.
pub fn apply_network_to_tool_cmd(
    cmd: &mut std::process::Command,
    cfg: &crate::net::NetworkConfig,
    kind: ToolKind,
) {
    match &cfg.proxy {
        crate::net::Proxy::None => {
            cmd.env_remove("HTTP_PROXY")
                .env_remove("HTTPS_PROXY")
                .env_remove("ALL_PROXY")
                .env_remove("http_proxy")
                .env_remove("https_proxy")
                .env_remove("all_proxy");
            if matches!(kind, ToolKind::YtDlp) {
                cmd.arg("--proxy").arg("");
            }
        }
        crate::net::Proxy::Manual { url } => {
            cmd.env("HTTP_PROXY", url).env("HTTPS_PROXY", url);
            if matches!(kind, ToolKind::YtDlp | ToolKind::GalleryDl) {
                cmd.arg("--proxy").arg(url);
            }
            if !cfg.no_proxy.is_empty() {
                cmd.env("NO_PROXY", &cfg.no_proxy);
            }
        }
        crate::net::Proxy::Pac { url } => {
            if let Some(resolved) =
                super::pac::resolve_pac_for_url(url, "https://example.com/", "example.com")
            {
                cmd.env("HTTP_PROXY", &resolved)
                    .env("HTTPS_PROXY", &resolved);
                if matches!(kind, ToolKind::YtDlp | ToolKind::GalleryDl) {
                    cmd.arg("--proxy").arg(&resolved);
                }
            }
        }
        crate::net::Proxy::System => {}
    }
    if let Some(ref iface) = cfg.interface {
        cmd.env("AKIS_NETWORK_INTERFACE", iface);
    }
}

impl Manager {
    pub fn tools_config(&self) -> ToolsConfig {
        self.store
            .setting::<ToolsConfig>(TOOLS_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_tools_config(&self, cfg: ToolsConfig) -> Result<ToolsConfig, ManagerError> {
        self.store.set_setting(TOOLS_CONFIG_KEY, &cfg)?;
        Ok(cfg)
    }

    pub fn tools_managed_dir(&self) -> PathBuf {
        managed_tools_dir(&self.default_dir)
    }

    pub fn inspect_tools(&self) -> Vec<ToolStatus> {
        let cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        [
            ToolKind::YtDlp,
            ToolKind::Ffmpeg,
            ToolKind::Ffprobe,
            ToolKind::GalleryDl,
            ToolKind::JsRuntime,
        ]
        .into_iter()
        .map(|kind| {
            let found = find_tool(kind, &cfg, Some(&mdir));
            let bin_name = kind.bin_names()[0];
            let can_rollback = mdir.join(format!("{bin_name}.prev")).is_file();
            let version = found
                .as_ref()
                .and_then(|(p, _)| probe_tool_version(kind, p));
            ToolStatus {
                kind,
                name: kind.display_name().into(),
                path: found
                    .as_ref()
                    .map(|(p, _)| p.to_string_lossy().into_owned()),
                source: found
                    .map(|(_, s)| s.to_string())
                    .unwrap_or_else(|| "missing".into()),
                version,
                can_rollback,
                in_use: is_tool_in_use(kind),
            }
        })
        .collect()
    }
}
