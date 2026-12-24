//! Yardımcı araç yöneticisi: yt-dlp, ffmpeg/ffprobe, gallery-dl, JS çalışma zamanları (I11).
//!
//! - Göreli PATH girdileri asla taranmaz; yalnızca bilinen mutlak sistem/paket yöneticisi
//!   klasörleri ve mutlak `PATH` girdileri aranır (§10).
//! - SHA-256 doğrulamalı güncelleme, kullanımdayken ikiliyi değiştirmeme kilidi (`ToolGuard`),
//!   önceki sürüme geri dönme (`.prev`), ölçülü bağlantıda otomatik güncelleme atlama,
//!   kullanıcı özel yolları ve kullanıcı `yt-dlp` yapılandırma dosyası desteklenir.
//! - Güncelleme kaynağı (`official_source`): yt-dlp ve Deno'nun GitHub "son sürüm" dosyaları ile
//!   aynı sürümün yayımladığı SHA-256 listesi; FFmpeg macOS ve Linux'ta imzalı derlemelerden
//!   (dosya başına SHA-256). Liste tutmazsa hiçbir şey yazılmaz; yeni kopya bu
//!   bilgisayarda çalışmazsa eskisine dönülür. Hazır resmî dosyası olmayan (Windows'ta FFmpeg) için paket
//!   yöneticisi komutu önerilir (`install_hint`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use futures_util::StreamExt as _;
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
    /// Akış bu aracı resmî kaynağından indirip güncelleyebilir (`official_source`).
    #[serde(default)]
    pub updatable: bool,
    /// Resmî kaynak yoksa önerilen kurulum komutu.
    #[serde(default)]
    pub hint: Option<String>,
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

/// Süren kurulum. Pencere ya da sekme kapansa da kurulum sürer; arayüz ilerlemeyi buradan okur.
#[derive(Debug, Clone, Serialize)]
pub struct ToolInstall {
    pub kind: ToolKind,
    pub done: u64,
    pub total: Option<u64>,
}

static INSTALLING: Mutex<Vec<ToolInstall>> = Mutex::new(Vec::new());

/// Şu an kurulan ya da güncellenen araçlar.
pub fn tool_installs() -> Vec<ToolInstall> {
    INSTALLING.lock().unwrap().clone()
}

fn note_install(kind: ToolKind, done: u64, total: Option<u64>) {
    if let Some(i) = INSTALLING
        .lock()
        .unwrap()
        .iter_mut()
        .find(|i| i.kind == kind)
    {
        (i.done, i.total) = (done, total);
    }
}

struct InstallMark(ToolKind);

impl InstallMark {
    fn new(kind: ToolKind) -> Self {
        INSTALLING.lock().unwrap().push(ToolInstall {
            kind,
            done: 0,
            total: None,
        });
        Self(kind)
    }
}

impl Drop for InstallMark {
    fn drop(&mut self) {
        INSTALLING.lock().unwrap().retain(|i| i.kind != self.0);
    }
}

/// Aynı araç aynı anda bir kez kurulur; ikinci istek ilkini bekler ve onun kopyasını bulur.
fn install_lock(kind: ToolKind) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<ToolKind, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(kind)
        .or_default()
        .clone()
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
    install_bytes(kind, managed_dir, bytes)
}

