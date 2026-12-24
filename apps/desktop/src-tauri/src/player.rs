//! İnmekte olan videoyu bilgisayardaki oynatıcıda açar ("İzle", §13 #31).
//!
//! Önce her türü açan oynatıcılar (IINA, VLC, mpv) denenir; yoksa sistemin kendi oynatıcısının
//! ya da tarayıcının açabildiği türler oraya verilir.

use std::path::Path;
use std::process::{Command, Stdio};

/// Ek oynatıcı kurmadan açılabilen türler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fallback {
    /// macOS'ta QuickTime Player, öbürlerinde tarayıcı.
    System,
    Browser,
    None,
}

fn fallback(name: &str) -> Fallback {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" | "mp3" | "m4a" | "m4b" | "aac" | "wav" => Fallback::System,
        "webm" | "ogg" | "opus" => Fallback::Browser,
        _ => Fallback::None,
    }
}

fn run(program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(target_os = "macos")]
fn installed_player(url: &str) -> bool {
    // Kurulu olmayan uygulamada `open -b` hata koduyla döner.
    ["com.colliderli.iina", "org.videolan.vlc", "io.mpv"]
        .iter()
        .any(|id| run("/usr/bin/open", &["-b", id, url]))
}

#[cfg(target_os = "macos")]
fn system_player(url: &str, kind: Fallback) -> bool {
    match kind {
        Fallback::System => run("/usr/bin/open", &["-b", "com.apple.QuickTimePlayerX", url]),
        Fallback::Browser => run("/usr/bin/open", &[url]),
        Fallback::None => false,
    }
}

#[cfg(windows)]
fn installed_player(url: &str) -> bool {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|d| Path::new(&d).join("VideoLAN").join("VLC").join("vlc.exe"))
        .find(|p| p.is_file())
        .is_some_and(|p| Command::new(p).arg(url).spawn().is_ok())
}

#[cfg(windows)]
fn system_player(url: &str, kind: Fallback) -> bool {
    // `explorer` başarıda da sıfırdan farklı döner.
    kind != Fallback::None && Command::new("explorer").arg(url).spawn().is_ok()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn installed_player(url: &str) -> bool {
    ["/usr/bin/vlc", "/usr/bin/mpv"]
        .iter()
        .find(|p| Path::new(p).is_file())
        .is_some_and(|p| Command::new(p).arg(url).spawn().is_ok())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_player(url: &str, kind: Fallback) -> bool {
    kind != Fallback::None && run("xdg-open", &[url])
}

/// Akış adresini uygun oynatıcıda açar.
pub fn play(url: &str, name: &str, en: bool) -> Result<(), String> {
    if installed_player(url) || system_player(url, fallback(name)) {
        return Ok(());
    }
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    Err(if en {
        format!(
            "Watching this file ({ext}) while it downloads needs VLC or IINA; both are free. Install one and press Watch again, or wait for the download to finish."
        )
    } else {
        format!(
            "Bu dosyayı ({ext}) inerken izlemek için VLC ya da IINA gerekir; ikisi de ücretsizdir. Birini kurup yeniden İzle'ye basın ya da indirmenin bitmesini bekleyin."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_types_the_system_can_play_are_sent_to_it() {
        assert_eq!(fallback("Film.MP4"), Fallback::System);
        assert_eq!(fallback("ses.m4a"), Fallback::System);
        assert_eq!(fallback("a.webm"), Fallback::Browser);
        assert_eq!(fallback("dizi.mkv"), Fallback::None);
        assert_eq!(fallback("uzantisiz"), Fallback::None);
    }
}
