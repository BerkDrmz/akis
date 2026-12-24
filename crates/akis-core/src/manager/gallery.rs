//! Resim galerileri (J01): tanınan siteler ve `gallery-dl`'in satır satır JSON çıktısı.
//! İndirme işinin kendisi `gallery_run` içindedir.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[derive(Debug, Clone, Serialize)]
pub struct GallerySiteInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub domains: &'static [&'static str],
}

/// J01: Doğrudan tanınan galeri siteleri (`gallery-dl` diğer siteleri de destekler).
pub const KNOWN_GALLERY_SITES: &[GallerySiteInfo] = &[
    GallerySiteInfo {
        id: "wikimedia",
        name: "Wikimedia Commons",
        domains: &["commons.wikimedia.org"],
    },
    GallerySiteInfo {
        id: "flickr",
        name: "Flickr",
        domains: &["flickr.com", "flic.kr"],
    },
    GallerySiteInfo {
        id: "deviantart",
        name: "DeviantArt",
        domains: &["deviantart.com"],
    },
    GallerySiteInfo {
        id: "artstation",
        name: "ArtStation",
        domains: &["artstation.com"],
    },
    GallerySiteInfo {
        id: "imgur",
        name: "Imgur",
        domains: &["imgur.com"],
    },
    GallerySiteInfo {
        id: "pixiv",
        name: "Pixiv",
        domains: &["pixiv.net"],
    },
    GallerySiteInfo {
        id: "pinterest",
        name: "Pinterest",
        domains: &["pinterest.com", "pin.it"],
    },
    GallerySiteInfo {
        id: "danbooru",
        name: "Danbooru",
        domains: &["danbooru.donmai.us"],
    },
    GallerySiteInfo {
        id: "gelbooru",
        name: "Gelbooru",
        domains: &["gelbooru.com"],
    },
    GallerySiteInfo {
        id: "tumblr",
        name: "Tumblr",
        domains: &["tumblr.com"],
    },
    GallerySiteInfo {
        id: "bluesky",
        name: "Bluesky",
        domains: &["bsky.app"],
    },
];

pub fn detect_gallery_site(raw_url: &str) -> Option<&'static GallerySiteInfo> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    KNOWN_GALLERY_SITES.iter().find(|site| {
        site.domains
            .iter()
            .any(|d| host == *d || host.ends_with(&format!(".{d}")))
    })
}

/// Tek başına yapıştırılan adres galeri ekranını açmalı mı? Sitenin ana sayfası galeri, resmin
/// kendi adresi de (`i.imgur.com/a.jpg`) galeri değildir; ikincisi sıradan indirmedir.
pub fn looks_like_gallery_url(raw_url: &str) -> bool {
    let Some(site) = detect_gallery_site(raw_url) else {
        return false;
    };
    let Ok(u) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host);
    if u.path().trim_matches('/').is_empty() && u.query().is_none() {
        return !site.domains.contains(&bare);
    }
    // Wikimedia'da "File:Ad.jpg" resmin kendisi değil, sayfasıdır.
    site.id == "wikimedia" || !has_media_extension(u.path())
}