/// Doğrulanmış baytları etkin ikili yapar; eskisi `.prev` olur.
fn install_bytes(kind: ToolKind, managed_dir: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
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
    // Bağlantı da taşınabilsin diye kopya değil ad değişikliği (klasör sürümü bağlantıdır).
    if target.is_file() {
        let _ = fs::rename(&target, &backup);
    }
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Klasör sürümünü kurar: ZIP `<araç>-<özet>` klasörüne açılır, `<araç>` ona bağlantı olur.
/// Önceki kopya `.prev` olarak kalır; ikisinin de göstermediği klasörler sonra silinir.
#[cfg(unix)]
fn install_folder(
    kind: ToolKind,
    managed_dir: &Path,
    zip: &[u8],
    main: &str,
    sha: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(managed_dir).map_err(|e| e.to_string())?;
    let bin_name = kind.bin_names()[0];
    let folder = format!("{bin_name}-{}", &sha[..12]);
    let dir = managed_dir.join(&folder);
    let tmp = managed_dir.join(format!("{folder}.new"));
    let _ = fs::remove_dir_all(&tmp);
    unzip_all(zip, &tmp).inspect_err(|_| {
        let _ = fs::remove_dir_all(&tmp);
    })?;
    let _ = fs::remove_dir_all(&dir);
    fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
    let inner = Path::new(&folder).join(main);
    if !managed_dir.join(&inner).is_file() {
        let _ = fs::remove_dir_all(&dir);
        return Err(format!("ZIP içinde {main} yok"));
    }
    let target = managed_dir.join(bin_name);
    let link = managed_dir.join(format!("{bin_name}.new"));
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(&inner, &link).map_err(|e| e.to_string())?;
    if target.is_file() {
        let _ = fs::rename(&target, managed_dir.join(format!("{bin_name}.prev")));
    }
    fs::rename(&link, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

#[cfg(not(unix))]
fn install_folder(_: ToolKind, _: &Path, _: &[u8], _: &str, _: &str) -> Result<PathBuf, String> {
    Err("bu sistemde klasör sürümü kurulmaz".into())
}

/// Etkin ya da önceki kopyanın göstermediği `<araç>-…` klasörlerini siler.
fn drop_old_folders(kind: ToolKind, managed_dir: &Path) {
    let bin_name = kind.bin_names()[0];
    let used: Vec<PathBuf> = [bin_name.to_string(), format!("{bin_name}.prev")]
        .iter()
        .filter_map(|n| fs::read_link(managed_dir.join(n)).ok())
        .filter_map(|l| l.parent().map(Path::to_path_buf))
        .collect();
    let Ok(list) = fs::read_dir(managed_dir) else {
        return;
    };
    for e in list.flatten() {
        let name = e.file_name();
        let ours = name
            .to_str()
            .and_then(|n| n.strip_prefix(bin_name)?.strip_prefix('-'))
            .is_some_and(|h| h.len() >= 12 && h[..12].bytes().all(|b| b.is_ascii_hexdigit()));
        if ours
            && e.file_type().is_ok_and(|t| t.is_dir())
            && !used.iter().any(|u| u.as_os_str() == name)
        {
            let _ = fs::remove_dir_all(e.path());
        }
    }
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
    // Kaynak damgası artık etkin kopyayı anlatmıyor: sonraki denetim yeniden indirir.
    let _ = fs::remove_file(stamp_path(kind, managed_dir));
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

/// Dosyası değişmeyen aracın sürümü bir kez sorulur.
fn cached_version(kind: ToolKind, bin: &Path) -> Option<String> {
    type Key = (PathBuf, u64, Option<std::time::SystemTime>);
    static SEEN: Mutex<Vec<(Key, String)>> = Mutex::new(Vec::new());
    let meta = fs::metadata(bin).ok()?;
    let key: Key = (
        fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf()),
        meta.len(),
        meta.modified().ok(),
    );
    if let Some((_, v)) = SEEN.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Some(v.clone());
    }
    let v = probe_tool_version(kind, bin)?;
    let mut g = SEEN.lock().unwrap();
    g.retain(|(k, _)| k.0 != key.0);
    g.push((key, v.clone()));
    Some(v)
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

// ============================================================================
// Resmî kaynaktan doğrulamalı güncelleme (I11)
// ============================================================================

/// Bir aracın indirileceği yer: dosya ve aynı sürümün SHA-256 listesi.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSource {
    pub url: String,
    /// `sha256sum` biçimli liste ("<özet>  <ad>") ya da tek özet (PowerShell `Get-FileHash` dahil).
    pub sums_url: String,
    /// Listede aranacak dosya adı.
    pub sums_name: String,
    /// İndirilen dosya ZIP ise içinden alınacak dosya.
    #[serde(default)]
    pub zip_member: Option<String>,
    /// ZIP bir klasör dolusu dosyadır: hepsi açılır, çalıştırılacak olan `zip_member`'dır.
    #[serde(default)]
    pub zip_dir: bool,
    /// `url` "son sürüm" yönlendirmesidir: önce gerçek dosya adresi bulunur, özet listesi onun
    /// yanındaki `<dosya>.sha256`'dır (`sums_url` boş kalır).
    #[serde(default)]
    pub follow_latest: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateOutcome {
    Installed,
    Updated,
    UpToDate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUpdate {
    pub kind: ToolKind,
    pub outcome: UpdateOutcome,
    pub path: String,
    pub version: Option<String>,
    /// İndirilen dosyanın (ZIP ise arşivin) doğrulanmış SHA-256 özeti.
    pub sha256: String,
}

/// Özet listesi ve araç için boyut sınırları.
const SUMS_LIMIT: usize = 256 * 1024;
const BINARY_LIMIT: usize = 512 * 1024 * 1024;
const FETCH_STALL: std::time::Duration = std::time::Duration::from_secs(60);
/// Araç dosyası bu boyda parçalarla, aynı anda `PARTS_AT_ONCE` bağlantıdan alınır: FFmpeg'in
/// kaynağı tek bağlantıya çok yavaş veriyor.
const PART: u64 = 2 * 1024 * 1024;
const PARTS_AT_ONCE: usize = 6;
/// Bu kadar susan parça bırakılır, başka bağlantıdan yeniden istenir.
const PART_STALL: std::time::Duration = std::time::Duration::from_secs(10);
/// Kendiliğinden güncelleme en çok günde bir denetler.
const AUTO_UPDATE_EVERY_SECS: i64 = 24 * 60 * 60;
const AUTO_UPDATE_KEY: &str = "helper_tools_last_auto_update";

const YT_DLP_RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
const DENO_RELEASE: &str = "https://github.com/denoland/deno/releases/latest/download/";
/// FFmpeg projesi ikili yayımlamaz; bu derlemeler imzalı ve dosya başına SHA-256'lıdır.
/// gallery-dl'in kendi ekibinin derlemeleri; macOS için yalnızca burada hazır dosya var.
const GALLERY_DL_RELEASE: &str = "https://github.com/gdl-org/builds/releases/latest/download/";
/// Yanında özet dosyası yok; SHA-256'yı GitHub'ın sürüm bilgisi verir.
const GALLERY_DL_INFO: &str = "https://api.github.com/repos/gdl-org/builds/releases/latest";
const FFMPEG_RELEASE: &str = "https://ffmpeg.martin-riedl.de/redirect/latest/";

/// Bu bilgisayar için resmî kaynak; yoksa `None`.
pub fn official_source(kind: ToolKind) -> Option<ToolSource> {
    official_source_for(kind, std::env::consts::OS, std::env::consts::ARCH)
}

/// `official_source`'un işletim sistemi ve işlemci verilerek çağrılan hâli (testler için).
pub fn official_source_for(kind: ToolKind, os: &str, arch: &str) -> Option<ToolSource> {
    match kind {
        ToolKind::YtDlp => {
            let asset = match (os, arch) {
                // Tek dosyalık sürüm her açılışta yüzden çok kitaplığı geçici klasöre açar ve
                // macOS hepsini yeniden denetler (~5 sn). Klasör sürümünde bu bir kez olur.
                ("macos", _) => {
                    return Some(ToolSource {
                        url: format!("{YT_DLP_RELEASE}yt-dlp_macos.zip"),
                        sums_url: format!("{YT_DLP_RELEASE}SHA2-256SUMS"),
                        sums_name: "yt-dlp_macos.zip".into(),
                        zip_member: Some("yt-dlp_macos".into()),
                        zip_dir: true,
                        ..Default::default()
                    });
                }
                ("windows", "x86_64") => "yt-dlp.exe",
                ("windows", "aarch64") => "yt-dlp_arm64.exe",
                ("windows", "x86") => "yt-dlp_x86.exe",
                ("linux", "x86_64") => "yt-dlp_linux",
                ("linux", "aarch64") => "yt-dlp_linux_aarch64",
                _ => return None,
            };
            Some(ToolSource {
                url: format!("{YT_DLP_RELEASE}{asset}"),
                sums_url: format!("{YT_DLP_RELEASE}SHA2-256SUMS"),
                sums_name: asset.into(),
                ..Default::default()
            })
        }
        ToolKind::JsRuntime => {
            let triple = match (os, arch) {
                ("macos", "aarch64") => "aarch64-apple-darwin",
                ("macos", "x86_64") => "x86_64-apple-darwin",
                ("windows", "x86_64") => "x86_64-pc-windows-msvc",
                ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
                ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
                _ => return None,
            };
            let zip = format!("deno-{triple}.zip");
            Some(ToolSource {
                url: format!("{DENO_RELEASE}{zip}"),
                sums_url: format!("{DENO_RELEASE}{zip}.sha256sum"),
                sums_name: zip,
                zip_member: Some(if os == "windows" { "deno.exe" } else { "deno" }.into()),
                ..Default::default()
            })
        }
        ToolKind::Ffmpeg | ToolKind::Ffprobe => {
            let name = if kind == ToolKind::Ffmpeg {
                "ffmpeg"
            } else {
                "ffprobe"
            };
            let cpu = match arch {
                "aarch64" => "arm64",
                "x86_64" => "amd64",
                _ => return None,
            };
            // Windows derlemesi yok: orada paket yöneticisi önerilir (`install_hint`).
            if !matches!(os, "macos" | "linux") {
                return None;
            }
            Some(ToolSource {
                url: format!("{FFMPEG_RELEASE}{os}/{cpu}/release/{name}.zip"),
                sums_name: format!("{name}.zip"),
                zip_member: Some(name.into()),
                follow_latest: true,
                ..Default::default()
            })
        }
        ToolKind::GalleryDl => {
            let asset = match (os, arch) {
                ("macos", "aarch64") => "gallery-dl_macos",
                ("windows", "x86_64") => "gallery-dl_windows.exe",
                ("windows", "x86") => "gallery-dl_windows_x86.exe",
                ("linux", "x86_64") => "gallery-dl_linux",
                _ => return None,
            };
            Some(ToolSource {
                url: format!("{GALLERY_DL_RELEASE}{asset}"),
                sums_url: GALLERY_DL_INFO.into(),
                sums_name: asset.into(),
                ..Default::default()
            })
        }
    }
}

/// Resmî kaynağı olmayan araçlar için önerilen kurulum komutu.
pub fn install_hint(kind: ToolKind) -> Option<&'static str> {
    let mac = cfg!(target_os = "macos");
    let win = cfg!(target_os = "windows");
    match kind {
        ToolKind::Ffmpeg | ToolKind::Ffprobe if mac => Some("brew install ffmpeg"),
        ToolKind::Ffmpeg | ToolKind::Ffprobe if win => Some("winget install Gyan.FFmpeg"),
        ToolKind::Ffmpeg | ToolKind::Ffprobe => Some("sudo apt install ffmpeg"),
        ToolKind::GalleryDl if mac => Some("brew install gallery-dl"),
        ToolKind::GalleryDl => Some("pipx install gallery-dl"),
        ToolKind::YtDlp | ToolKind::JsRuntime => None,
    }
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Özet listesinden `name`'in SHA-256'sı (küçük harf). Önce "<özet>  <ad>" satırlarında tam ad
/// aranır; listede tek özet varsa (tek dosyalık `.sha256sum`, PowerShell biçimi) o alınır.
/// GitHub'ın sürüm bilgisi (JSON) de okunur: `assets[].digest`.
pub fn parse_sums(text: &str, name: &str) -> Option<String> {
    if text.trim_start().starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let asset = v
            .get("assets")?
            .as_array()?
            .iter()
            .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))?;
        let sha = asset.get("digest")?.as_str()?.strip_prefix("sha256:")?;
        return is_hex64(sha).then(|| sha.to_ascii_lowercase());
    }
    let mut named = false;
    let mut all: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(first), Some(file)) = (parts.next(), parts.next())
            && is_hex64(first)
        {
            if file.trim_start_matches('*') == name {
                return Some(first.to_ascii_lowercase());
            }
            named = true;
        }
        for tok in line.split(|c: char| !c.is_ascii_hexdigit()) {
            let tok = tok.to_ascii_lowercase();
            if is_hex64(&tok) && !all.contains(&tok) {
                all.push(tok);
            }
        }
    }
    // Adlı satırlar varsa ve ad yoksa tahmin edilmez.
    (!named && all.len() == 1).then(|| all.remove(0))
}

