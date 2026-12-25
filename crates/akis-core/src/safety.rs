//! İnen dosyanın yerel güvenlik denetimi: ağ yok, hiçbir yere özet ya da ad gönderilmez.
//!
//! İki soruya bakar. Dosya kendini olduğundan başka mı gösteriyor (adı belge, içi program; ya da
//! `fatura.pdf.exe`)? Programsa imzası sağlam mı, kim imzalamış? Kötü amaçlı bilinen dosyaları
//! tanımaz; o iş işletim sisteminin (XProtect, Defender) ve kuruluysa ClamAV'ındır.

use std::io::Read as _;
use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    /// Adı belge, resim ya da medya; içeriği çalıştırılabilir.
    Disguised,
    /// `fatura.pdf.exe`: gerçek uzantı bir belge uzantısının arkasına gizlenmiş.
    DoubleExtension,
    /// Program imzalandıktan sonra değiştirilmiş ya da imzası bozuk.
    BrokenSignature,
    /// Programın geliştirici imzası yok.
    Unsigned,
    /// Geçerli geliştirici imzası var ([`Report::signer`]).
    Signed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub finding: Finding,
    /// Akış bu dosyayı kendisi açmaz.
    pub danger: bool,
    pub signer: Option<String>,
}

/// Açılınca kod çalıştırmaması beklenen türler.
const PASSIVE: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "csv",
    "epub", "jpg", "jpeg", "png", "gif", "webp", "heic", "bmp", "tif", "tiff", "svg", "mp4", "mkv",
    "avi", "mov", "webm", "m4v", "mp3", "m4a", "flac", "wav", "ogg", "opus", "srt", "vtt",
];
/// Açılınca kod çalıştıran türler.
const ACTIVE: &[&str] = &[
    "exe", "scr", "com", "bat", "cmd", "msi", "pif", "vbs", "vbe", "js", "jse", "wsf", "hta",
    "ps1", "lnk", "reg", "jar", "app", "pkg", "mpkg", "command", "tool", "workflow", "sh",
    "desktop", "run", "terminal", "fileloc", "inetloc",
];

/// `None`: söylenecek bir şey yok (belge, arşiv, klasör, okunamayan dosya).
pub fn inspect(path: &Path) -> Option<Report> {
    let alone = |finding| {
        Some(Report {
            finding,
            danger: !matches!(finding, Finding::Unsigned),
            signer: None,
        })
    };
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if let Some(finding) = disguise(path) {
        return alone(finding);
    }
    let ext = name.rsplit('.').next().unwrap_or("").trim();
    signature(path, ext, path.is_file() && is_program(path)).and_then(|r| match r {
        Ok(signer) => Some(Report {
            finding: Finding::Signed,
            danger: false,
            signer: Some(signer),
        }),
        Err(finding) => alone(finding),
    })
}

/// Tehlikeli görünen dosyayı açmadan önce sorulur.
pub fn is_dangerous(path: &Path) -> bool {
    disguise(path).is_some()
}

/// İmza denetimi olmadan, yalnızca ad ve ilk baytlar: her açılışta çalışacak kadar ucuz.
fn disguise(path: &Path) -> Option<Finding> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let mut parts = name.rsplit('.').map(str::trim);
    let ext = parts.next().unwrap_or("");
    let before = parts.next().unwrap_or("");
    if ACTIVE.contains(&ext) && name.matches('.').count() > 1 && PASSIVE.contains(&before) {
        return Some(Finding::DoubleExtension);
    }
    (PASSIVE.contains(&ext) && path.is_file() && is_program(path)).then_some(Finding::Disguised)
}

/// İlk baytlardan: Mach-O, Windows PE, ELF, Windows kısayolu ya da kabuk betiği.
fn is_program(path: &Path) -> bool {
    let mut head = Vec::with_capacity(4096);
    let read = std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut head));
    if read.is_err() || head.len() < 4 {
        return false;
    }
    let word = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    match word {
        0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe => true,
        // Çok mimarili Mach-O; Java sınıfıyla aynı imza, mimari sayısı küçüktür.
        0xcafe_babe | 0xcafe_babf => {
            head.len() >= 8 && u32::from_be_bytes([head[4], head[5], head[6], head[7]]) < 20
        }
        0x7f45_4c46 | 0x4c00_0000 => true,
        _ if head.starts_with(b"#!/") => true,
        // `MZ` iki harftir: PE başlığı da yerinde olmalı.
        _ if head.starts_with(b"MZ") && head.len() >= 0x40 => {
            let at = u32::from_le_bytes([head[0x3c], head[0x3d], head[0x3e], head[0x3f]]) as usize;
            head.get(at..at.saturating_add(4)) == Some(b"PE\0\0")
        }
        _ => false,
    }
}

