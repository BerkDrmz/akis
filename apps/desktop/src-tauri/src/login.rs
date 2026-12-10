//! Oturum açılışında başlatma (P01).
//!
//! - macOS 13+: `SMAppService` ajanı. Paketteki `Contents/Library/LaunchAgents/…login.plist`
//!   Akış'ı `/startup` ile başlatır; böylece pencere açılmaz. Eski LaunchAgent dosyası yazılmaz.
//! - Linux: XDG autostart (`~/.config/autostart/local.akis.downloads.desktop`).
//! - Windows: geçerli kullanıcının `Run` kaydı.
//!
//! Durumun tek kaynağı işletim sistemidir; ayar olarak ayrıca saklanmaz. Kullanıcı öğeyi sistem
//! ayarlarından kapatırsa pencere bunu olduğu gibi gösterir.

use serde::Serialize;
use tauri::AppHandle;

use crate::lang::{self, t};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum LoginItem {
    On,
    Off,
    /// macOS kaydetti ama kullanıcı Sistem Ayarları'nda izin vermedi ya da kapattı.
    NeedsApproval,
    /// Bu derlemede yapılamaz; neden kullanıcıya gösterilir.
    Unavailable {
        reason: String,
    },
}

#[cfg(target_os = "macos")]
mod imp {
    use super::LoginItem;
    use objc2_foundation::NSString;
    use objc2_service_management::{SMAppService, SMAppServiceStatus};

    const PLIST: &str = "local.akis.downloads.login.plist";

    fn bundled() -> bool {
        // …/Akış.app/Contents/MacOS/akis-desktop → …/Contents/Library/LaunchAgents/PLIST
        std::env::current_exe()
            .ok()
            .and_then(|e| {
                e.parent()?
                    .parent()
                    .map(|c| c.join("Library/LaunchAgents").join(PLIST))
            })
            .is_some_and(|p| p.is_file())
    }

    fn service() -> objc2::rc::Retained<SMAppService> {
        unsafe { SMAppService::agentServiceWithPlistName(&NSString::from_str(PLIST)) }
    }

    pub fn status(en: bool) -> LoginItem {
        if !bundled() {
            return LoginItem::Unavailable {
                reason: crate::lang::t(
                    en,
                    "Akış uygulama paketi olarak çalışmıyor (geliştirme kipi).",
                    "Akış is not running as an app bundle (development mode).",
                )
                .into(),
            };
        }
        match unsafe { service().status() } {
            SMAppServiceStatus::Enabled => LoginItem::On,
            SMAppServiceStatus::RequiresApproval => LoginItem::NeedsApproval,
            // Paket içinde plist var; kayıtlı olmayan ajan için macOS "bulunamadı" da diyebilir.
            _ => LoginItem::Off,
        }
    }

    pub fn set(on: bool, en: bool) -> Result<(), String> {
        if !bundled() {
            return Err(crate::lang::t(
                en,
                "Akış uygulama paketi olarak çalışmıyor.",
                "Akış is not running as an app bundle.",
            )
            .into());
        }
        let s = service();
        let r = unsafe {
            if on {
                s.registerAndReturnError()
            } else {
                s.unregisterAndReturnError()
            }
        };
        match r {
            Ok(()) => Ok(()),
            // Zaten kapalıysa kapatmak hata sayılmaz.
            Err(_) if !on && status(en) == LoginItem::Off => Ok(()),
            Err(e) => Err(e.localizedDescription().to_string()),
        }
    }

    pub fn open_settings() {
        unsafe { SMAppService::openSystemSettingsLoginItems() }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{LoginItem, desktop_entry};
    use std::path::PathBuf;

    fn file() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("autostart/local.akis.downloads.desktop"))
    }

    fn program() -> Option<String> {
        // AppImage'da çalışan dosya geçici bağlama noktasındadır; kalıcı olan AppImage'ın kendisi.
        std::env::var("APPIMAGE")
            .ok()
            .filter(|p| !p.is_empty())
            .or_else(|| Some(std::env::current_exe().ok()?.to_string_lossy().into_owned()))
    }

    pub fn status(en: bool) -> LoginItem {
        match file() {
            Some(f) if f.is_file() => LoginItem::On,
            Some(_) => LoginItem::Off,
            None => LoginItem::Unavailable {
                reason: crate::lang::t(
                    en,
                    "Ayar klasörü bulunamadı.",
                    "Settings folder not found.",
                )
                .into(),
            },
        }
    }

    pub fn set(on: bool, en: bool) -> Result<(), String> {
        let f = file().ok_or_else(|| {
            crate::lang::t(en, "ayar klasörü bulunamadı", "settings folder not found")
        })?;
        if !on {
            return match std::fs::remove_file(&f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let exe = program().ok_or_else(|| {
            crate::lang::t(en, "uygulamanın yolu bulunamadı", "app path not found")
        })?;
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&f, desktop_entry(&exe)).map_err(|e| e.to_string())
    }

    pub fn open_settings() {}
}

