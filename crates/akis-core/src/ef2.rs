//! İndirme listesi içe/dışa aktarma (A12): IDM `.ef2` biçimi ve düz metin listesi.
//!
//! `.ef2` blokları:
//! ```text
//! <
//! https://example.com/a.zip
//! referer: https://example.com/
//! User-Agent: …
//! cookie: …
//! filename: a.zip
//! >
//! ```
//! Parola ve POST verisi içeri alınmaz. Çerezler dışa yalnızca istenirse yazılır.

/// Bir liste öğesi.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ListEntry {
    pub url: String,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub cookie: Option<String>,
    pub name: Option<String>,
}

/// İçe alınacak dosyanın üst sınırı.
pub const MAX_LIST_BYTES: u64 = 64 * 1024 * 1024;

/// UTF-8 / UTF-16 (BOM ile) metni çözer; BOM yoksa UTF-8 (bozuk baytlar değiştirilir).
pub fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |b: &[u8], le: bool| {
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| {
                if le {
                    u16::from_le_bytes(c)
                } else {
                    u16::from_be_bytes(c)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Metin `.ef2` biçiminde mi (ilk dolu satır `<`).
pub fn looks_like_ef2(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .is_some_and(|l| l == "<")
}

fn value(v: &str) -> Option<String> {
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// `.ef2` bloklarını okur. Adresi olmayan bloklar atlanır.
pub fn parse_ef2(text: &str) -> Vec<ListEntry> {
    let mut out = Vec::new();
    let mut cur: Option<ListEntry> = None;
    for line in text.lines() {
        let line = line.trim();
        match line {
            "<" => cur = Some(ListEntry::default()),
            ">" => {
                if let Some(e) = cur.take().filter(|e| !e.url.is_empty()) {
                    out.push(e);
                }
            }
            "" => {}
            _ => {
                let Some(e) = cur.as_mut() else { continue };
                if e.url.is_empty() {
                    e.url = line.to_string();
                    continue;
                }
                let Some((k, v)) = line.split_once(':') else {
                    continue;
                };
                match k.trim().to_ascii_lowercase().as_str() {
                    "referer" => e.referer = value(v),
                    "user-agent" => e.user_agent = value(v),
                    "cookie" => e.cookie = value(v),
                    "filename" => e.name = value(v),
                    // username/password/postdata bilerek alınmaz.
                    _ => {}
                }
            }
        }
    }
    out
}

/// `.ef2` yazar (Windows satır sonlarıyla, IDM'in beklediği gibi).
pub fn write_ef2(entries: &[ListEntry], include_cookies: bool) -> String {
    let mut s = String::new();
    for e in entries {
        s.push_str("<\r\n");
        s.push_str(e.url.trim());
        s.push_str("\r\n");
        if let Some(r) = &e.referer {
            s.push_str(&format!("referer: {r}\r\n"));
        }
        if let Some(ua) = &e.user_agent {
            s.push_str(&format!("User-Agent: {ua}\r\n"));
        }
        if include_cookies && let Some(c) = &e.cookie {
            s.push_str(&format!("cookie: {c}\r\n"));
        }
        if let Some(n) = &e.name {
            s.push_str(&format!("filename: {n}\r\n"));
        }
        s.push_str(">\r\n");
    }
    s
}

/// Her satırda bir adres.
pub fn write_text(entries: &[ListEntry]) -> String {
    entries
        .iter()
        .map(|e| format!("{}\n", e.url.trim()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ef2_round_trip_without_secrets() {
        let src = "<\r\nhttps://a.example/x.zip\r\nreferer: https://a.example/\r\nUser-Agent: Test/1\r\ncookie: s=1\r\nfilename: x.zip\r\npassword: gizli\r\npostdata: a=b\r\n>\r\n<\r\n>\r\n< \nhttps://b.example/y\n>\n";
        assert!(looks_like_ef2(src));
        let list = parse_ef2(src);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].referer.as_deref(), Some("https://a.example/"));
        assert_eq!(list[0].user_agent.as_deref(), Some("Test/1"));
        assert_eq!(list[0].cookie.as_deref(), Some("s=1"));
        assert_eq!(list[0].name.as_deref(), Some("x.zip"));
        assert_eq!(list[1].url, "https://b.example/y");

        let out = write_ef2(&list, false);
        assert!(!out.contains("cookie") && !out.contains("gizli") && !out.contains("postdata"));
        let mut back = parse_ef2(&out);
        back[0].cookie = Some("s=1".into());
        assert_eq!(back, list);
        assert!(write_ef2(&list, true).contains("cookie: s=1"));
        assert_eq!(
            write_text(&list),
            "https://a.example/x.zip\nhttps://b.example/y\n"
        );
    }

    #[test]
    fn decodes_boms() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFa\xC4\x9F"), "ağ");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'<', 0, b'\n', 0]), "<\n");
        assert_eq!(decode_text(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
        assert!(!looks_like_ef2("https://a.example\n"));
    }
}
