//! Dosya adı çıkarma ve temizleme. Sunucudan gelen hiçbir ad olduğu gibi yola dönüşmez.

use percent_encoding::percent_decode_str;

const WINDOWS_DEVICES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// En çok bu kadar bayt (APFS/ext4 ad sınırı 255, yanına `.akis.part` eklenir).
const MAX_NAME_BYTES: usize = 200;

/// Adı tek bir güvenli yol bileşenine çevirir. Boş kalırsa `None`.
pub fn sanitize(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut s: String = base
        .chars()
        // Yazı yönünü çeviren görünmez karakterler uzantıyı saklar: `fatura<U+202E>fdp.exe`
        // ekranda `faturaexe.pdf` görünür.
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    s = s.trim().trim_matches('.').trim().to_string();
    if s.is_empty() {
        return None;
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if WINDOWS_DEVICES.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    if s.len() > MAX_NAME_BYTES {
        let (stem, ext) = match s.rfind('.') {
            Some(i) if s.len() - i <= 16 => (s[..i].to_string(), s[i..].to_string()),
            _ => (s.clone(), String::new()),
        };
        let mut cut = MAX_NAME_BYTES - ext.len();
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        s = format!("{}{}", &stem[..cut], ext);
    }
    Some(s)
}

/// Başlığın metni: UTF-8 değilse Türkçe Windows (cp1254) sayılır; eski siteler adı öyle yollar.
pub fn header_text(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    raw.iter()
        .map(|b| match b {
            0xD0 => 'Ğ',
            0xDD => 'İ',
            0xDE => 'Ş',
            0xF0 => 'ğ',
            0xFD => 'ı',
            0xFE => 'ş',
            0x91 | 0x92 => '\'',
            0x93 | 0x94 => '"',
            0x96 => '–',
            0x97 => '—',
            b => char::from(*b),
        })
        .collect()
}

/// Düz `filename` değeri: tarayıcılar gibi `%C3%96dev.zip` ve `=?UTF-8?B?…?=` biçimleri açılır.
fn decode_plain(v: &str) -> String {
    if let Some(s) = decode_words(v) {
        return s;
    }
    // Yalnızca geçerli UTF-8 çıkıyorsa: `%100 indirim.zip` olduğu gibi kalır.
    match percent_decode_str(v).decode_utf8() {
        Ok(s) if v.contains('%') && !s.contains(char::is_control) => s.into_owned(),
        _ => v.to_string(),
    }
}

/// RFC 2047 sözcükleri (`=?UTF-8?B?…?=`, `=?UTF-8?Q?…?=`); UTF-8 dışı ya da bozuksa `None`.
fn decode_words(v: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    if !rest.starts_with("=?") {
        return None;
    }
    while !rest.is_empty() {
        let mut p = rest.strip_prefix("=?")?.splitn(3, '?');
        let (charset, enc, tail) = (p.next()?, p.next()?, p.next()?);
        let (text, next) = tail.split_once("?=")?;
        if !charset.eq_ignore_ascii_case("utf-8") {
            return None;
        }
        match enc {
            "B" | "b" => out.extend(base64(text)?),
            "Q" | "q" => {
                let t = text.replace('%', "%25").replace('_', " ").replace('=', "%");
                out.extend(percent_decode_str(&t));
            }
            _ => return None,
        }
        rest = next.trim_start();
    }
    String::from_utf8(out).ok()
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for b in s.trim_end_matches('=').bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// `Content-Disposition` başlığından ad (RFC 6266; `filename*` önceliklidir).
pub fn from_content_disposition(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';').map(str::trim) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        if k == "filename*" {
            // charset'lang'value
            let value = v.splitn(3, '\'').nth(2).unwrap_or(v);
            let decoded = percent_decode_str(value).decode_utf8_lossy().to_string();
            if let Some(n) = sanitize(&decoded) {
                return Some(n);
            }
        } else if k == "filename" {
            plain = sanitize(&decode_plain(v.trim_matches('"')));
        }
    }
    plain
}

/// Adresin son yol bileşeninden ad.
pub fn from_url(url: &url::Url) -> Option<String> {
    let last = url.path_segments()?.rfind(|s| !s.is_empty())?;
    sanitize(&percent_decode_str(last).decode_utf8_lossy())
}