/// macOS programının imzası: `Ok(imzalayan)`, `Err(bulgu)`, ya da denetlenmiyorsa `None`.
#[cfg(target_os = "macos")]
fn signature(path: &Path, ext: &str, program: bool) -> Option<Result<String, Finding>> {
    use std::process::Command;
    let run = |tool: &str, args: &[&str]| {
        let out = Command::new(tool)
            .env("LC_ALL", "C")
            .args(args)
            .arg(path)
            .output()
            .ok()?;
        let text = [out.stdout, out.stderr].concat();
        Some((
            out.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        ))
    };
    if ext == "pkg" || ext == "mpkg" {
        let (_, text) = run("/usr/sbin/pkgutil", &["--check-signature"])?;
        return Some(match installer_signer(&text) {
            Some(who) => Ok(who),
            None if text.contains("no signature") => Err(Finding::Unsigned),
            None if text.contains("invalid") || text.contains("revoked") => {
                Err(Finding::BrokenSignature)
            }
            None => Err(Finding::Unsigned),
        });
    }
    let disk = ext == "dmg";
    if !(program || disk || ext == "app") {
        return None;
    }
    let (_, about) = run("/usr/bin/codesign", &["-dvv"])?;
    let signer = authority(&about);
    // İmzasız disk kalıbı olağandır (imza içindeki programdadır): bir şey denmez.
    if signer.is_none() {
        return (!disk).then_some(Err(Finding::Unsigned));
    }
    let (ok, why) = run("/usr/bin/codesign", &["--verify"])?;
    if ok {
        return signer.map(Ok);
    }
    let broken = [
        "invalid signature",
        "sealed resource",
        "REVOKED",
        "modified",
    ];
    broken
        .iter()
        .any(|w| why.contains(w))
        .then_some(Err(Finding::BrokenSignature))
}

#[cfg(not(target_os = "macos"))]
fn signature(_: &Path, _: &str, _: bool) -> Option<Result<String, Finding>> {
    None
}

/// `Authority=Developer ID Application: Ad (EKİP)` → `Ad`.
#[cfg(any(target_os = "macos", test))]
fn authority(text: &str) -> Option<String> {
    let who = text.lines().find_map(|l| l.strip_prefix("Authority="))?;
    Some(short_name(who))
}

/// `pkgutil` çıktısındaki ilk sertifika satırı.
#[cfg(any(target_os = "macos", test))]
fn installer_signer(text: &str) -> Option<String> {
    let trusted = text.lines().any(|l| {
        l.trim().starts_with("Status:") && (l.contains("trusted") || l.contains("issued by"))
    });
    let who = text.lines().find_map(|l| l.trim().strip_prefix("1. "))?;
    trusted.then(|| short_name(who))
}

#[cfg(any(target_os = "macos", test))]
fn short_name(who: &str) -> String {
    let name = who.split_once(": ").map_or(who, |(_, n)| n);
    let name = match name.rfind(" (") {
        Some(i) if name.ends_with(')') => &name[..i],
        _ => name,
    };
    name.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::fixture;

    #[test]
    fn a_program_dressed_as_a_document_is_dangerous() {
        let dir = fixture("safety");
        let put = |name: &str, body: &[u8]| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let mut pe = [0u8; 0x80];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3c] = 0x40;
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        for (name, body, want) in [
            ("a.pdf", &pe[..], Finding::Disguised),
            ("b.jpg", b"#!/bin/sh\necho hi\n", Finding::Disguised),
            ("c.mp4", b"\x7fELF\x02\x01\x01\0", Finding::Disguised),
            ("fatura.pdf.exe", b"x", Finding::DoubleExtension),
            ("fatura.pdf        .command", b"x", Finding::DoubleExtension),
        ] {
            let p = put(name, body);
            let r = inspect(&p).expect(name);
            assert_eq!((r.finding, r.danger), (want, true), "{name}");
            assert!(is_dangerous(&p), "{name}");
        }
        for (name, body) in [
            ("a.pdf", &b"%PDF-1.7 ..."[..]),
            ("MZ.txt", b"MZ bir metin dosyasi, program degil"),
            ("a.tar.gz", b"\x1f\x8b\x08\0"),
            ("surum.1.2.zip", b"PK\x03\x04"),
            ("bos.pdf", b""),
            ("jquery.min.js", b"var a;"),
        ] {
            let p = put(name, body);
            assert_eq!(inspect(&p), None, "{name}");
            assert!(!is_dangerous(&p), "{name}");
        }
    }

    #[test]
    fn signer_names_are_read_from_the_tools() {
        let app = "Format=app bundle\nAuthority=Developer ID Application: Örnek Yazılım (AB12CD34EF)\nAuthority=Developer ID Certification Authority\n";
        assert_eq!(authority(app).as_deref(), Some("Örnek Yazılım"));
        assert_eq!(authority("Signature=adhoc\n"), None);
        let pkg = "Package \"a.pkg\":\n   Status: signed by a developer certificate issued by Apple for distribution\n   Certificate Chain:\n    1. Developer ID Installer: Örnek (AB12CD34EF)\n";
        assert_eq!(installer_signer(pkg).as_deref(), Some("Örnek"));
        assert_eq!(installer_signer("   Status: no signature\n"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_signatures_are_checked() {
        let dir = fixture("safety-mac");
        let r = inspect(Path::new("/bin/ls")).unwrap();
        assert_eq!(r.finding, Finding::Signed);
        // Aynı programın bir baytı değişince imza bozulur.
        let mut b = std::fs::read("/bin/ls").unwrap();
        let mid = b.len() / 2;
        for x in &mut b[mid..mid + 64] {
            *x ^= 0x5a;
        }
        let p = dir.path().join("ls");
        std::fs::write(&p, b).unwrap();
        let r = inspect(&p).unwrap();
        assert_eq!((r.finding, r.danger), (Finding::BrokenSignature, true));
    }
}