fn le16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// "Son sürüm" adresinin yönlendirdiği dosya; aynı sunucuda ve `https` kalmalı.
async fn latest_file(client: &reqwest::Client, url: url::Url) -> Result<url::Url, String> {
    let shown = url.to_string();
    let host = url.host_str().map(String::from);
    let resp = tokio::time::timeout(FETCH_STALL, client.get(url).send())
        .await
        .map_err(|_| format!("{shown}: yanıt gelmedi"))?
        .map_err(|e| format!("{shown}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{shown}: HTTP {}", resp.status().as_u16()));
    }
    // Gövde okunmaz; dosya birazdan özetiyle birlikte istenir.
    let last = source_url(resp.url().as_str())?;
    if last.host_str().map(String::from) != host {
        return Err(format!("{shown}: beklenmeyen sunucuya yönlendirdi"));
    }
    Ok(last)
}

/// ZIP'teki bütün dosyaları `dir`'e açar. Klasörden çıkan yol ve dışarıyı gösteren bağlantı
/// reddedilir; her dosyanın CRC-32'si denetlenir.
#[cfg(unix)]
fn unzip_all(zip: &[u8], dir: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::PermissionsExt as _;
    let mut total = 0usize;
    let mut links: Vec<(PathBuf, PathBuf)> = Vec::new();
    for e in zip_entries(zip)? {
        let rel = Path::new(&e.name);
        let safe = rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !safe || e.name.contains('\\') {
            return Err(format!("ZIP içinde geçersiz yol: {}", e.name));
        }
        let out = dir.join(rel);
        if e.name.ends_with('/') {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        let data = zip_data(zip, &e)?;
        total += data.len();
        if total > BINARY_LIMIT {
            return Err("ZIP içindeki dosyalar çok büyük".into());
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        if e.mode & 0o170_000 == 0o120_000 {
            links.push((
                out,
                PathBuf::from(std::ffi::OsStr::from_bytes(&data).to_os_string()),
            ));
            continue;
        }
        fs::write(&out, &data).map_err(|e| e.to_string())?;
        let mode = if e.mode & 0o111 != 0 { 0o700 } else { 0o600 };
        fs::set_permissions(&out, fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
    }
    // Bağlantılar en sonda: hiçbir dosya bir bağlantının üzerinden yazılmaz.
    for (at, to) in links {
        let mut depth = at
            .strip_prefix(dir)
            .map_or(0, |r| r.components().count() as i64 - 1);
        for c in to.components() {
            match c {
                std::path::Component::Normal(_) => depth += 1,
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => depth -= 1,
                _ => depth = -1,
            }
            if depth < 0 {
                return Err("ZIP içindeki bağlantı klasörün dışını gösteriyor".into());
            }
        }
        std::os::unix::fs::symlink(&to, &at).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Bellekteki ZIP'ten adı (son bileşeni) `member` olan dosyayı açar; CRC-32 denetlenir.
pub fn zip_member(zip: &[u8], member: &str) -> Result<Vec<u8>, String> {
    let e = zip_entries(zip)?
        .into_iter()
        .find(|e| !e.name.ends_with('/') && e.name.rsplit('/').next() == Some(member))
        .ok_or_else(|| format!("ZIP içinde {member} yok"))?;
    zip_data(zip, &e)
}

fn bad_zip() -> String {
    "ZIP arşivi okunamadı".to_string()
}

struct ZipEntry {
    name: String,
    method: usize,
    crc: u32,
    csize: u32,
    size: u32,
    local: usize,
    /// Unix dosya kipi (tür ve izinler); arşiv yazmadıysa 0.
    mode: u32,
}

/// Merkezî dizindeki bütün girişler.
fn zip_entries(zip: &[u8]) -> Result<Vec<ZipEntry>, String> {
    let bad = bad_zip;
    // Merkezî dizin sonu kaydı (en çok 64 KB yorumla).
    let min = zip.len().saturating_sub(22 + 0xFFFF);
    let eocd = (min..zip.len().saturating_sub(21))
        .rev()
        .find(|&i| le32(zip, i) == Some(0x0605_4b50))
        .ok_or_else(bad)?;
    let count = le16(zip, eocd + 10).ok_or_else(bad)?;
    let mut at = le32(zip, eocd + 16).ok_or_else(bad)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if le32(zip, at) != Some(0x0201_4b50) {
            return Err(bad());
        }
        let nlen = le16(zip, at + 28).ok_or_else(bad)?;
        let elen = le16(zip, at + 30).ok_or_else(bad)?;
        let clen = le16(zip, at + 32).ok_or_else(bad)?;
        let name = zip.get(at + 46..at + 46 + nlen).ok_or_else(bad)?;
        out.push(ZipEntry {
            name: String::from_utf8_lossy(name).into_owned(),
            method: le16(zip, at + 10).ok_or_else(bad)?,
            crc: le32(zip, at + 16).ok_or_else(bad)?,
            csize: le32(zip, at + 20).ok_or_else(bad)?,
            size: le32(zip, at + 24).ok_or_else(bad)?,
            local: le32(zip, at + 42).ok_or_else(bad)? as usize,
            mode: le32(zip, at + 38).ok_or_else(bad)? >> 16,
        });
        at += 46 + nlen + elen + clen;
    }
    Ok(out)
}

/// Girişin açılmış içeriği; CRC-32 denetlenir.
fn zip_data(zip: &[u8], e: &ZipEntry) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let bad = bad_zip;
    if e.csize == u32::MAX || e.size == u32::MAX || e.size as usize > BINARY_LIMIT {
        return Err("ZIP içindeki dosya çok büyük".into());
    }
    if le32(zip, e.local) != Some(0x0403_4b50) {
        return Err(bad());
    }
    let start = e.local
        + 30
        + le16(zip, e.local + 26).ok_or_else(bad)?
        + le16(zip, e.local + 28).ok_or_else(bad)?;
    let data = zip.get(start..start + e.csize as usize).ok_or_else(bad)?;
    let out = match e.method {
        0 => data.to_vec(),
        8 => {
            let mut out = Vec::with_capacity(e.size as usize);
            flate2::read::DeflateDecoder::new(data)
                .take(e.size as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|_| bad())?;
            out
        }
        _ => return Err("ZIP sıkıştırma yöntemi desteklenmiyor".into()),
    };
    if out.len() != e.size as usize || crc32fast::hash(&out) != e.crc {
        return Err("ZIP içindeki dosya bozuk (CRC tutmuyor)".into());
    }
    Ok(out)
}

/// Akış'ın kurduğu kopyanın hangi indirmeden geldiğini tutan damga: "<kaynak özeti> <ikili özeti>".
fn stamp_path(kind: ToolKind, managed_dir: &Path) -> PathBuf {
    managed_dir.join(format!("{}.sha256", kind.bin_names()[0]))
}

/// Etkin kopya `source_sha` indirmesinden geliyor ve sonradan değişmemişse `true`.
fn is_current(kind: ToolKind, managed_dir: &Path, source_sha: &str) -> bool {
    let Ok(stamp) = fs::read_to_string(stamp_path(kind, managed_dir)) else {
        return false;
    };
    let mut it = stamp.split_whitespace();
    let (Some(src), Some(bin)) = (it.next(), it.next()) else {
        return false;
    };
    let Ok(bytes) = fs::read(managed_dir.join(kind.bin_names()[0])) else {
        return false;
    };
    src == source_sha && hex::encode(Sha256::digest(&bytes)) == bin
}

/// Yalnızca `https`; düz `http` yalnızca bu bilgisayara (testlerdeki yerel sunucu).
fn source_url(raw: &str) -> Result<url::Url, String> {
    let u = url::Url::parse(raw).map_err(|_| format!("geçersiz adres: {raw}"))?;
    let loopback = match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(d)) => d == "localhost",
        None => false,
    };
    match u.scheme() {
        "https" => Ok(u),
        "http" if loopback => Ok(u),
        _ => Err("yardımcı araçlar yalnızca https üzerinden indirilir".into()),
    }
}

pub(super) async fn fetch_limited(
    client: &reqwest::Client,
    url: url::Url,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let resp = send(client.get(url.clone()), &url, FETCH_STALL).await?;
    read_body(resp, &url, limit, FETCH_STALL, &|_, _| ()).await
}

async fn send(
    req: reqwest::RequestBuilder,
    url: &url::Url,
    stall: std::time::Duration,
) -> Result<reqwest::Response, String> {
    tokio::time::timeout(stall, req.send())
        .await
        .map_err(|_| format!("{url}: yanıt gelmedi"))?
        .map_err(|e| format!("{url}: {e}"))
}

/// Dosyayı parça parça alır; sunucu parça vermiyorsa ya da parçalar sürekli kopuyorsa tek
/// bağlantıyla baştan. Bütünlüğü çağıran SHA-256 ile denetler.
///
/// Her istemcinin kendi bağlantısı vardır (HTTP/2 bir istemcinin isteklerini tek bağlantıda
/// toplar): donan bağlantı yalnızca kendi parçasını etkiler.
async fn fetch_file(
    clients: &[reqwest::Client],
    url: url::Url,
    limit: usize,
    kind: ToolKind,
) -> Result<Vec<u8>, String> {
    let client = &clients[0];
    let note = |done, total| note_install(kind, done, total);
    let first = send(
        client.get(url.clone()).header("Range", "bytes=0-0"),
        &url,
        FETCH_STALL,
    )
    .await?;
    let total = match first.status().as_u16() {
        206 => range_total(&first),
        _ => return read_body(first, &url, limit, FETCH_STALL, &note).await,
    };
    // Yönlendirme bir kez izlenir; parçalar son adresten istenir.
    let at = first.url().clone();
    drop(first);
    if let Some(total) = total {
        if total > limit as u64 {
            return Err(format!("{url}: dosya beklenenden büyük"));
        }
        match fetch_parts(clients, &at, total, kind).await {
            Ok(body) => return Ok(body),
            Err(e) => log::warn!("parçalı indirme olmadı, tek bağlantıyla deneniyor: {e}"),
        }
    }
    let resp = send(client.get(url.clone()), &url, FETCH_STALL).await?;
    read_body(resp, &url, limit, FETCH_STALL, &note).await
}

/// `Content-Range: bytes 0-0/<toplam>`.
fn range_total(r: &reqwest::Response) -> Option<u64> {
    let v = r.headers().get("content-range")?.to_str().ok()?;
    v.rsplit_once('/')?.1.trim().parse().ok()
}

async fn fetch_parts(
    clients: &[reqwest::Client],
    url: &url::Url,
    total: u64,
    kind: ToolKind,
) -> Result<Vec<u8>, String> {
    let done = Arc::new(AtomicU64::new(0));
    note_install(kind, 0, Some(total));
    let jobs: Vec<_> = (0..total.div_ceil(PART))
        .map(|i| {
            let (clients, url, done) = (clients.to_vec(), url.clone(), done.clone());
            let (from, to) = (i * PART, ((i + 1) * PART).min(total) - 1);
            async move {
                let mut last = String::new();
                for attempt in 0..5u32 {
                    let client = &clients[(i as usize + attempt as usize) % clients.len()];
                    tokio::time::sleep(std::time::Duration::from_millis(400) * attempt).await;
                    let before = AtomicU64::new(0);
                    let got = |n: u64| {
                        before.fetch_add(n, Ordering::Relaxed);
                        note_install(kind, done.fetch_add(n, Ordering::Relaxed) + n, Some(total));
                    };
                    match fetch_part(client, &url, from, to, &got).await {
                        Ok(b) => return Ok(b),
                        Err(e) => last = e,
                    }
                    done.fetch_sub(before.load(Ordering::Relaxed), Ordering::Relaxed);
                }
                Err(last)
            }
        })
        .collect();
    let mut parts = futures_util::stream::iter(jobs).buffered(PARTS_AT_ONCE);
    let mut out = Vec::with_capacity(total as usize);
    while let Some(p) = parts.next().await {
        out.extend_from_slice(&p?);
    }
    Ok(out)
}

async fn fetch_part(
    client: &reqwest::Client,
    url: &url::Url,
    from: u64,
    to: u64,
    got: &(dyn Fn(u64) + Sync),
) -> Result<Vec<u8>, String> {
    let req = client
        .get(url.clone())
        .header("Range", format!("bytes={from}-{to}"));
    let resp = send(req, url, PART_STALL).await?;
    let starts = resp
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with(&format!("bytes {from}-")));
    if resp.status().as_u16() != 206 || !starts {
        return Err(format!("{url}: HTTP {}", resp.status().as_u16()));
    }
    let want = (to - from + 1) as usize;
    let seen = AtomicU64::new(0);
    let body = read_body(resp, url, want, PART_STALL, &|n, _| {
        got(n - seen.swap(n, Ordering::Relaxed));
    })
    .await?;
    if body.len() != want {
        return Err(format!("{url}: parça yarım kaldı"));
    }
    Ok(body)
}

