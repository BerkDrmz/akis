//! Metinden bağlantı ayıklama (A02, A03), indirme yöneticisi şemalarının çözülmesi (A13) ve
//! toplu indirme şablonu (A09).
//!
//! - Düz liste, forum BBCode (`[url=…]`), Markdown (`[a](…)`), `<…>`, HTML `href="…"`
//!   içinden adresler bulunur; sondaki noktalama ve eşi olmayan kapanış ayraçları atılır,
//!   aynı adres bir kez döner.
//! - `thunder://`, `flashget://`, `qqdl://` içindeki asıl adres çözülür.
//! - FTP ve magnet tanınır ama henüz indirilmez; çağırana ayrı bir listede açıklamasıyla döner.
//! - Şablon: `[1-10]`, sıfır dolgulu `[001-120]`, `[a-z]` aralıkları ve isteğe bağlı `*` joker;
//!   hepsinin kartezyen çarpımı üretilir (sınır: [`MAX_TEMPLATE`]).

use std::collections::HashSet;

/// Şablondan en fazla bu kadar adres üretilir.
pub const MAX_TEMPLATE: usize = 10_000;

/// Ayıklama sonucu.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Extracted {
    /// İndirilebilir http/https adresleri (bulunuş sırasıyla, tekrarsız).
    pub links: Vec<String>,
    /// Tanınan ama desteklenmeyen bağlantılar ve nedeni.
    pub unsupported: Vec<Unsupported>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Unsupported {
    pub link: String,
    pub reason: String,
}

const SCHEMES: [&str; 8] = [
    "https://",
    "http://",
    "ftps://",
    "ftp://",
    "magnet:?",
    "thunder://",
    "flashget://",
    "qqdl://",
];

/// Adresin bittiği karakterler (boşluk ve HTML/BBCode ayıraçları).
fn ends_url(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '<' | '>' | '[' | ']' | '{' | '}' | '|' | '\\' | '^' | '`'
        )
}

/// Sondaki noktalama ve eşi olmayan kapanış ayraçlarını atar.
fn trim_tail(mut s: &str) -> &str {
    loop {
        let Some(last) = s.chars().last() else {
            return s;
        };
        let cut = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' => true,
            ')' => s.matches('(').count() < s.matches(')').count(),
            _ => false,
        };
        if !cut {
            return s;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
}

/// Metindeki bütün bağlantılar.
pub fn extract(text: &str) -> Extracted {
    let lower = text.to_ascii_lowercase();
    let mut out = Extracted::default();
    let mut seen = HashSet::new();
    let mut i = 0;
    while i < text.len() {
        let Some((start, scheme)) = SCHEMES
            .iter()
            .filter_map(|s| lower[i..].find(s).map(|p| (i + p, *s)))
            .min_by_key(|(p, s)| (*p, std::cmp::Reverse(s.len())))
        else {
            break;
        };
        // "xhttp://" gibi bir sözcüğün ortası sayılmaz.
        let boundary = text[..start]
            .chars()
            .last()
            .is_none_or(|c| !c.is_alphanumeric());
        let end = text[start..]
            .char_indices()
            .find(|(_, c)| ends_url(*c))
            .map_or(text.len(), |(p, _)| start + p);
        i = end.max(start + scheme.len());
        if !boundary {
            continue;
        }
        let raw = trim_tail(&text[start..end]).replace("&amp;", "&");
        if raw.len() <= scheme.len() {
            continue;
        }
        let item = classify(&raw);
        let key = match &item {
            Ok(u) => u.clone(),
            Err(u) => u.link.clone(),
        };
        if !seen.insert(key) {
            continue;
        }
        match item {
            Ok(u) => out.links.push(u),
            Err(u) => out.unsupported.push(u),
        }
    }
    out
}

/// Tek bağlantıyı indirilebilir adrese çevirir; desteklenmiyorsa nedeniyle döner.
pub fn classify(link: &str) -> Result<String, Unsupported> {
    let link = link.trim();
    let bad = |reason: &str| Unsupported {
        link: link.to_string(),
        reason: reason.to_string(),
    };
    let lower = link.to_ascii_lowercase();
    let decoded;
    let target =
        if let Some(rest) = strip_scheme(link, &lower, &["thunder://", "flashget://", "qqdl://"]) {
            decoded = decode_wrapped(&lower, rest)
                .ok_or_else(|| bad("Bu indirme yöneticisi bağlantısı çözülemedi"))?;
            decoded.as_str()
        } else {
            link
        };
    let tl = target.to_ascii_lowercase();
    if tl.starts_with("ftp://") || tl.starts_with("ftps://") || tl.starts_with("ftpes://") {
        return Err(Unsupported {
            link: target.to_string(),
            reason: "FTP henüz desteklenmiyor".into(),
        });
    }
    if tl.starts_with("magnet:") {
        return Err(Unsupported {
            link: target.to_string(),
            reason: "Torrent (magnet) bağlantıları desteklenmiyor".into(),
        });
    }
    match url::Url::parse(target) {
        Ok(u)
            if matches!(u.scheme(), "http" | "https")
                && u.host_str().is_some_and(|h| !h.is_empty()) =>
        {
            Ok(u.to_string())
        }
        Ok(_) => Err(Unsupported {
            link: target.to_string(),
            reason: "Yalnızca http ve https adresleri indirilebilir".into(),
        }),
        Err(_) => Err(Unsupported {
            link: target.to_string(),
            reason: "Geçerli bir adres değil".into(),
        }),
    }
}

fn strip_scheme<'a>(link: &'a str, lower: &str, schemes: &[&str]) -> Option<&'a str> {
    schemes
        .iter()
        .find(|s| lower.starts_with(*s))
        .map(|s| &link[s.len()..])
}

