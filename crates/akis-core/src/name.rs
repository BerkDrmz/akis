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
            plain = sanitize(v.trim_matches('"'));
        }
    }
    plain
}

/// Adresin son yol bileşeninden ad.
pub fn from_url(url: &url::Url) -> Option<String> {
    let last = url.path_segments()?.rfind(|s| !s.is_empty())?;
    sanitize(&percent_decode_str(last).decode_utf8_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_paths_and_traversal() {
        assert_eq!(sanitize("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(sanitize("..\\..\\x.exe").as_deref(), Some("x.exe"));
        assert_eq!(sanitize("..").as_deref(), None);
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
        assert_eq!(
            from_content_disposition("inline; filename=\"r.pdf\"").as_deref(),
            Some("r.pdf")
        );
    }
}
