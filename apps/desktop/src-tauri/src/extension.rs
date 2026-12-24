//! Akış'ın içinde gelen tarayıcı uzantısı.
//!
//! Uzantı mağazada olmadığı için dosyaları uygulamanın içinde taşınır ve kullanıcı bir tarayıcıyı
//! bağlamak isteyince veri klasöründeki `uzanti/<aile>` altına yazılır; tarayıcı onu oradan yükler.
//! Manifestteki `key` sabit olduğundan Chromium her bilgisayarda aynı kimliği (`CHROMIUM_ID`)
//! verir; köprü yalnızca o kimliği tanır.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::browsers::BrowserFamily;

/// `manifests/chromium.json` içindeki `key`'den türeyen kimlik (`test.mjs` denetler).
pub const CHROMIUM_ID: &str = "jcjnabfnhnlggfafbfmjhoaffefifhbk";

macro_rules! ext {
    ($p:literal) => {
        include_bytes!(concat!("../../../../extensions/akis-browser/", $p))
    };
}

const SHARED: &[(&str, &[u8])] = &[
    ("shared.js", ext!("src/shared.js")),
    ("background.js", ext!("src/background.js")),
    ("content.js", ext!("src/content.js")),
    ("scan.js", ext!("src/scan.js")),
    ("popup.html", ext!("src/popup.html")),
    ("popup.css", ext!("src/popup.css")),
    ("popup.js", ext!("src/popup.js")),
    ("icons/icon-32.png", ext!("icons/icon-32.png")),
    ("icons/icon-128.png", ext!("icons/icon-128.png")),
];
const CHROMIUM_MANIFEST: &[u8] = ext!("manifests/chromium.json");
const FIREFOX_MANIFEST: &[u8] = ext!("manifests/firefox.json");

fn parts(family: BrowserFamily) -> Option<(&'static str, &'static [u8])> {
    match family {
        BrowserFamily::Chromium => Some(("chromium", CHROMIUM_MANIFEST)),
        BrowserFamily::Firefox => Some(("firefox", FIREFOX_MANIFEST)),
        BrowserFamily::Safari => None,
    }
}

/// Bu Akış'la gelen uzantının sürümü.
pub fn version() -> String {
    serde_json::from_slice::<serde_json::Value>(CHROMIUM_MANIFEST)
        .ok()
        .and_then(|v| v.get("version")?.as_str().map(String::from))
        .unwrap_or_default()
}

pub fn folder(family: BrowserFamily) -> Option<PathBuf> {
    let (name, _) = parts(family)?;
    Some(crate::crash::data_dir()?.join("uzanti").join(name))
}

fn write_to(dir: &Path, manifest: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("icons"))?;
    // Manifest en son: yarıda kalan yazım yeni sürüm gibi görünmesin.
    for (name, bytes) in SHARED.iter().chain([&("manifest.json", manifest)]) {
        let to = dir.join(name);
        if std::fs::read(&to).is_ok_and(|old| old == *bytes) {
            continue;
        }
        std::fs::write(&to, bytes)?;
    }
    Ok(())
}

/// Uzantı dosyalarını veri klasörüne yazar; tarayıcıya yüklenecek klasörü döner.
pub fn unpack(family: BrowserFamily) -> Result<PathBuf, String> {
    let (_, manifest) = parts(family).ok_or("Bu tarayıcı için uzantı yok")?;
    let dir = folder(family).ok_or("Veri klasörü bulunamadı")?;
    write_to(&dir, manifest).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Akış güncellenince daha önce yazılmış uzantı klasörleri de yenilenir. Hiç yazılmamışsa dokunmaz.
pub fn refresh_unpacked() {
    for family in [BrowserFamily::Chromium, BrowserFamily::Firefox] {
        if folder(family).is_some_and(|d| d.join("manifest.json").is_file())
            && let Err(e) = unpack(family)
        {
            log::warn!(target: "akis", "tarayıcı uzantısı yenilenemedi: {e}");
        }
    }
}

/// Safari uzantısının kimliği (`extensions/akis-browser/safari/Info.plist`).
#[cfg(target_os = "macos")]
const SAFARI_ID: &str = "local.akis.downloads.safari";

/// Safari uzantısı Akış.app'in içinde mi? Paketlenmemiş geliştirme derlemesinde yoktur.
pub fn safari_bundled() -> bool {
    cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|exe| {
            exe.parent()
                .and_then(Path::parent)
                .is_some_and(|c| c.join("PlugIns/AkisSafari.appex").is_dir())
        })
}

fn safari_mark() -> Option<PathBuf> {
    Some(crate::crash::data_dir()?.join("uzanti").join("safari"))
}

/// Kullanıcı Safari'yi bağlamak istedi ya da uzantı oradan zaten ses verdi.
pub fn safari_wanted() -> bool {
    linked("safari").is_some() || safari_mark().is_some_and(|f| f.is_file())
}

