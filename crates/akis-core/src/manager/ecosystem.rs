//! Platform ekosistem entegrasyonları:
//! - macOS (#24): Finder etiketleri (`_kMDItemUserTags` xattr), Quick Look (`qlmanage -p`),
//!   `akis://` URL / Paylaş Uzantısı / Services / Shortcuts (App Intents) ayrıştırıcı.
//! - Windows (#25): Jump List görev şeması, PowerShell modülü (`deploy/ecosystem/Akis.psm1`) ve MSIX.
//! - Linux (#26): Flatpak / Wayland / XDG Portal algılama ve D-Bus (`com.akis.DownloadManager`) arayüz XML'i.

use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

/// macOS Finder renk etiketleri (`"Etiket\n<renk_kodu>"` biçimi).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FinderTagColor {
    None = 0,
    Gray = 1,
    Green = 2,
    Purple = 3,
    Blue = 4,
    Yellow = 5,
    Red = 6,
    Orange = 7,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Finder etiket listesini Apple XML property list (`.plist`) baytlarına kodlar.
pub fn encode_finder_tags_plist(tags: &[(&str, FinderTagColor)]) -> Vec<u8> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<array>\n",
    );
    for (name, color) in tags {
        let clean = name.trim();
        if clean.is_empty() {
            continue;
        }
        let val = if *color == FinderTagColor::None {
            xml_escape(clean)
        } else {
            format!("{}\n{}", xml_escape(clean), *color as u8)
        };
        out.push_str(&format!("\t<string>{val}</string>\n"));
    }
    out.push_str("</array>\n</plist>\n");
    out.into_bytes()
}

/// Apple XML plist biçimindeki Finder etiketlerini ayrıştırır.
pub fn decode_finder_tags_plist(raw: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(raw);
    let mut out = Vec::new();
    let mut rest = text.as_ref();
    while let Some(s) = rest.find("<string>") {
        let after = &rest[s + 8..];
        let Some(e) = after.find("</string>") else {
            break;
        };
        let entry = after[..e]
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">");
        let label = entry.split('\n').next().unwrap_or("").trim().to_string();
        if !label.is_empty() {
            out.push(label);
        }
        rest = &after[e + 9..];
    }
    out
}

/// macOS'ta dosyaya `com.apple.metadata:_kMDItemUserTags` xattr yazar; diğer platformlarda no-op.
pub fn set_macos_finder_tags(path: &Path, tags: &[(&str, FinderTagColor)]) -> Result<(), String> {
    if !path.exists() {
        return Err("Etiketlenecek dosya bulunamadı.".into());
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt as _;
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| "Dosya yolunda NUL karakteri var.".to_string())?;
        let c_attr = CString::new("com.apple.metadata:_kMDItemUserTags").unwrap();
        let bytes = encode_finder_tags_plist(tags);
        let rc = unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                c_attr.as_ptr(),
                bytes.as_ptr().cast(),
                bytes.len(),
                0,
                0,
            )
        };
        if rc != 0 {
            return Err(format!(
                "Finder etiketi yazılamadı: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = tags;
        Ok(())
    }
}

/// macOS'ta dosyanın `com.apple.metadata:_kMDItemUserTags` xattr etiketlerini okur.
pub fn read_macos_finder_tags(path: &Path) -> Result<Vec<String>, String> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt as _;
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| "Dosya yolunda NUL karakteri var.".to_string())?;
        let c_attr = CString::new("com.apple.metadata:_kMDItemUserTags").unwrap();
        let len = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                c_attr.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                0,
            )
        };
        if len <= 0 {
            return Ok(Vec::new());
        }
        let mut buf = vec![0u8; len as usize];
        let got = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                c_attr.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                0,
            )
        };
        if got <= 0 {
            return Ok(Vec::new());
        }
        Ok(decode_finder_tags_plist(&buf[..got as usize]))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Ok(Vec::new())
    }
}

/// macOS Quick Look önizleme penceresini açar (`qlmanage -p`).
pub fn open_quick_look(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err("Quick Look için dosya bulunamadı.".into());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/qlmanage")
            .arg("-p")
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("Quick Look başlatılamadı: {e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Quick Look yalnızca macOS üzerinde desteklenir.".into())
    }
}

/// `akis://` derin bağlantı eylemi (macOS Paylaş / Services / Shortcuts, Linux XDG, Windows protokol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeepLinkAction {
    AddUrl {
        url: String,
        name: Option<String>,
        queue: bool,
        category: Option<String>,
    },
    Pair {
        host: String,
        port: u16,
        code: String,
    },
    Status,
}

