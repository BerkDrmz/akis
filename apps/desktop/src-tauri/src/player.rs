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
    Err(needs_player(name, en))
}

/// Sistemin kendi oynatıcısının açamadığı görüntü ve ses türleri.
pub fn is_unplayable_media(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "mkv"
            | "avi"
            | "webm"
            | "ts"
            | "m2ts"
            | "wmv"
            | "flv"
            | "mpg"
            | "mpeg"
            | "flac"
            | "ogg"
            | "opus"
    )
}

/// Dosyayı açacak oynatıcı yokken yol gösteren ileti. İndirmenin bitmesi macOS'ta işe yaramaz:
/// QuickTime Player bu türleri bitmiş dosyada da açamaz.
pub fn needs_player(name: &str, en: bool) -> String {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    match (cfg!(target_os = "macos"), en) {
        (true, true) => format!(
            "This Mac has no app that can play this file ({ext}). Install IINA or VLC (both are free), then try again."
        ),
        (true, false) => format!(
            "Bu Mac'te bu dosyayı ({ext}) oynatacak bir uygulama yok. IINA ya da VLC'yi kurup yeniden deneyin; ikisi de ücretsizdir."
        ),
        (false, true) => format!(
            "Playing this file ({ext}) needs VLC, which is free. Install it, then try again."
        ),
        (false, false) => format!(
            "Bu dosyayı ({ext}) oynatmak için VLC gerekir; ücretsizdir. Kurup yeniden deneyin."
        ),
    }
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
    #[test]
    fn missing_player_message_names_a_player_and_does_not_promise_that_waiting_helps() {
        assert!(is_unplayable_media("Film.MKV"));
        assert!(!is_unplayable_media("Film.mp4"));
        assert!(!is_unplayable_media("belge.xyz"));
        let tr = needs_player("Film.mkv", false);
        assert!(tr.contains("(MKV)") && tr.contains("VLC"), "{tr}");
        assert!(!tr.contains("bekleyin"), "{tr}");
        let en = needs_player("Film.mkv", true);
        assert!(en.contains("(MKV)") && en.contains("VLC"), "{en}");
        assert!(!en.contains("wait"), "{en}");
    }
}