/// `thunder://` = base64("AA" + adres + "ZZ"), `flashget://` = base64("[FLASHGET]" + adres +
/// "[FLASHGET]") (sonunda `&ad` olabilir), `qqdl://` = base64(adres).
fn decode_wrapped(lower: &str, payload: &str) -> Option<String> {
    let payload = payload.trim_end_matches('/');
    let payload = if lower.starts_with("flashget://") {
        payload.split('&').next().unwrap_or(payload)
    } else {
        payload
    };
    let bytes = base64_decode(payload)?;
    let s = bytes_to_url(&bytes);
    let inner = if lower.starts_with("thunder://") {
        s.strip_prefix("AA")?.strip_suffix("ZZ")?.to_string()
    } else if lower.starts_with("flashget://") {
        s.strip_prefix("[FLASHGET]")?
            .strip_suffix("[FLASHGET]")?
            .to_string()
    } else {
        s
    };
    let inner = inner.trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

/// UTF-8 değilse ASCII dışı baytlar yüzde kodlanır (eski Çince kodlamalı adresler bozulmasın).
fn bytes_to_url(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes
            .iter()
            .map(|&b| {
                if b.is_ascii() {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect(),
    }
}

/// Standart ve URL güvenli base64; dolgu isteğe bağlı.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let s = s.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in s.as_bytes() {
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Tek kalan 6 bit geçerli base64 değildir.
    (bits < 6).then_some(out)
}

/// Standart base64 (dolgulu).
pub fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Şablondaki `*` için aralık (toplu indirme penceresi).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Wildcard {
    /// Sayı ("1") veya tek harf ("a").
    pub from: String,
    pub to: String,
    /// Sayılarda sıfır dolgulu genişlik (0 = dolgusuz).
    #[serde(default)]
    pub width: usize,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TemplateError {
    #[error("Şablonda aralık yok: [1-10], [a-z] ya da * kullan")]
    NoPattern,
    #[error("Şablon {0} adres üretiyor; en fazla {MAX_TEMPLATE} olabilir")]
    TooMany(u128),
    #[error("Joker aralığı geçersiz: iki sayı ya da iki harf olmalı")]
    BadWildcard,
}

#[derive(Debug, Clone)]
enum Part {
    Text(String),
    /// Değerler ya da (çok büyükse) yalnızca boy.
    Values(Result<Vec<String>, u128>),
}

/// Aralığın değerleri; aralık çok büyükse `Err(boy)` (değerler üretilmez).
fn range_values(from: &str, to: &str, width: usize) -> Option<Result<Vec<String>, u128>> {
    if let (Ok(a), Ok(b)) = (from.parse::<u64>(), to.parse::<u64>()) {
        if from.len() > 18 || to.len() > 18 {
            return None;
        }
        let n = a.abs_diff(b) + 1;
        if n > MAX_TEMPLATE as u64 {
            return Some(Err(n as u128));
        }
        let values = (0..n)
            .map(|k| if b >= a { a + k } else { a - k })
            .map(|x| format!("{x:0width$}"))
            .collect();
        return Some(Ok(values));
    }
    let (mut fa, mut fb) = (from.chars(), to.chars());
    match (fa.next(), fa.next(), fb.next(), fb.next()) {
        (Some(a), None, Some(b), None)
            if (a.is_ascii_lowercase() && b.is_ascii_lowercase())
                || (a.is_ascii_uppercase() && b.is_ascii_uppercase()) =>
        {
            let (x, y) = (a as u8, b as u8);
            Some(Ok(if x <= y {
                (x..=y).map(|c| (c as char).to_string()).collect()
            } else {
                (y..=x).rev().map(|c| (c as char).to_string()).collect()
            }))
        }
        _ => None,
    }
}

/// `[x-y]` tanınırsa değerleri; değilse None (köşeli ayraç olduğu gibi kalır, ör. IPv6).
fn bracket(inner: &str) -> Option<Result<Vec<String>, u128>> {
    let (a, b) = inner.split_once('-')?;
    if a.is_empty() || b.is_empty() || b.contains('-') {
        return None;
    }
    let width = if a.len() > 1 && a.starts_with('0') {
        a.len()
    } else {
        0
    };
    range_values(a, b, width)
}

/// Şablonu adreslere açar. Sol baştaki aralık en yavaş değişir.
pub fn expand_template(
    template: &str,
    wildcard: Option<&Wildcard>,
) -> Result<Vec<String>, TemplateError> {
    let mut parts: Vec<Part> = Vec::new();
    let mut text = String::new();
    let mut rest = template.trim();
    let star = match wildcard {
        Some(w) if rest.contains('*') => Some(
            range_values(w.from.trim(), w.to.trim(), w.width).ok_or(TemplateError::BadWildcard)?,
        ),
        _ => None,
    };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('[')
            && let Some(close) = after.find(']')
            && let Some(values) = bracket(&after[..close])
        {
            parts.push(Part::Text(std::mem::take(&mut text)));
            parts.push(Part::Values(values));
            rest = &after[close + 1..];
            continue;
        }
        if let (Some(v), Some(after)) = (&star, rest.strip_prefix('*')) {
            parts.push(Part::Text(std::mem::take(&mut text)));
            parts.push(Part::Values(v.clone()));
            rest = after;
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    parts.push(Part::Text(text));

    let mut total: u128 = 1;
    let mut any = false;
    for p in &parts {
        if let Part::Values(v) = p {
            any = true;
            let n = v.as_ref().map_or_else(|n| *n, |v| v.len() as u128);
            total = total.saturating_mul(n);
        }
    }
    if !any {
        return Err(TemplateError::NoPattern);
    }
    if total > MAX_TEMPLATE as u128 {
        return Err(TemplateError::TooMany(total));
    }
    let mut out = vec![String::new()];
    for p in parts {
        match p {
            Part::Text(t) => out.iter_mut().for_each(|s| s.push_str(&t)),
            Part::Values(v) => {
                let v = v.unwrap_or_default();
                out = out
                    .iter()
                    .flat_map(|s| v.iter().map(move |x| format!("{s}{x}")))
                    .collect();
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_links_in_mixed_text() {
        let text = r#"Selam, dosyalar: https://a.example/x.zip, ayrıca (bkz. https://a.example/wiki/Foo_(bar)).
[url=https://forum.example/f.rar]indir[/url] ve [ayna](https://m.example/f.rar)
<a href="https://h.example/p?a=1&amp;b=2">x</a> <https://angle.example/k.iso>
tekrar: https://a.example/x.zip  sözcük içi: xhttps://no.example/ yok"#;
        let e = extract(text);
        assert_eq!(
            e.links,
            [
                "https://a.example/x.zip",
                "https://a.example/wiki/Foo_(bar)",
                "https://forum.example/f.rar",
                "https://m.example/f.rar",
                "https://h.example/p?a=1&b=2",
                "https://angle.example/k.iso",
            ]
        );
        assert!(e.unsupported.is_empty());
    }

    #[test]
    fn decodes_download_manager_schemes() {
        // thunder: base64("AAhttps://t.example/a.zipZZ")
        let thunder = "thunder://QUFodHRwczovL3QuZXhhbXBsZS9hLnppcFpa";
        assert_eq!(classify(thunder).unwrap(), "https://t.example/a.zip");
        // flashget: base64("[FLASHGET]https://f.example/b.zip[FLASHGET]") + "&abc"
        let flashget =
            "Flashget://W0ZMQVNIR0VUXWh0dHBzOi8vZi5leGFtcGxlL2IuemlwW0ZMQVNIR0VUXQ==&abc";
        assert_eq!(classify(flashget).unwrap(), "https://f.example/b.zip");
        // qqdl: base64("https://q.example/c.zip")
        assert_eq!(
            classify("qqdl://aHR0cHM6Ly9xLmV4YW1wbGUvYy56aXA=").unwrap(),
            "https://q.example/c.zip"
        );
        assert!(classify("thunder://!!!").is_err());
    }

    #[test]
    fn ftp_and_magnet_are_listed_with_a_reason() {
        let e = extract("ftp://f.example/a.iso magnet:?xt=urn:btih:abc https://ok.example/b");
        assert_eq!(e.links, ["https://ok.example/b"]);
        assert_eq!(e.unsupported.len(), 2);
        assert!(e.unsupported[0].reason.contains("FTP"));
        assert!(e.unsupported[1].reason.contains("magnet"));
        assert!(classify("javascript:alert(1)").is_err());
        assert!(classify("https://").is_err());
    }

    #[test]
    fn base64_round_trips_known_values() {
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert_eq!(base64_decode("aGk").unwrap(), b"hi");
        assert_eq!(base64_decode("_-8").unwrap(), [0xff, 0xef]);
        assert!(base64_decode("a").is_none());
        for v in [&b""[..], b"f", b"fo", b"foo", b"foob", "ağ".as_bytes()] {
            assert_eq!(base64_decode(&base64_encode(v)).unwrap(), v);
        }
        assert_eq!(base64_encode(b"fo"), "Zm8=");
    }

    #[test]
    fn template_ranges_and_padding() {
        let v = expand_template("https://x.example/img[01-03]_[a-b].jpg", None).unwrap();
        assert_eq!(
            v,
            [
                "https://x.example/img01_a.jpg",
                "https://x.example/img01_b.jpg",
                "https://x.example/img02_a.jpg",
                "https://x.example/img02_b.jpg",
                "https://x.example/img03_a.jpg",
                "https://x.example/img03_b.jpg",
            ]
        );
        assert_eq!(
            expand_template("https://x.example/[3-1]", None).unwrap(),
            [
                "https://x.example/3",
                "https://x.example/2",
                "https://x.example/1"
            ]
        );
        // IPv6 ana bilgisayar ve [abc] aralık sayılmaz.
        assert_eq!(
            expand_template("http://[::1]/f[abc]/[1-2]", None).unwrap(),
            ["http://[::1]/f[abc]/1", "http://[::1]/f[abc]/2"]
        );
    }

    #[test]
    fn template_wildcard_and_limits() {
        let w = Wildcard {
            from: "8".into(),
            to: "10".into(),
            width: 3,
        };
        assert_eq!(
            expand_template("https://x.example/p*.png", Some(&w)).unwrap(),
            [
                "https://x.example/p008.png",
                "https://x.example/p009.png",
                "https://x.example/p010.png"
            ]
        );
        assert_eq!(
            expand_template("https://x.example/a", None),
            Err(TemplateError::NoPattern)
        );
        assert_eq!(
            expand_template("https://x.example/[1-200]/[1-100]", None),
            Err(TemplateError::TooMany(20_000))
        );
        assert_eq!(
            expand_template("https://x.example/[0-99999999]", None),
            Err(TemplateError::TooMany(100_000_000))
        );
        let bad = Wildcard {
            from: "a".into(),
            to: "9".into(),
            width: 0,
        };
        assert_eq!(
            expand_template("https://x.example/*", Some(&bad)),
            Err(TemplateError::BadWildcard)
        );
    }
}

#[cfg(test)]
mod prefix_probe {
    #[test]
    fn every_prefix_finishes() {
        let t = "https://127.0.0.1:64046/galeri/foto[001-120]_[a-c].jpg";
        for i in 1..=t.len() {
            if t.is_char_boundary(i) {
                let _ = super::expand_template(&t[..i], None);
                let _ = super::extract(&t[..i]);
            }
        }
    }
}
