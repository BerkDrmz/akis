//! Elle eklenen indirmelerde varsayılan tarayıcının güncel User-Agent'ı (A15).
//!
//! macOS: Launch Services'te `https` işleyicisi olan uygulama ve `Info.plist` sürümü okunur;
//! Safari, Chrome, Edge, Brave, Arc, Vivaldi, Opera ve Firefox için o sürümün UA'sı kurulur.
//! Bulunamazsa ya da başka sistemlerde güncel bir Chrome UA'sı kullanılır.

#[cfg(target_os = "macos")]
use std::process::Command;
use std::sync::OnceLock;

/// Tarayıcı bulunamazsa.
pub const FALLBACK_CHROME_MAJOR: u32 = 143;

const MAC: &str = "Macintosh; Intel Mac OS X 10_15_7";

fn chrome(platform: &str, major: u32) -> String {
    format!(
        "Mozilla/5.0 ({platform}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    )
}

fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        MAC
    } else if cfg!(windows) {
        "Windows NT 10.0; Win64; x64"
    } else {
        "X11; Linux x86_64"
    }
}

fn major(v: &str) -> Option<u32> {
    v.split('.').next()?.trim().parse().ok()
}

/// Paket kimliği ve sürümden UA (yalnızca macOS biçimi).
/// `version` uygulamanın `CFBundleShortVersionString`'i, `build` `CFBundleVersion`'ı.
pub fn user_agent_for(bundle_id: &str, version: &str, build: &str) -> Option<String> {
    let id = bundle_id.to_ascii_lowercase();
    let m = major(version);
    Some(match id.as_str() {
        "com.apple.safari" | "com.apple.safaritechnologypreview" => {
            let mut parts = version.split('.');
            let v = match (parts.next(), parts.next()) {
                (Some(a), Some(b)) => format!("{a}.{b}"),
                (Some(a), None) => a.to_string(),
                _ => return None,
            };
            format!(
                "Mozilla/5.0 ({MAC}) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{v} Safari/605.1.15"
            )
        }
        "org.mozilla.firefox" | "org.mozilla.firefoxdeveloperedition" | "org.mozilla.nightly" => {
            let m = m?;
            format!(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:{m}.0) Gecko/20100101 Firefox/{m}.0"
            )
        }
        "com.google.chrome" | "com.google.chrome.beta" | "com.google.chrome.canary" => {
            chrome(MAC, m?)
        }
        "com.microsoft.edgemac" | "com.microsoft.edgemac.beta" => {
            let m = m?;
            format!("{} Edg/{m}.0.0.0", chrome(MAC, m))
        }
        // Brave'in gösterilen sürümü kendi numarası; Chromium sürümü yapı numarasının başında.
        "com.brave.browser" => chrome(
            MAC,
            major(build)
                .filter(|&b| b >= 100)
                .or(m.filter(|&v| v >= 100))?,
        ),
        // Sürümü Chromium'la ilgisiz olan Chromium tabanlılar: güncel Chrome gibi görünür.
        "company.thebrowser.browser" | "com.vivaldi.vivaldi" | "com.operasoftware.opera" => {
            chrome(MAC, FALLBACK_CHROME_MAJOR)
        }
        _ => return None,
    })
}

/// Bulunamazsa kullanılan UA.
pub fn fallback() -> String {
    chrome(platform(), FALLBACK_CHROME_MAJOR)
}

/// Varsayılan tarayıcının UA'sı (süreç boyunca bir kez bulunur).
pub fn default_user_agent() -> String {
    static UA: OnceLock<String> = OnceLock::new();
    UA.get_or_init(|| detect().unwrap_or_else(fallback)).clone()
}

pub(crate) fn prewarm() {
    #[cfg(target_os = "macos")]
    {
        static START: std::sync::Once = std::sync::Once::new();
        START.call_once(|| {
            // İş parçacığı açılamazsa ilk istek aynı değeri kendisi bulur.
            let _ = std::thread::Builder::new().spawn(default_user_agent);
        });
    }
}

#[cfg(target_os = "macos")]
fn detect() -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let plist = std::path::Path::new(&home)
        .join("Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist");
    let id = handler(&plist).unwrap_or_else(|| "com.apple.safari".into());
    let app = app_path(&id)?;
    let info = app.join("Contents/Info.plist");
    let read = |key: &str| {
        let out = Command::new("plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(&info)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let version = read("CFBundleShortVersionString")?;
    let build = read("CFBundleVersion").unwrap_or_default();
    user_agent_for(&id, &version, &build)
}

#[cfg(target_os = "macos")]
fn handler(plist: &std::path::Path) -> Option<String> {
    let out = Command::new("plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(plist)
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("LSHandlers")?
        .as_array()?
        .iter()
        .find(|h| h.get("LSHandlerURLScheme").and_then(|s| s.as_str()) == Some("https"))?
        .get("LSHandlerRoleAll")?
        .as_str()
        .map(str::to_string)
}

#[cfg(target_os = "macos")]
fn app_path(id: &str) -> Option<std::path::PathBuf> {
    if id.eq_ignore_ascii_case("com.apple.safari") {
        for p in [
            "/Applications/Safari.app",
            "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
        ] {
            if std::path::Path::new(p).exists() {
                return Some(p.into());
            }
        }
    }
    // Kimlik tırnak içine girdiği için yalnızca güvenli karakterlere izin verilir.
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    let out = Command::new("mdfind")
        .arg(format!("kMDItemCFBundleIdentifier == '{id}'"))
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(std::path::PathBuf::from)
        .find(|p| p.extension().is_some_and(|e| e == "app") && p.exists())
}

#[cfg(not(target_os = "macos"))]
fn detect() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_user_agents_from_versions() {
        assert_eq!(
            user_agent_for("com.google.Chrome", "142.0.7444.60", "7444.60").unwrap(),
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36"
        );
        assert!(
            user_agent_for("com.apple.Safari", "26.2", "21623")
                .unwrap()
                .contains("Version/26.2 Safari/605.1.15")
        );
        assert!(
            user_agent_for("org.mozilla.firefox", "145.0.1", "")
                .unwrap()
                .ends_with("rv:145.0) Gecko/20100101 Firefox/145.0")
        );
        assert!(
            user_agent_for("com.microsoft.edgemac", "142.0.3595.53", "")
                .unwrap()
                .ends_with("Chrome/142.0.0.0 Safari/537.36 Edg/142.0.0.0")
        );
        assert!(
            user_agent_for("com.brave.Browser", "1.85.111", "142.1.85.111")
                .unwrap()
                .contains("Chrome/142.0.0.0")
        );
        assert!(user_agent_for("com.example.unknown", "1.0", "").is_none());
        assert!(default_user_agent().starts_with("Mozilla/5.0 ("));
    }
}