/// Gövdeyi `limit` baytı aşmadan okur; her parçada (inen, toplam) bildirilir.
async fn read_body(
    mut resp: reqwest::Response,
    shown: &url::Url,
    limit: usize,
    stall: std::time::Duration,
    note: &(dyn Fn(u64, Option<u64>) + Sync),
) -> Result<Vec<u8>, String> {
    let total = resp.content_length();
    if !resp.status().is_success() {
        return Err(format!("{shown}: HTTP {}", resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > limit as u64) {
        return Err(format!("{shown}: dosya beklenenden büyük"));
    }
    let mut out = Vec::new();
    loop {
        let chunk = tokio::time::timeout(stall, resp.chunk())
            .await
            .map_err(|_| format!("{shown}: indirme durdu"))?
            .map_err(|e| format!("{shown}: {e}"))?;
        let Some(chunk) = chunk else { break };
        if out.len() + chunk.len() > limit {
            return Err(format!("{shown}: dosya beklenenden büyük"));
        }
        out.extend_from_slice(&chunk);
        note(out.len() as u64, total);
    }
    Ok(out)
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

    /// Akış'ın kurduğu araçlar veri klasöründe (`akis.db`'nin yanında) durur; bellek içi depoda
    /// (testler) indirme klasörüne düşülür.
    pub fn tools_managed_dir(&self) -> PathBuf {
        let base = self
            .store
            .path()
            .and_then(Path::parent)
            .map_or_else(|| self.default_dir(), Path::to_path_buf);
        managed_tools_dir(&base)
    }

    /// Aracı resmî kaynağından indirir (yoksa kurar, eskiyse günceller).
    pub async fn update_tool(&self, kind: ToolKind) -> Result<ToolUpdate, ManagerError> {
        let src = official_source(kind).ok_or_else(|| {
            let hint = install_hint(kind)
                .map(|h| format!(" Kurmak için: {h}"))
                .unwrap_or_default();
            ManagerError::Refused(format!(
                "{} için Akış'ın güvenle indirebileceği resmî bir kaynak yok.{hint}",
                kind.display_name()
            ))
        })?;
        self.update_tool_from(kind, &src).await
    }

    /// `src`'den indirir: önce özet listesi, sonra dosya; özet tutmazsa hiçbir şey yazılmaz.
    /// Yeni kopya bu bilgisayarda çalışmazsa (sürüm sorulamazsa) önceki kopyaya dönülür.
    pub async fn update_tool_from(
        &self,
        kind: ToolKind,
        src: &ToolSource,
    ) -> Result<ToolUpdate, ManagerError> {
        let refused = ManagerError::Refused;
        let busy = || {
            refused(format!(
                "{} şu an kullanımda; işlem bitince tekrar deneyin.",
                kind.display_name()
            ))
        };
        if is_tool_in_use(kind) {
            return Err(busy());
        }
        let mut file_url = source_url(&src.url).map_err(refused)?;
        let lock = install_lock(kind);
        let _one = lock.lock().await;
        let _mark = InstallMark::new(kind);
        let plain = file_url.scheme() == "http" || src.sums_url.starts_with("http:");
        let client = self.network().client_with(plain, &[], None)?;
        let sums_url = if src.follow_latest {
            // Özet ile dosya aynı sürümden olsun: yönlendirme bir kez çözülür, ikisi de oradan.
            file_url = latest_file(&client, file_url).await.map_err(refused)?;
            let mut s = file_url.clone();
            s.set_path(&format!("{}.sha256", file_url.path()));
            s
        } else {
            source_url(&src.sums_url).map_err(refused)?
        };

        let sums = fetch_limited(&client, sums_url, SUMS_LIMIT)
            .await
            .map_err(refused)?;
        let expected = parse_sums(&String::from_utf8_lossy(&sums), &src.sums_name)
            .ok_or_else(|| refused(format!("özet listesinde {} yok", src.sums_name)))?;
        let mdir = self.tools_managed_dir();
        let target = mdir.join(kind.bin_names()[0]);
        if is_current(kind, &mdir, &expected) {
            return Ok(ToolUpdate {
                kind,
                outcome: UpdateOutcome::UpToDate,
                path: target.to_string_lossy().into_owned(),
                version: probe_tool_version(kind, &target),
                sha256: expected,
            });
        }

        let clients = (0..PARTS_AT_ONCE)
            .map(|_| self.network().client_with(plain, &[], None))
            .collect::<Result<Vec<_>, _>>()?;
        let body = fetch_file(&clients, file_url, BINARY_LIMIT, kind)
            .await
            .map_err(refused)?;
        verify_sha256_bytes(&body, &expected).map_err(refused)?;
        let bin = match &src.zip_member {
            Some(member) => zip_member(&body, member).map_err(refused)?,
            None => body.clone(),
        };
        if is_tool_in_use(kind) {
            return Err(busy());
        }
        let had_old = target.is_file();
        let path = match &src.zip_member {
            Some(main) if src.zip_dir => {
                install_folder(kind, &mdir, &body, main, &expected).map_err(refused)?
            }
            _ => install_bytes(kind, &mdir, &bin).map_err(refused)?,
        };
        let Some(version) = probe_tool_version(kind, &path) else {
            if had_old {
                let _ = rollback_binary(kind, &mdir);
                // Geri alma çalışmayan kopyayı `.prev` yaptı; ona dönülmesin.
                let _ = fs::remove_file(mdir.join(format!("{}.prev", kind.bin_names()[0])));
            } else {
                let _ = fs::remove_file(&path);
            }
            return Err(refused(format!(
                "İndirilen {} bu bilgisayarda çalışmadı; önceki durum korundu.",
                kind.display_name()
            )));
        };
        drop_old_folders(kind, &mdir);
        let bin_sha = hex::encode(Sha256::digest(&bin));
        let _ = fs::write(stamp_path(kind, &mdir), format!("{expected} {bin_sha}\n"));
        Ok(ToolUpdate {
            kind,
            outcome: if had_old {
                UpdateOutcome::Updated
            } else {
                UpdateOutcome::Installed
            },
            path: path.to_string_lossy().into_owned(),
            version: Some(version),
            sha256: expected,
        })
    }

    /// Kendiliğinden güncelleme (ayarda açıksa; varsayılan kapalı): yalnızca Akış'ın kendi
    /// kurduğu araçlar, günde en çok bir kez; ölçülü bağlantıda atlanabilir. Yeni araç kurmaz.
    pub async fn auto_update_tools(&self) -> Vec<(ToolKind, Result<ToolUpdate, String>)> {
        let cfg = self.tools_config();
        if !cfg.auto_update || (cfg.skip_update_on_metered && self.metered_status().is_metered) {
            return Vec::new();
        }
        let now = jiff::Timestamp::now().as_second();
        let last = self
            .store
            .setting::<i64>(AUTO_UPDATE_KEY)
            .ok()
            .flatten()
            .unwrap_or(0);
        // Eski, her açılışta saniyeler harcayan tek dosyalık yt-dlp beklemeden klasör sürümüne geçer.
        if now - last < AUTO_UPDATE_EVERY_SECS && !self.slow_ytdlp() {
            return Vec::new();
        }
        let _ = self.store.set_setting(AUTO_UPDATE_KEY, &now);
        let mdir = self.tools_managed_dir();
        let mut out = Vec::new();
        for kind in [
            ToolKind::YtDlp,
            ToolKind::JsRuntime,
            ToolKind::Ffmpeg,
            ToolKind::Ffprobe,
        ] {
            let managed = find_tool(kind, &cfg, Some(&mdir)).is_some_and(|(_, s)| s == "managed");
            if !managed {
                continue;
            }
            let r = self.update_tool(kind).await.map_err(|e| e.to_string());
            match &r {
                Ok(u) => log::info!("yardımcı araç {}: {:?}", kind.display_name(), u.outcome),
                Err(e) => log::warn!("yardımcı araç {} güncellenemedi: {e}", kind.display_name()),
            }
            out.push((kind, r));
        }
        out
    }

    /// Akış'ın kurduğu yt-dlp tek dosyalık mı (klasör sürümü varken)?
    fn slow_ytdlp(&self) -> bool {
        let src = official_source_for(
            ToolKind::YtDlp,
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        let at = self
            .tools_managed_dir()
            .join(ToolKind::YtDlp.bin_names()[0]);
        src.is_some_and(|s| s.zip_dir) && at.is_file() && !at.is_symlink()
    }

    pub fn inspect_tools(&self) -> Vec<ToolStatus> {
        self.tool_status(true)
    }

    /// Araçların yalnızca yerleri; hiçbiri çalıştırılmaz, hemen döner.
    pub fn present_tools(&self) -> Vec<ToolStatus> {
        self.tool_status(false)
    }

    fn tool_status(&self, versions_too: bool) -> Vec<ToolStatus> {
        let cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        const KINDS: [ToolKind; 5] = [
            ToolKind::YtDlp,
            ToolKind::Ffmpeg,
            ToolKind::Ffprobe,
            ToolKind::GalleryDl,
            ToolKind::JsRuntime,
        ];
        // Her sürüm sorgusu bir süreç açar; art arda değil birlikte sorulur.
        let mut versions: Vec<_> = KINDS
            .into_iter()
            .map(|k| {
                let bin = find_tool(k, &cfg, Some(&mdir))
                    .filter(|_| versions_too)
                    .map(|(p, _)| p);
                (
                    k,
                    bin.map(|b| std::thread::spawn(move || cached_version(k, &b))),
                )
            })
            .collect();
        KINDS
            .into_iter()
            .map(|kind| {
                let found = find_tool(kind, &cfg, Some(&mdir));
                let bin_name = kind.bin_names()[0];
                let can_rollback = mdir.join(format!("{bin_name}.prev")).is_file();
                let version = versions
                    .iter_mut()
                    .find(|(k, _)| *k == kind)
                    .and_then(|(_, h)| h.take())
                    .and_then(|h| h.join().ok().flatten());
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
                    updatable: official_source(kind).is_some(),
                    hint: install_hint(kind).map(String::from),
                }
            })
            .collect()
    }
}