pub fn parse_deep_link(uri: &str) -> Result<DeepLinkAction, String> {
    let u = Url::parse(uri.trim()).map_err(|e| format!("Geçersiz akis:// bağlantısı: {e}"))?;
    if u.scheme() != "akis" {
        return Err("Bağlantı `akis://` şemasıyla başlamalıdır.".into());
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let params: std::collections::HashMap<String, String> = u
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    match host.as_str() {
        "add" => {
            let target = params
                .get("url")
                .cloned()
                .filter(|s| !s.trim().is_empty())
                .ok_or("`akis://add` içinde `url` parametresi eksik.")?;
            let queue = params
                .get("queue")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            Ok(DeepLinkAction::AddUrl {
                url: target,
                name: params.get("name").cloned(),
                queue,
                category: params.get("category").cloned(),
            })
        }
        "pair" => {
            let h = params
                .get("host")
                .cloned()
                .ok_or("`akis://pair` içinde `host` eksik.")?;
            let port = params
                .get("port")
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(8463);
            let code = params
                .get("code")
                .cloned()
                .ok_or("`akis://pair` içinde `code` eksik.")?;
            Ok(DeepLinkAction::Pair {
                host: h,
                port,
                code,
            })
        }
        "status" => Ok(DeepLinkAction::Status),
        other => Err(format!("Bilinmeyen `akis://` eylemi: {other}")),
    }
}

/// Windows Jump List görev tanımı (#25).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JumpListTask {
    pub id: &'static str,
    pub title_tr: &'static str,
    pub title_en: &'static str,
    pub args: &'static str,
}

pub fn windows_jump_list_tasks() -> Vec<JumpListTask> {
    vec![
        JumpListTask {
            id: "add",
            title_tr: "Yeni indirme ekle",
            title_en: "Add new download",
            args: "--action=add",
        },
        JumpListTask {
            id: "start_queue",
            title_tr: "Ana kuyruğu başlat",
            title_en: "Start main queue",
            args: "--action=start-queue",
        },
        JumpListTask {
            id: "pause_all",
            title_tr: "Tümünü duraklat",
            title_en: "Pause all",
            args: "--action=pause-all",
        },
        JumpListTask {
            id: "drop_target",
            title_tr: "Bırakma hedefi penceresi",
            title_en: "Toggle drop target",
            args: "--action=drop-target",
        },
    ]
}

/// Linux sandbox / Wayland / XDG Portal ortam bilgisi (#26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinuxSandboxInfo {
    pub is_flatpak: bool,
    pub flatpak_id: Option<String>,
    pub is_snap: bool,
    pub is_wayland: bool,
    pub use_xdg_portals: bool,
}

pub fn detect_linux_sandbox() -> LinuxSandboxInfo {
    let flatpak_id = std::env::var("FLATPAK_ID").ok().filter(|s| !s.is_empty());
    let is_flatpak = flatpak_id.is_some() || Path::new("/.flatpak-info").exists();
    let is_snap = std::env::var("SNAP").ok().is_some_and(|s| !s.is_empty());
    let is_wayland = std::env::var("WAYLAND_DISPLAY")
        .ok()
        .is_some_and(|s| !s.is_empty())
        || std::env::var("XDG_SESSION_TYPE")
            .ok()
            .is_some_and(|s| s.eq_ignore_ascii_case("wayland"));
    let use_xdg_portals = is_flatpak
        || is_snap
        || std::env::var("GTK_USE_PORTAL")
            .ok()
            .is_some_and(|v| v == "1");
    LinuxSandboxInfo {
        is_flatpak,
        flatpak_id,
        is_snap,
        is_wayland,
        use_xdg_portals,
    }
}

/// Linux D-Bus (`com.akis.DownloadManager`) arayüz tanıtım XML'i (#26).
pub fn linux_dbus_introspection_xml() -> &'static str {
    r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node name="/com/akis/DownloadManager">
  <interface name="com.akis.DownloadManager">
    <method name="AddUrl">
      <arg name="url" type="s" direction="in"/>
      <arg name="queue" type="b" direction="in"/>
      <arg name="download_id" type="t" direction="out"/>
    </method>
    <method name="PauseAll">
      <arg name="paused_count" type="u" direction="out"/>
    </method>
    <method name="GetSummary">
      <arg name="json" type="s" direction="out"/>
    </method>
    <signal name="DownloadFinished">
      <arg name="download_id" type="t"/>
      <arg name="path" type="s"/>
    </signal>
  </interface>
</node>
"#
}