pub fn want_safari(on: bool) -> Result<(), String> {
    let f = safari_mark().ok_or("Veri klasörü bulunamadı")?;
    if on {
        std::fs::create_dir_all(f.parent().unwrap_or(&f))
            .and_then(|()| std::fs::write(&f, b""))
            .map_err(|e| e.to_string())
    } else {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// Safari → Ayarlar → Uzantılar'ı Akış seçili olarak açar; bulamazsa yalnızca Safari açılır.
/// Ana iş parçacığında çağrılmalı.
#[cfg(target_os = "macos")]
pub fn open_safari_settings() {
    use objc2::runtime::AnyClass;
    use objc2_foundation::{NSError, NSString};

    #[link(name = "SafariServices", kind = "framework")]
    unsafe extern "C" {}

    let open = || {
        let _ = std::process::Command::new("open")
            .args(["-a", "Safari"])
            .spawn();
    };
    let Some(cls) = AnyClass::get(c"SFSafariApplication") else {
        return open();
    };
    let done = block2::RcBlock::new(move |err: *mut NSError| {
        // SAFETY: SafariServices ya `nil` ya da geçerli bir NSError verir.
        if let Some(e) = unsafe { err.as_ref() } {
            log::warn!(target: "akis", "Safari uzantı ayarları açılamadı: {}", e.localizedDescription());
            open();
        }
    });
    let id = NSString::from_str(SAFARI_ID);
    // SAFETY: belgelenmiş sınıf yöntemi; blok çağrı bitene kadar çerçevece tutulur.
    let () = unsafe {
        objc2::msg_send![cls, showPreferencesForExtensionWithIdentifier: &*id, completionHandler: &*done]
    };
}

/// Safari uzantısı Akış'ı komut satırı seçeneği veremeden açar; "penceresiz" isteğini bu işaret
/// dosyasıyla bildirir (`SafariWebExtensionHandler.swift`). Bir kez okunur, bayatsa yok sayılır.
pub fn take_quiet_launch() -> bool {
    let Some(f) = crate::crash::data_dir().map(|d| d.join("sessiz-acilis")) else {
        return false;
    };
    let fresh = std::fs::metadata(&f)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 30));
    std::fs::remove_file(&f).is_ok() && fresh
}

/// Uzantısı en az bir kez ses vermiş tarayıcılar ve sürümleri. Diskte durur: Akış yeniden açılınca
/// bağlı bir tarayıcı "bağlı değil" görünmesin.
struct Links {
    file: Option<PathBuf>,
    seen: BTreeMap<String, String>,
}

impl Links {
    fn load(file: Option<PathBuf>) -> Self {
        let seen = file
            .as_deref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { file, seen }
    }

    fn save(&self) {
        if let Some(f) = &self.file
            && let Some(d) = f.parent()
            && std::fs::create_dir_all(d).is_ok()
            && let Ok(b) = serde_json::to_vec(&self.seen)
        {
            let _ = std::fs::write(f, b);
        }
    }

    /// Yeni bir tarayıcı ya da sürümse `true`.
    fn saw(&mut self, browser: &str, version: &str) -> bool {
        let id: String = browser
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(32)
            .collect();
        let version: String = version.chars().take(24).collect();
        if id.is_empty() || self.seen.get(&id) == Some(&version) || self.seen.len() >= 32 {
            return false;
        }
        self.seen.insert(id, version);
        self.save();
        true
    }

    fn forget(&mut self, browser: &str) {
        if self.seen.remove(browser).is_some() {
            self.save();
        }
    }
}

static LINKS: LazyLock<Mutex<Links>> = LazyLock::new(|| {
    let file = crate::crash::data_dir().map(|d| d.join("uzanti").join("bagli.json"));
    Mutex::new(Links::load(file))
});

pub fn saw(browser: &str, version: &str) -> bool {
    LINKS.lock().unwrap().saw(browser, version)
}

pub fn forget(browser: &str) {
    LINKS.lock().unwrap().forget(browser);
}

/// Bu tarayıcıdaki uzantının sürümü; hiç ses vermediyse `None`.
pub fn linked(browser: &str) -> Option<String> {
    LINKS.lock().unwrap().seen.get(browser).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacked_extension_is_complete_and_refreshed_in_place() {
        let dir = std::env::temp_dir().join(format!("akis-uzanti-{}", std::process::id()));
        write_to(&dir, CHROMIUM_MANIFEST).unwrap();
        let m: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m["version"], version());
        assert!(m["key"].as_str().is_some_and(|k| k.len() > 100));
        // Manifestin andığı her dosya gerçekten var.
        let mut named = vec![
            m["background"]["service_worker"].as_str().unwrap(),
            m["action"]["default_popup"].as_str().unwrap(),
        ];
        named.extend(
            m["icons"]
                .as_object()
                .unwrap()
                .values()
                .filter_map(|v| v.as_str()),
        );
        for f in named {
            assert!(dir.join(f).is_file(), "{f}");
        }
        std::fs::write(dir.join("popup.js"), "eski").unwrap();
        write_to(&dir, CHROMIUM_MANIFEST).unwrap();
        assert_ne!(std::fs::read(dir.join("popup.js")).unwrap(), b"eski");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn links_survive_a_restart_and_are_new_only_once() {
        let file = std::env::temp_dir().join(format!("akis-bagli-{}.json", std::process::id()));
        let mut l = Links::load(Some(file.clone()));
        assert!(l.saw("chrome", "1.0"));
        assert!(!l.saw("chrome", "1.0"));
        assert!(!l.saw("", "1.0"));
        assert!(l.saw("chrome", "1.1"));
        let mut again = Links::load(Some(file.clone()));
        assert_eq!(again.seen.get("chrome").map(String::as_str), Some("1.1"));
        again.forget("chrome");
        assert!(Links::load(Some(file.clone())).seen.is_empty());
        std::fs::remove_file(file).unwrap();
    }
}