#[cfg(target_os = "windows")]
mod imp {
    use super::LoginItem;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Akis";
    const NO_WINDOW: u32 = 0x0800_0000;

    fn reg(args: &[&str]) -> std::io::Result<bool> {
        Command::new("reg")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(NO_WINDOW)
            .status()
            .map(|s| s.success())
    }

    pub fn status(_en: bool) -> LoginItem {
        match reg(&["query", KEY, "/v", NAME]) {
            Ok(true) => LoginItem::On,
            Ok(false) => LoginItem::Off,
            Err(e) => LoginItem::Unavailable {
                reason: e.to_string(),
            },
        }
    }

    pub fn set(on: bool, en: bool) -> Result<(), String> {
        let ok = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\" /startup", exe.display());
            reg(&[
                "add",
                KEY,
                "/v",
                NAME,
                "/t",
                "REG_SZ",
                "/d",
                value.as_str(),
                "/f",
            ])
        } else if status(en) == LoginItem::Off {
            return Ok(());
        } else {
            reg(&["delete", KEY, "/v", NAME, "/f"])
        };
        match ok {
            Ok(true) => Ok(()),
            Ok(false) => Err(crate::lang::t(
                en,
                "kayıt defterine yazılamadı",
                "could not write to the registry",
            )
            .into()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn open_settings() {
        let _ = Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:startupapps"])
            .creation_flags(NO_WINDOW)
            .spawn();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod imp {
    use super::LoginItem;
    pub fn status(en: bool) -> LoginItem {
        LoginItem::Unavailable {
            reason: crate::lang::t(
                en,
                "Bu işletim sisteminde desteklenmiyor.",
                "Not supported on this operating system.",
            )
            .into(),
        }
    }
    pub fn set(_: bool, en: bool) -> Result<(), String> {
        Err(crate::lang::t(en, "desteklenmiyor", "not supported").into())
    }
    pub fn open_settings() {}
}

/// XDG autostart girdisi. `Exec` alanında yol çift tırnak içinde, özel karakterler kaçışlı.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_entry(exe: &str) -> String {
    let mut q = String::with_capacity(exe.len() + 2);
    q.push('"');
    for c in exe.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            q.push('\\');
        }
        // Satır sonu girdiyi bozar; yol içinde olamaz ama yine de ayıkla.
        if c != '\n' && c != '\r' {
            q.push(c);
        }
    }
    q.push('"');
    format!(
        "[Desktop Entry]\nType=Application\nName=Akış\nComment=İndirme yöneticisi (oturum açılışında, pencere gizli)\nExec={q} /startup\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"
    )
}

/// Taşınabilir kipte (P04) program başka bilgisayarda ya da başka yolda olabilir; açıkken
/// kapatılabilir ama açılamaz.
fn portable_reason(en: bool) -> &'static str {
    t(
        en,
        "Taşınabilir kipte kullanılamaz: Akış başka bir bilgisayarda ya da başka bir yolda çalıştırılabilir.",
        "Unavailable in portable mode: Akış may be run on another computer or from a different path.",
    )
}

fn status(en: bool) -> LoginItem {
    let s = imp::status(en);
    if crate::portable::dir().is_some() && s != LoginItem::On {
        return LoginItem::Unavailable {
            reason: portable_reason(en).into(),
        };
    }
    s
}

#[tauri::command]
pub fn login_item(app: AppHandle) -> LoginItem {
    status(lang::is_en(&app))
}

#[tauri::command]
pub fn set_login_item(app: AppHandle, on: bool) -> Result<LoginItem, String> {
    let en = lang::is_en(&app);
    if on && crate::portable::dir().is_some() {
        return Err(portable_reason(en).into());
    }
    imp::set(on, en)?;
    Ok(status(en))
}

#[tauri::command]
pub fn open_login_items_settings() {
    imp::open_settings()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_quotes_the_path() {
        let e = desktop_entry("/opt/Akış Uygulama/akis$\"x");
        assert!(
            e.contains("Exec=\"/opt/Akış Uygulama/akis\\$\\\"x\" /startup\n"),
            "{e}"
        );
        assert!(e.starts_with("[Desktop Entry]\nType=Application\n"));
        assert_eq!(
            desktop_entry("/a\nb")
                .lines()
                .filter(|l| l.starts_with("Exec="))
                .count(),
            1
        );
    }

    #[test]
    fn state_serializes_for_the_interface() {
        let j = serde_json::to_string(&LoginItem::NeedsApproval).unwrap();
        assert_eq!(j, r#"{"state":"needs_approval"}"#);
        let j = serde_json::to_string(&LoginItem::Unavailable { reason: "x".into() }).unwrap();
        assert_eq!(j, r#"{"state":"unavailable","reason":"x"}"#);
    }
}
