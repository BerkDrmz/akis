//! Taşınabilir kip (P04): programın yanında `akis-data` klasörü varsa (USB bellek senaryosu)
//! veritabanı, varsayılan indirme klasörü ve önbellek oraya yazılır; bilgisayarda iz kalmaz.
//!
//! - Veritabanı: `akis_core::default_db_path` (CLI de aynı klasörü bulur).
//! - İndirmeler: `akis-data/İndirilenler` (kullanıcı başka klasör seçebilir).
//! - Önbellek (küçük resimler): `akis-data/önbellek`.
//! - Windows: WebView2 verisi `akis-data/webview` (`WEBVIEW2_USER_DATA_FOLDER`).
//! - Site parolaları bilgisayarın anahtar deposuna yazılmaz; Akış kapanana kadar bellekte durur.
//! - Oturum açılışında başlatma kullanılamaz: program başka bilgisayarda / yolda olabilir.
//!
//! Bilinen sınır: macOS'ta WKWebView, Linux'ta WebKitGTK kendi önbelleğini kullanıcı klasörüne
//! yazar (kullanıcı verisi içermez).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Taşınabilir veri klasörü; kip kapalıysa `None`.
pub fn dir() -> Option<&'static Path> {
    DIR.get_or_init(akis_core::portable_dir).as_deref()
}

/// `main`'in başında, iş parçacıkları başlamadan çağrılır.
pub fn prepare() {
    #[cfg(windows)]
    if let Some(d) = dir() {
        // SAFETY: henüz başka iş parçacığı yok; WebView2 ortam değişkenini okur.
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", d.join("webview")) };
    }
    #[cfg(not(windows))]
    let _ = dir();
}

fn sub(name: &str) -> Option<PathBuf> {
    let d = dir()?.join(name);
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// Taşınabilir kipte varsayılan indirme klasörü.
pub fn downloads() -> Option<PathBuf> {
    sub("İndirilenler")
}

/// Taşınabilir kipte önbellek klasörü.
pub fn cache() -> Option<PathBuf> {
    sub("önbellek")
}

/// macOS karantinadaki uygulamayı rastgele, salt okunur bir yoldan çalıştırır (App
/// Translocation); o zaman `akis-data` bulunamaz.
pub fn translocated() -> bool {
    cfg!(target_os = "macos")
        && std::env::current_exe()
            .ok()
            .is_some_and(|p| p.to_string_lossy().contains("/AppTranslocation/"))
}

#[derive(Serialize)]
pub struct PortableInfo {
    /// Taşınabilir veri klasörü; kip kapalıysa yok.
    dir: Option<PathBuf>,
    /// macOS uygulamayı geçici bir yoldan çalıştırıyor; taşınabilir kip bulunamaz.
    translocated: bool,
}

#[tauri::command]
pub fn portable_info() -> PortableInfo {
    PortableInfo {
        dir: dir().map(Path::to_path_buf),
        translocated: translocated(),
    }
}