fn has_media_extension(path: &str) -> bool {
    const EXTS: &[&str] = &[
        "jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "tif", "tiff", "svg", "mp4", "webm",
        "gifv", "zip",
    ];
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GalleryStartRequest {
    pub url: String,
    /// Klasörün adı; yoksa galerinin başlığı.
    pub title: Option<String>,
    /// Galeri klasörünün içine açılacağı klasör.
    pub dir: Option<PathBuf>,
    pub max_files: Option<usize>,
    /// Oturumun açık olduğu tarayıcı.
    pub cookie_browser: Option<String>,
    pub cookie_profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GalleryImage {
    pub url: String,
    pub filename: String,
    /// Sitenin istediği başlıklar (çoğunlukla Referer).
    pub headers: Vec<(String, String)>,
}

/// gallery-dl çıktısının bir satırından anlaşılan.
#[derive(Debug, Clone, PartialEq)]
pub enum GalleryLine {
    Title(String),
    Image(GalleryImage),
    /// gallery-dl hatayı da çıktıya yazar ve yine 0 ile çıkabilir.
    Error {
        kind: String,
        message: String,
    },
}

/// Bir JSON satırı: `[2, {bilgi}]` klasör, `[3, adres, {bilgi}]` dosya, `[-1, {hata}]`.
pub fn parse_line(line: &str) -> Option<GalleryLine> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let a = v.as_array()?;
    match a.first()?.as_i64()? {
        2 => title_of(a.get(1)?).map(GalleryLine::Title),
        3 => {
            let url = a.get(1)?.as_str()?;
            let meta = a.get(2).unwrap_or(&Value::Null);
            Some(GalleryLine::Image(GalleryImage {
                url: url.to_string(),
                filename: image_filename(url, meta),
                headers: headers_of(meta),
            }))
        }
        -1 => {
            let text = |k: &str| {
                a.get(1)
                    .and_then(|m| m.get(k))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            Some(GalleryLine::Error {
                kind: text("error"),
                message: text("message"),
            })
        }
        _ => None,
    }
}

/// `ytdl:` ve `text:` gibi dosya olmayan girdiler indirilmez.
pub fn is_gallery_file(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

fn text_at(meta: &Value, path: &[&str]) -> Option<String> {
    let mut v = meta;
    for k in path {
        v = v.get(k)?;
    }
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Galerinin adı. Bir kişinin sayfasında her gönderinin kendi başlığı vardır; orada kişinin adı
/// kullanılır.
fn title_of(meta: &Value) -> Option<String> {
    let first = |paths: &[&[&str]]| paths.iter().find_map(|p| text_at(meta, p));
    let sub = text_at(meta, &["subcategory"]).unwrap_or_default();
    let person = || {
        first(&[
            &["user", "name"],
            &["user", "username"],
            &["author", "username"],
            &["author", "name"],
            &["author", "handle"],
            &["artist", "username"],
            &["username"],
            &["user"],
            &["blog_name"],
            &["blog", "name"],
        ])
    };
    let set = first(&[
        &["album", "title"],
        &["album"],
        &["gallery", "title"],
        &["board", "name"],
        &["collection", "title"],
        &["search_tags"],
    ]);
    if set.is_some() {
        return set;
    }
    // Viki kategorisinde `title` ilk resmin adıdır; kategorinin adı `page`'dedir.
    if sub == "category"
        && let Some(p) = text_at(meta, &["page"])
    {
        let name = p.split_once(':').map_or(p.as_str(), |(_, n)| n);
        return Some(name.replace('_', " ").trim().to_string());
    }
    const PEOPLE: &[&str] = &[
        "user", "artist", "artworks", "gallery", "timeline", "media", "posts", "profile", "blog",
        "favorite", "likes",
    ];
    if PEOPLE.contains(&sub.as_str())
        && let Some(p) = person()
    {
        return Some(p);
    }
    first(&[&["title"], &["page"]]).or_else(person)
}

fn headers_of(meta: &Value) -> Vec<(String, String)> {
    let clean = |s: &str| !s.is_empty() && !s.contains(char::is_control);
    let mut out: Vec<(String, String)> = meta
        .get("_http_headers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .filter(|(k, v)| clean(k) && clean(v))
        .collect();
    if out.is_empty()
        && let Some(r) = text_at(meta, &["referer"]).filter(|r| r.starts_with("http") && clean(r))
    {
        out.push(("Referer".into(), r));
    }
    out
}

fn image_filename(url: &str, meta: &Value) -> String {
    let path = Url::parse(url).map(|u| u.path().to_string());
    let path = Path::new(path.as_deref().unwrap_or(""));
    let ext = text_at(meta, &["extension"])
        .or_else(|| Some(path.extension()?.to_str()?.to_string()))
        .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| (1..=5).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "jpg".into());
    let stem = text_at(meta, &["filename"])
        .or_else(|| Some(path.file_stem()?.to_str()?.to_string()))
        .unwrap_or_default();
    let stem: String = stem.replace(['/', '\\'], "_").chars().take(100).collect();
    let stem = crate::name::sanitize(&stem).unwrap_or_else(|| "resim".into());
    let stem = stem.strip_suffix(&format!(".{ext}")).unwrap_or(&stem);
    // Albümde sıra korunur: dosya adları çoğu sitede rastgele harflerdir.
    let number = |k: &str| meta.get(k).and_then(Value::as_u64);
    match (number("num"), number("count")) {
        (Some(n), Some(c)) if c > 1 && n > 0 => {
            let width = c.to_string().len().max(2);
            format!("{n:0width$} {stem}.{ext}")
        }
        _ => format!("{stem}.{ext}"),
    }
}

/// Başlık bilinmiyorsa klasör adı: "Imgur abc123".
pub fn fallback_title(raw_url: &str) -> String {
    let Ok(u) = Url::parse(raw_url) else {
        return "Galeri".into();
    };
    let site = detect_gallery_site(raw_url)
        .map(|s| s.name.to_string())
        .or_else(|| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_else(|| "Galeri".into());
    let last = u
        .path_segments()
        .and_then(|s| s.rev().find(|x| !x.is_empty()))
        .unwrap_or("");
    format!("{site} {last}").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_or_home_page_is_not_a_gallery() {
        for yes in [
            "https://imgur.com/a/abc123",
            "https://ornek.tumblr.com/",
            "https://commons.wikimedia.org/wiki/File:Galata.jpg",
            "https://www.flickr.com/photos/nasa/albums/1",
        ] {
            assert!(looks_like_gallery_url(yes), "{yes}");
        }
        for no in [
            "https://i.imgur.com/abc.jpg",
            "https://imgur.com/",
            "https://www.flickr.com",
            "https://ornek.test/a",
        ] {
            assert!(!looks_like_gallery_url(no), "{no}");
        }
    }

    #[test]
    fn lines_become_title_image_or_error() {
        let title = |s: &str| match parse_line(s) {
            Some(GalleryLine::Title(t)) => t,
            x => panic!("{x:?}"),
        };
        assert_eq!(
            title(r#"[2,{"subcategory":"album","title":"Tek resim","album":{"title":"Boğaz"}}]"#),
            "Boğaz"
        );
        assert_eq!(
            title(
                r#"[2,{"subcategory":"category","page":"Category:Van_Gölü","title":"File:A.jpg"}]"#
            ),
            "Van Gölü"
        );
        assert_eq!(
            title(r#"[2,{"subcategory":"user","title":"Bir gönderi","user":{"name":"Deniz"}}]"#),
            "Deniz"
        );
        assert_eq!(
            parse_line(
                r#"[3,"https://c.test/x/k.JPG?s=1",{"filename":"köprü/1","extension":"JPG","num":3,"count":120,"_http_headers":{"Referer":"https://p.test/","Bos":null},"_extractor":"<class>"}]"#
            ),
            Some(GalleryLine::Image(GalleryImage {
                url: "https://c.test/x/k.JPG?s=1".into(),
                filename: "003 köprü_1.jpg".into(),
                headers: vec![("Referer".into(), "https://p.test/".into())],
            }))
        );
        assert_eq!(
            parse_line(r#"[-1,{"error":"AuthRequired","message":"giriş"}]"#),
            Some(GalleryLine::Error {
                kind: "AuthRequired".into(),
                message: "giriş".into()
            })
        );
        assert_eq!(parse_line("[6,\"https://x.test\",{}]"), None);
        assert_eq!(parse_line("[gallery-dl][info] bekleniyor"), None);
    }

    #[test]
    fn file_names_fall_back_to_the_address() {
        assert_eq!(
            image_filename("https://c.test/a/b.png", &Value::Null),
            "b.png"
        );
        assert_eq!(image_filename("https://c.test/", &Value::Null), "resim.jpg");
        assert!(!is_gallery_file("ytdl:https://x.test/v"));
    }

    #[test]
    fn untitled_gallery_is_named_after_its_address() {
        assert_eq!(
            fallback_title("https://imgur.com/a/abc123/"),
            "Imgur abc123"
        );
        assert_eq!(fallback_title("https://www.ornek.test/"), "ornek.test");
    }
}