/// Sunucunun bildirdiği türün uzantısı. Yalnızca türü kesin söyleyenler: `text/plain`,
/// `text/html` ve `application/octet-stream` çoğu sunucuda "bilmiyorum" demektir.
fn extension_for(content_type: &str) -> Option<&'static str> {
    let t = content_type.split(';').next()?.trim().to_ascii_lowercase();
    Some(match t.as_str() {
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/heic" => "heic",
        "image/svg+xml" => "svg",
        "image/bmp" | "image/x-ms-bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/ogg" => "ogg",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "application/pdf" => "pdf",
        "application/epub+zip" => "epub",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/x-7z-compressed" => "7z",
        "application/vnd.rar" | "application/x-rar-compressed" => "rar",
        _ => return None,
    })
}

/// Son noktadan sonrası uzantıya benziyor mu (`2024` ya da `0 (3)` uzantı değildir).
fn has_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && ext.len() <= 10
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// Uzantısız ada sunucunun bildirdiği türün uzantısını ekler (`images` → `images.jpg`).
pub fn with_type_extension(name: String, content_type: Option<&str>) -> String {
    if has_extension(&name) {
        return name;
    }
    match content_type.and_then(extension_for) {
        Some(ext) => sanitize(&format!("{name}.{ext}")).unwrap_or(name),
        None => name,
    }
}

/// `ad (3)` → `ad`; numara yoksa olduğu gibi.
pub fn without_number(name: &str) -> &str {
    name.strip_suffix(')')
        .and_then(|s| s.rsplit_once(" ("))
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(name, |(stem, _)| stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_extension_from_type_only_when_missing() {
        let f = |n: &str, t: &str| with_type_extension(n.into(), Some(t));
        assert_eq!(f("images", "image/jpeg"), "images.jpg");
        assert_eq!(f("images (12)", "Image/PNG; charset=x"), "images (12).png");
        assert_eq!(f("rapor.2024", "application/pdf"), "rapor.2024.pdf");
        assert_eq!(f("foto.png", "image/webp"), "foto.png");
        assert_eq!(f("LICENSE", "text/plain"), "LICENSE");
        assert_eq!(f("veri", "application/octet-stream"), "veri");
        assert_eq!(with_type_extension("veri".into(), None), "veri");
        let long = f(&"ş".repeat(100), "image/jpeg");
        assert!(long.len() <= MAX_NAME_BYTES && long.ends_with(".jpg"));
    }

    #[test]
    fn strips_duplicate_number() {
        assert_eq!(without_number("images (12)"), "images");
        assert_eq!(without_number("images"), "images");
        assert_eq!(without_number("film (son)"), "film (son)");
    }

    #[test]
    fn strips_paths_and_traversal() {
        assert_eq!(sanitize("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(sanitize("..\\..\\x.exe").as_deref(), Some("x.exe"));
        assert_eq!(sanitize("..").as_deref(), None);
        assert_eq!(
            sanitize("fatura\u{202e}fdp.exe").as_deref(),
            Some("faturafdp.exe")
        );
        assert_eq!(sanitize("a\u{0}b?.txt").as_deref(), Some("a_b_.txt"));
    }

    #[test]
    fn guards_windows_device_names() {
        assert_eq!(sanitize("con.txt").as_deref(), Some("_con.txt"));
    }

    #[test]
    fn shortens_long_names_keeping_extension() {
        let n = sanitize(&format!("{}.tar.gz", "ş".repeat(300))).unwrap();
        assert!(n.len() <= MAX_NAME_BYTES);
        assert!(n.ends_with(".gz"));
    }

    #[test]
    fn content_disposition_prefers_extended() {
        let h = "attachment; filename=\"a.bin\"; filename*=UTF-8''%C3%A7i%C3%A7ek.zip";
        assert_eq!(from_content_disposition(h).as_deref(), Some("çiçek.zip"));
        let f = |v: &str| from_content_disposition(&format!("attachment; filename=\"{v}\""));
        assert_eq!(f("r.pdf").as_deref(), Some("r.pdf"));
        assert_eq!(
            f("%C3%96dev%20%C5%9Fablon.zip").as_deref(),
            Some("Ödev şablon.zip")
        );
        assert_eq!(f("%100 indirim.zip").as_deref(), Some("%100 indirim.zip"));
        assert_eq!(f("%2e%2e%2fgizli").as_deref(), Some("gizli"));
        assert_eq!(f("=?UTF-8?B?w5ZkZXYuemlw?=").as_deref(), Some("Ödev.zip"));
        assert_eq!(
            f("=?utf-8?Q?=C3=96dev_1.zip?=").as_deref(),
            Some("Ödev 1.zip")
        );
    }

    #[test]
    fn old_turkish_encoding_is_readable() {
        let raw = b"\xd6dev \xfeablon\xfd \xddL\xd0.zip";
        assert_eq!(header_text(raw), "Ödev şablonı İLĞ.zip");
        assert_eq!(header_text("çiçek".as_bytes()), "çiçek");
    }
}
