//! Bağlantı toplayıcı ve paketleme motoru (M4: G01–G08).
//!
//! - G01: Sayfa adresinden, metinden, panodan ve liste dosyalarından bağlantı toplama.
//! - G02: Çok parçalı arşivleri (`.partN.rar`, `.7z.001`, `.zip.001`, `.r00`) tek pakette,
//!   klasör / sayfa / HF / GitHub / Drive / Click'n'Load öğelerini kendi paketinde, kalanları
//!   "Çeşitli dosyalar" altında toplama.
//! - G03: HTTP/HTTPS "Index of" dizin sayfaları ve FTP/FTPS/FTPES klasörlerini yinelemeli
//!   tarama (derinlik 0–10, varsayılan 3, uzantı filtresi).
//! - G04: Hugging Face model/veri seti/klasörü (dal/etiket/commit, SHA-256, HF token, 429
//!   beklemesi) ve GitHub Release (`latest` dahil).
//! - G05: Google Drive paylaşılan klasörleri (Docs/Sheets/Slides → docx/xlsx/pptx, Drawings →
//!   png, 50 öğe sınırı uyarısı, ad temizleme).
//! - G06: Çevrimiçi / Çevrimdışı (404) / Giriş gerekli / Meşgul / web sayfası denetimi.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use url::Url;

use super::{Manager, ManagerError};
use crate::name;

const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
const MAX_CRAWL_PAGES: usize = 64;
const MAX_ITEMS: usize = 5_000;
const CHECK_CONCURRENCY: usize = 6;
const REQ_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UrlTargetKind {
    Magnet,
    Gallery,
    Video,
    WebPage,
    DirectFile,
}

/// A03: Tekil bağlantının türünü belirler (Magnet → BitTorrent, Galeri → Galeri sekmesi,
/// Video → Video penceresi, Web sayfası/dizin/HF/GH Release/Drive klasörü → Bağlantı Toplayıcı,
/// Doğrudan dosya → normal indirme).
pub fn classify_url_target(raw: &str) -> UrlTargetKind {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().starts_with("magnet:?") {
        return UrlTargetKind::Magnet;
    }
    if super::gallery::looks_like_gallery_url(trimmed) {
        return UrlTargetKind::Gallery;
    }
    if super::video::looks_like_video_url(trimmed) {
        return UrlTargetKind::Video;
    }
    let Ok(parsed) = Url::parse(trimmed) else {
        return UrlTargetKind::DirectFile;
    };
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return UrlTargetKind::DirectFile;
    }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let path = parsed.path();
    let lower_path = path.to_ascii_lowercase();

    // Doğrudan dosya barındırıcı (H01) dosya linkleri normal indirme olarak kalmalı.
    if (host.contains("drive.google.com") && lower_path.contains("/file/d/"))
        || (host.contains("mediafire.com") && lower_path.contains("/file/"))
        || host.contains("gofile.io")
        || host.contains("rapidgator.")
    {
        return UrlTargetKind::DirectFile;
    }

    // G04–G05: Hugging Face, GitHub Release, Google Drive klasör → Bağlantı Toplayıcı.
    if parse_huggingface_url(trimmed).is_some()
        || parse_github_release_url(trimmed).is_some()
        || parse_gdrive_folder_id(trimmed).is_some()
    {
        return UrlTargetKind::WebPage;
    }

    // Dizin (`/` ile biten) veya açık web sayfası uzantısı (`.html`, `.htm`, `.php`, `.asp`, `.aspx`).
    if path.is_empty() || path.ends_with('/') {
        return UrlTargetKind::WebPage;
    }
    let last_seg = path.rsplit('/').next().unwrap_or("");
    if let Some((_, ext)) = last_seg.rsplit_once('.') {
        let ext_l = ext.to_ascii_lowercase();
        if matches!(
            ext_l.as_str(),
            "html" | "htm" | "xhtml" | "php" | "asp" | "aspx" | "jsp"
        ) {
            return UrlTargetKind::WebPage;
        }
        return UrlTargetKind::DirectFile;
    }
    // Uzantısız ve dosya sorgu parametresi taşımayan sıradan web sayfası yolu → Bağlantı Toplayıcı.
    let q = parsed.query().unwrap_or("").to_ascii_lowercase();
    if q.contains("download=") || q.contains("file=") || q.contains("attachment") {
        return UrlTargetKind::DirectFile;
    }
    UrlTargetKind::WebPage
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    Archive,
    Folder,
    HuggingFace,
    GitHubRelease,
    GoogleDrive,
    ClickNLoad,
    Page,
    Misc,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    #[default]
    Unchecked,
    Online,
    Offline,
    LoginRequired,
    Busy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrabItem {
    pub url: String,
    pub name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub status: LinkStatus,
    pub is_html: bool,
    pub checked: bool,
    pub package_hint: Option<String>,
    pub package_kind: Option<PackageKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrabPackage {
    pub id: String,
    pub name: String,
    pub kind: PackageKind,
    pub note: Option<String>,
    pub items: Vec<GrabItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GrabResult {
    pub packages: Vec<GrabPackage>,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GrabOptions {
    /// Klasör tarama derinliği (0..=10, varsayılan 3; G03).
    pub depth: Option<u8>,
    /// Uzantı filtresi (boşsa hepsi; ör. `["pdf", "zip"]`).
    pub extensions: Vec<String>,
    /// Erişim kısıtlı Hugging Face modelleri için isteğe bağlı belirteç (G04).
    pub hf_token: Option<String>,
    /// Google Drive / özel sayfalar için isteğe bağlı Cookie başlığı.
    pub cookie: Option<String>,
}

/// Çok parçalı arşiv kökü çıkarır (G02): `dosya.part01.rar` → `dosya`, `arsiv.7z.001` → `arsiv`.
pub fn multipart_stem(filename: &str) -> Option<String> {
    let f = filename.trim();
    let lower = f.to_ascii_lowercase();
    // `.partN.rar` / `.partNN.rar` / `.partN.exe`
    if let Some(dot_ext) = lower.rfind('.') {
        let ext = &lower[dot_ext + 1..];
        let before_ext = &f[..dot_ext];
        let before_lower = &lower[..dot_ext];
        if matches!(ext, "rar" | "exe")
            && let Some(pidx) = before_lower.rfind(".part")
        {
            let digits = &before_lower[pidx + 5..];
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(before_ext[..pidx].to_string());
            }
        }
        // `.7z.001`, `.zip.001`, `.rar.001`, `.tar.gz.001`, `.001`
        if ext.len() == 3 && ext.bytes().all(|b| b.is_ascii_digit()) {
            let mut stem = before_ext;
            for suf in [
                ".tar.gz", ".tar.xz", ".tar.bz2", ".7z", ".zip", ".rar", ".tar",
            ] {
                if stem.to_ascii_lowercase().ends_with(suf) {
                    stem = &stem[..stem.len() - suf.len()];
                    break;
                }
            }
            if !stem.is_empty() {
                return Some(stem.to_string());
            }
        }
        // Eski RAR parçaları: `.r00`, `.r01`, `.z01`
        if ext.len() == 3
            && (ext.starts_with('r') || ext.starts_with('z'))
            && ext[1..].bytes().all(|b| b.is_ascii_digit())
            && !before_ext.is_empty()
        {
            return Some(before_ext.to_string());
        }
    }
    None
}

/// Öğeleri kurallara göre paketler (G02): çok parçalı arşivler tek paket, özel kaynaklar kendi
/// paketinde, kalanlar sayfa adı ya da "Çeşitli dosyalar" altında.
pub fn group_into_packages(items: Vec<GrabItem>, fallback_title: Option<&str>) -> Vec<GrabPackage> {
    let mut by_key: BTreeMap<(u8, String), (PackageKind, Vec<GrabItem>)> = BTreeMap::new();
    // Çok parçalı arşivleri önce belirle (aynı kökten ≥ 2 dosya varsa veya açık parça adıysa).
    for item in items {
        let (priority, key, kind) = if let Some(stem) = multipart_stem(&item.name) {
            (0u8, stem, PackageKind::Archive)
        } else if let Some(hint) = &item.package_hint {
            (
                1u8,
                hint.clone(),
                item.package_kind.unwrap_or(PackageKind::Folder),
            )
        } else if let Some(title) = fallback_title.filter(|s| !s.trim().is_empty()) {
            (2u8, title.trim().to_string(), PackageKind::Page)
        } else {
            (3u8, "Çeşitli dosyalar".to_string(), PackageKind::Misc)
        };
        by_key
            .entry((priority, key))
            .or_insert_with(|| (kind, Vec::new()))
            .1
            .push(item);
    }

    by_key
        .into_iter()
        .enumerate()
        .map(|(i, ((_, pkg_name), (kind, items)))| GrabPackage {
            id: format!("pkg-{i}"),
            name: pkg_name,
            kind,
            note: None,
            items,
        })
        .collect()
}

/// Hugging Face URL ayrıştırıcısı (G04): model, veri seti, dal/etiket/commit ve alt klasör.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HfTarget {
    pub is_dataset: bool,
    pub repo: String,
    pub revision: String,
    pub subpath: String,
}

pub fn parse_huggingface_url(raw: &str) -> Option<HfTarget> {
    let u = Url::parse(raw.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host != "huggingface.co" && host != "www.huggingface.co" {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return None;
    }
    let (is_dataset, rest) = if segs[0] == "datasets" {
        if segs.len() < 3 {
            return None;
        }
        (true, &segs[1..])
    } else if matches!(segs[0], "spaces" | "docs" | "blog" | "settings" | "login") {
        return None;
    } else {
        (false, &segs[..])
    };
    let repo = format!("{}/{}", rest[0], rest[1]);
    let (revision, subpath) = if rest.len() >= 4 && (rest[2] == "tree" || rest[2] == "blob") {
        (rest[3].to_string(), rest[4..].join("/"))
    } else {
        ("main".to_string(), String::new())
    };
    Some(HfTarget {
        is_dataset,
        repo,
        revision,
        subpath,
    })
}

/// GitHub Release URL ayrıştırıcısı (G04): `releases`, `releases/latest`, `releases/tag/<tag>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhReleaseTarget {
    pub owner: String,
    pub repo: String,
    pub tag: Option<String>,
}

pub fn parse_github_release_url(raw: &str) -> Option<GhReleaseTarget> {
    let u = Url::parse(raw.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host != "github.com" && host != "www.github.com" {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() < 3 || segs[2] != "releases" {
        return None;
    }
    let tag = if segs.len() >= 5 && segs[3] == "tag" {
        Some(segs[4].to_string())
    } else {
        None
    };
    Some(GhReleaseTarget {
        owner: segs[0].into(),
        repo: segs[1].into(),
        tag,
    })
}

/// Google Drive paylaşılan klasör kimliği (G05).
pub fn parse_gdrive_folder_id(raw: &str) -> Option<String> {
    let u = Url::parse(raw.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host != "drive.google.com" {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    for w in segs.windows(2) {
        if w[0] == "folders" && !w[1].is_empty() {
            return Some(w[1].to_string());
        }
    }
    if let Some((_, id)) = u.query_pairs().find(|(k, _)| k == "id")
        && u.path().contains("folder")
    {
        return Some(id.into_owned());
    }
    None
}

/// Google Docs/Sheets/Slides/Drawings dosya dönüştürme haritası (G05).
pub fn gdrive_export_target(file_id: &str, mime: &str, raw_name: &str) -> (String, String) {
    let clean = sanitize_drive_name(raw_name);
    match mime {
        "application/vnd.google-apps.document" => (
            format!("https://docs.google.com/document/d/{file_id}/export?format=docx"),
            ensure_ext(&clean, "docx"),
        ),
        "application/vnd.google-apps.spreadsheet" => (
            format!("https://docs.google.com/spreadsheets/d/{file_id}/export?format=xlsx"),
            ensure_ext(&clean, "xlsx"),
        ),
        "application/vnd.google-apps.presentation" => (
            format!("https://docs.google.com/presentation/d/{file_id}/export?format=pptx"),
            ensure_ext(&clean, "pptx"),
        ),
        "application/vnd.google-apps.drawing" => (
            format!("https://docs.google.com/drawings/d/{file_id}/export/png"),
            ensure_ext(&clean, "png"),
        ),
        _ => (
            format!("https://drive.google.com/uc?export=download&id={file_id}"),
            clean,
        ),
    }
}

fn ensure_ext(base: &str, ext: &str) -> String {
    let suffix = format!(".{ext}");
    if base.to_ascii_lowercase().ends_with(&suffix) {
        base.to_string()
    } else {
        format!("{base}{suffix}")
    }
}

pub fn sanitize_drive_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "dosya".into()
    } else {
        trimmed.chars().take(180).collect()
    }
}

/// HTML "Index of" dizin listesi ayrıştırıcısı (G03): dosyalar ve alt klasörler.
pub fn parse_index_of(base: &Url, html: &str) -> Option<(Vec<Url>, Vec<Url>)> {
    let lower = html.to_ascii_lowercase();
    let looks_like_index = lower.contains("<title>index of")
        || lower.contains("<h1>index of")
        || lower.contains("directory listing for");
    if !looks_like_index {
        return None;
    }
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    for href in extract_attr_values(html, "href") {
        let h = href.trim();
        if h.is_empty()
            || h.starts_with('?')
            || h.starts_with('#')
            || h == "/"
            || h == "../"
            || h == "./"
            || h.starts_with("javascript:")
            || h.starts_with("mailto:")
        {
            continue;
        }
        let Ok(resolved) = base.join(h) else {
            continue;
        };
        if resolved.host_str() != base.host_str() || !resolved.path().starts_with(base.path()) {
            continue;
        }
        if resolved == *base || !seen.insert(resolved.as_str().to_string()) {
            continue;
        }
        if resolved.path().ends_with('/') {
            dirs.push(resolved);
        } else {
            files.push(resolved);
        }
    }
    Some((files, dirs))
}

fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let after = lower[start..].find('>')? + start + 1;
    let end = lower[after..].find("</title>")? + after;
    let title = html[after..end].trim();
    (!title.is_empty()).then(|| title.chars().take(100).collect())
}

/// Hafif HTML öznitelik çıkarıcı (`href="..."`, `src='...'`, `data-src="..."`).
pub fn extract_attr_values(html: &str, attr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let needle = format!("{attr}=");
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find(&needle) {
        let idx = pos + rel;
        // Öznitelik adının başı sınırda olsun (`data-href=` vs `href=` karışmasın).
        if idx > 0 {
            let prev = bytes[idx - 1];
            if prev.is_ascii_alphanumeric() || prev == b'-' || prev == b'_' {
                pos = idx + needle.len();
                continue;
            }
        }
        let mut vstart = idx + needle.len();
        while vstart < bytes.len() && bytes[vstart].is_ascii_whitespace() {
            vstart += 1;
        }
        if vstart >= bytes.len() {
            break;
        }
        let quote = bytes[vstart];
        let (val, next) = if quote == b'"' || quote == b'\'' {
            let rest = &html[vstart + 1..];
            if let Some(end) = rest.find(quote as char) {
                (&rest[..end], vstart + 1 + end + 1)
            } else {
                break;
            }
        } else {
            let rest = &html[vstart..];
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '>' || c == '"')
                .unwrap_or(rest.len());
            (&rest[..end], vstart + end)
        };
        if !val.is_empty() {
            out.push(val.replace("&amp;", "&"));
        }
        pos = next;
    }
    out
}

fn matches_ext(name: &str, exts: &[String]) -> bool {
    if exts.is_empty() {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    let Some(dot) = lower.rfind('.') else {
        return false;
    };
    let ext = &lower[dot + 1..];
    exts.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

fn item_from_url(url: &Url, pkg_hint: Option<String>, pkg_kind: Option<PackageKind>) -> GrabItem {
    let fname = name::from_url(url).unwrap_or_else(|| "dosya".into());
    GrabItem {
        url: url.to_string(),
        name: fname,
        size: None,
        sha256: None,
        status: LinkStatus::Unchecked,
        is_html: false,
        checked: true,
        package_hint: pkg_hint,
        package_kind: pkg_kind,
    }
}

impl Manager {
    /// Varsayılan indirme klasörü (paket alt klasörü için).
    pub fn default_download_dir(&self) -> std::path::PathBuf {
        self.default_dir()
    }

    /// Verilen metin ya da sayfa adresinden bağlantıları toplayıp paketler (G01–G05).
    pub async fn grab_links(
        &self,
        input: &str,
        opts: GrabOptions,
    ) -> Result<GrabResult, ManagerError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(GrabResult::default());
        }
        let exts: Vec<String> = opts
            .extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();

        // Tek satırlık URL ise özel kaynakları (HF, GitHub Release, Drive, Index of, Web sayfası) dene.
        if !trimmed.contains('\n')
            && !trimmed.contains(' ')
            && let Ok(single) = Url::parse(trimmed)
        {
            if let Some(hf) = parse_huggingface_url(trimmed) {
                return self
                    .grab_huggingface(&hf, &exts, opts.hf_token.as_deref())
                    .await;
            }
            if let Some(gh) = parse_github_release_url(trimmed) {
                return self.grab_github_release(&gh, &exts).await;
            }
            if let Some(fid) = parse_gdrive_folder_id(trimmed) {
                return self
                    .grab_gdrive_folder(&fid, &exts, opts.cookie.as_deref())
                    .await;
            }
            if matches!(single.scheme(), "http" | "https") {
                return self
                    .grab_http_page(&single, opts.depth.unwrap_or(3).min(10), &exts)
                    .await;
            }
            if crate::ftp::is_ftp(single.scheme()) {
                return self
                    .grab_ftp_folder(&single, opts.depth.unwrap_or(3).min(10), &exts)
                    .await;
            }
            if matches!(single.scheme(), "dav" | "davs") {
                return self
                    .grab_webdav_folder(trimmed, opts.depth.unwrap_or(3).min(10), &exts)
                    .await;
            }
        }

        // Çoklu metin / yapıştırma / pano (G01).
        let extracted = crate::links::extract(trimmed);
        let mut items = Vec::new();
        for raw in extracted.links {
            if let Ok(u) = Url::parse(&raw) {
                let it = item_from_url(&u, None, None);
                if matches_ext(&it.name, &exts) {
                    items.push(it);
                }
            }
        }
        Ok(GrabResult {
            packages: group_into_packages(items, None),
            notices: Vec::new(),
        })
    }

    /// Bu adrese uyan site kurallarında güvenilen sertifika parmak izleri.
    fn trusted_certs_for(&self, url: &Url) -> Vec<String> {
        crate::rules::resolve(
            &self.rules.read().unwrap(),
            url,
            &crate::rules::DownloadSettings::default(),
        )
        .trusted_certs
    }

    /// Tarama istemcisi, indirmeyle aynı site kurallarıyla: siteye özel şifresiz HTTP izni ve
    /// güvenilen sertifika (ör. kendinden imzalı NAS).
    fn grab_client(&self, url: &Url) -> Result<reqwest::Client, ManagerError> {
        Ok(self.network().client_with(
            self.allow_http_for(url),
            &self.trusted_certs_for(url),
            None,
        )?)
    }

    /// Sayfa isteği; kayıtlı giriş varsa onunla (yalnızca HTTPS, bkz. `authorization`).
    fn grab_get(&self, client: &reqwest::Client, url: &Url) -> reqwest::RequestBuilder {
        let req = client.get(url.clone());
        match self.authorization(url) {
            Some(a) => req.header(reqwest::header::AUTHORIZATION, a),
            None => req,
        }
    }

    async fn grab_http_page(
        &self,
        start: &Url,
        max_depth: u8,
        exts: &[String],
    ) -> Result<GrabResult, ManagerError> {
        let client = self.grab_client(start)?;
        let resp = tokio::time::timeout(REQ_TIMEOUT, self.grab_get(&client, start).send())
            .await
            .map_err(|_| ManagerError::Refused("Sayfa 15 saniyede yanıt vermedi.".into()))?
            .map_err(|e| ManagerError::Refused(crate::download::explain(&e)))?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ManagerError::Refused(
                super::protocols::LOGIN_REFUSED.into(),
            ));
        }
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let final_url = resp.url().clone();
        if !ct.contains("html") && !ct.is_empty() {
            // Doğrudan dosya bağlantısı.
            let it = item_from_url(&final_url, None, None);
            return Ok(GrabResult {
                packages: group_into_packages(vec![it], None),
                notices: Vec::new(),
            });
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let html = String::from_utf8_lossy(&body[..body.len().min(MAX_HTML_BYTES)]).into_owned();

        // G03: "Index of" dizin sayfasıysa derinliğe kadar yinelemeli tara.
        if parse_index_of(&final_url, &html).is_some() {
            let mut visited = HashSet::new();
            visited.insert(final_url.as_str().to_string());
            let mut queue: Vec<(Url, u8, Option<String>)> =
                vec![(final_url.clone(), 0, Some(html))];
            let mut items = Vec::new();
            let mut pages = 0usize;
            while let Some((cur, depth, preloaded)) = queue.pop() {
                if pages >= MAX_CRAWL_PAGES || items.len() >= MAX_ITEMS {
                    break;
                }
                pages += 1;
                let page_html = match preloaded {
                    Some(h) => h,
                    None => {
                        let Ok(Ok(r)) =
                            tokio::time::timeout(REQ_TIMEOUT, self.grab_get(&client, &cur).send())
                                .await
                        else {
                            continue;
                        };
                        let Ok(b) = r.bytes().await else { continue };
                        String::from_utf8_lossy(&b[..b.len().min(MAX_HTML_BYTES)]).into_owned()
                    }
                };
                let Some((files, dirs)) = parse_index_of(&cur, &page_html) else {
                    continue;
                };
                let folder_name = cur
                    .path_segments()
                    .and_then(|mut s| s.rfind(|p| !p.is_empty()))
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| cur.host_str().unwrap_or("Klasör").to_string());
                for f in files {
                    let it =
                        item_from_url(&f, Some(folder_name.clone()), Some(PackageKind::Folder));
                    if matches_ext(&it.name, exts) {
                        items.push(it);
                    }
                }
                if depth < max_depth {
                    for d in dirs {
                        if visited.insert(d.as_str().to_string()) {
                            queue.push((d, depth + 1, None));
                        }
                    }
                }
            }
            return Ok(GrabResult {
                packages: group_into_packages(items, None),
                notices: Vec::new(),
            });
        }

        // G01: Normal web sayfasından bağlantılar ve görseller.
        let title = extract_html_title(&html);
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for attr in ["href", "src", "data-src"] {
            for raw in extract_attr_values(&html, attr) {
                if let Ok(u) = final_url.join(raw.trim())
                    && matches!(u.scheme(), "http" | "https" | "ftp" | "ftps" | "ftpes")
                    && seen.insert(u.as_str().to_string())
                {
                    let it = item_from_url(&u, None, None);
                    if matches_ext(&it.name, exts) {
                        items.push(it);
                    }
                    if items.len() >= MAX_ITEMS {
                        break;
                    }
                }
            }
        }
        Ok(GrabResult {
            packages: group_into_packages(items, title.as_deref()),
            notices: Vec::new(),
        })
    }

    /// G03: FTP / FTPS / FTPES dizinlerini derinliğe kadar yinelemeli tarar.
    async fn grab_ftp_folder(
        &self,
        start: &Url,
        max_depth: u8,
        exts: &[String],
    ) -> Result<GrabResult, ManagerError> {
        let net = self.network();
        let allow_plain = self.allow_http_for(start);
        let trusted = self.trusted_certs_for(start);
        let auth_for = |u: &Url| -> Vec<(String, String)> {
            self.authorization(u)
                .map(|a| vec![("Authorization".into(), a)])
                .unwrap_or_default()
        };
        let looks_like_dir = start.path().is_empty() || start.path().ends_with('/');
        let first_entries = match crate::ftp::list_dir_raw(
            &net,
            start.as_str(),
            &auth_for(start),
            allow_plain,
            &trusted,
        )
        .await
        {
            Ok((mlsd, text)) => parse_ftp_listing(mlsd, &text),
            Err(_) if !looks_like_dir => {
                let it = item_from_url(start, None, None);
                return Ok(GrabResult {
                    packages: group_into_packages(vec![it], None),
                    notices: Vec::new(),
                });
            }
            Err(e) => return Err(ManagerError::Refused(e.to_string())),
        };

        let mut start_dir = start.clone();
        if !start_dir.path().ends_with('/') {
            start_dir.set_path(&format!("{}/", start_dir.path()));
        }
        let mut visited = HashSet::new();
        visited.insert(start_dir.as_str().to_string());
        let mut queue: Vec<(Url, u8, Option<Vec<FtpDirEntry>>)> =
            vec![(start_dir, 0, Some(first_entries))];
        let mut items = Vec::new();
        let mut pages = 0usize;

        while let Some((cur, depth, preloaded)) = queue.pop() {
            if pages >= MAX_CRAWL_PAGES || items.len() >= MAX_ITEMS {
                break;
            }
            pages += 1;
            let entries = match preloaded {
                Some(v) => v,
                None => match crate::ftp::list_dir_raw(
                    &net,
                    cur.as_str(),
                    &auth_for(&cur),
                    allow_plain,
                    &trusted,
                )
                .await
                {
                    Ok((mlsd, text)) => parse_ftp_listing(mlsd, &text),
                    Err(_) => continue,
                },
            };
            let folder_name = cur
                .path_segments()
                .and_then(|mut s| s.rfind(|p| !p.is_empty()))
                .map(|s| s.to_string())
                .unwrap_or_else(|| cur.host_str().unwrap_or("FTP").to_string());
            for e in entries {
                if e.is_dir {
                    if depth < max_depth {
                        let encoded = percent_encoding::utf8_percent_encode(
                            &e.name,
                            percent_encoding::NON_ALPHANUMERIC,
                        )
                        .to_string();
                        if let Ok(next_u) = cur.join(&format!("{encoded}/"))
                            && visited.insert(next_u.as_str().to_string())
                        {
                            queue.push((next_u, depth + 1, None));
                        }
                    }
                } else {
                    if !matches_ext(&e.name, exts) {
                        continue;
                    }
                    let encoded = percent_encoding::utf8_percent_encode(
                        &e.name,
                        percent_encoding::NON_ALPHANUMERIC,
                    )
                    .to_string();
                    if let Ok(file_u) = cur.join(&encoded) {
                        items.push(GrabItem {
                            url: file_u.into(),
                            name: e.name,
                            size: e.size,
                            sha256: None,
                            status: LinkStatus::Online,
                            is_html: false,
                            checked: true,
                            package_hint: Some(folder_name.clone()),
                            package_kind: Some(PackageKind::Folder),
                        });
                        if items.len() >= MAX_ITEMS {
                            break;
                        }
                    }
                }
            }
        }

        Ok(GrabResult {
            packages: group_into_packages(items, None),
            notices: Vec::new(),
        })
    }

    /// #16: WebDAV klasörünü (`dav://`, `davs://`) `PROPFIND` (`Depth: 1`) ile derinliğe kadar
    /// tarar; dosyalar klasör paketleri hâlinde boyutlarıyla döner. Adresteki parola, indirme
    /// eklenirken olduğu gibi anahtar deposuna alınır; şifresiz HTTP'de parola reddedilir.
    async fn grab_webdav_folder(
        &self,
        raw: &str,
        max_depth: u8,
        exts: &[String],
    ) -> Result<GrabResult, ManagerError> {
        // Düz HTTP izni ve geçerlilik `add` ile aynı kuralla; parola anahtar deposuna.
        let http = self.check_url(raw)?;
        let http = self.keep_ftp_password(http)?;
        let mut start = Url::parse(&http)
            .map_err(|_| ManagerError::Refused("Geçersiz WebDAV bağlantısı.".into()))?;
        let client = self.grab_client(&start)?;
        let list = |u: Url| {
            let auth = self.authorization(&u);
            let client = client.clone();
            async move {
                tokio::time::timeout(
                    REQ_TIMEOUT,
                    super::protocols::webdav_list(&client, u.as_str(), auth.as_deref()),
                )
                .await
                .map_err(|_| "WebDAV sunucusu 15 saniyede yanıt vermedi.".to_string())?
            }
        };
        let first = list(start.clone()).await.map_err(ManagerError::Refused)?;
        // Adres bir dosyaysa yanıtta yalnızca kendisi vardır.
        if let [only] = first.as_slice()
            && !only.is_dir
        {
            let it = webdav_item(only, None);
            return Ok(GrabResult {
                packages: group_into_packages(vec![it], None),
                notices: Vec::new(),
            });
        }
        if !start.path().ends_with('/') {
            start.set_path(&format!("{}/", start.path()));
        }
        // Sunucu yüzde kodlarını farklı yazabilir (`%c3%bc` / `%C3%BC`, `ü`): çözülmüş yolla
        // karşılaştırılır.
        let path_of = |u: &Url| {
            percent_encoding::percent_decode_str(u.path())
                .decode_utf8_lossy()
                .trim_end_matches('/')
                .to_string()
        };
        let mut visited = HashSet::new();
        visited.insert(start.as_str().to_string());
        let mut queue: Vec<(Url, u8, Option<Vec<super::protocols::WebDavEntry>>)> =
            vec![(start, 0, Some(first))];
        let mut items = Vec::new();
        let mut notices = Vec::new();
        let mut pages = 0usize;
        while let Some((cur, depth, preloaded)) = queue.pop() {
            if pages >= MAX_CRAWL_PAGES || items.len() >= MAX_ITEMS {
                notices.push(format!(
                    "Tarama {MAX_CRAWL_PAGES} klasörde ya da {MAX_ITEMS} dosyada durdu; liste eksik olabilir."
                ));
                break;
            }
            pages += 1;
            let entries = match preloaded {
                Some(v) => v,
                None => match list(cur.clone()).await {
                    Ok(v) => v,
                    Err(e) => {
                        notices.push(format!("{cur}: {e}"));
                        continue;
                    }
                },
            };
            let folder = cur
                .path_segments()
                .and_then(|mut s| s.rfind(|p| !p.is_empty()))
                .map(|s| {
                    percent_encoding::percent_decode_str(s)
                        .decode_utf8_lossy()
                        .into_owned()
                })
                .unwrap_or_else(|| cur.host_str().unwrap_or("WebDAV").to_string());
            for e in entries {
                let Ok(u) = Url::parse(&e.url) else { continue };
                let (p, base) = (path_of(&u), path_of(&cur));
                // Yanıtın ilk girdisi klasörün kendisidir; başka sunucuya ya da klasörün
                // dışına işaret eden girdi taranmaz.
                if u.origin() != cur.origin() || !p.starts_with(&format!("{base}/")) {
                    continue;
                }
                if e.is_dir {
                    let mut d = u;
                    if !d.path().ends_with('/') {
                        d.set_path(&format!("{}/", d.path()));
                    }
                    if depth < max_depth && visited.insert(d.as_str().to_string()) {
                        queue.push((d, depth + 1, None));
                    }
                } else if matches_ext(&e.name, exts) {
                    items.push(webdav_item(&e, Some(folder.clone())));
                    if items.len() >= MAX_ITEMS {
                        break;
                    }
                }
            }
        }
        Ok(GrabResult {
            packages: group_into_packages(items, None),
            notices,
        })
    }

    /// G04: Hugging Face model/veri seti/klasörü tek paket (SHA-256 + sabit commit + 429 bekleme).
    async fn grab_huggingface(
        &self,
        hf: &HfTarget,
        exts: &[String],
        token: Option<&str>,
    ) -> Result<GrabResult, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        let kind_seg = if hf.is_dataset { "datasets" } else { "models" };
        // Önce sabit commit SHA'yı al (repo üst verisi).
        let meta_url = format!("https://huggingface.co/api/{kind_seg}/{}", hf.repo);
        let mut meta_req = client.get(&meta_url);
        if let Some(tok) = token.filter(|s| !s.trim().is_empty()) {
            meta_req = meta_req.bearer_auth(tok.trim());
        }
        let pinned_rev = match tokio::time::timeout(REQ_TIMEOUT, meta_req.send()).await {
            Ok(Ok(r)) if r.status().is_success() => r
                .text()
                .await
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v.get("sha")?.as_str().map(String::from))
                .unwrap_or_else(|| hf.revision.clone()),
            _ => hf.revision.clone(),
        };

        let subpath = if hf.subpath.is_empty() {
            String::new()
        } else {
            format!("/{}", hf.subpath)
        };
        let tree_url = format!(
            "https://huggingface.co/api/{kind_seg}/{}/tree/{pinned_rev}{subpath}?recursive=true",
            hf.repo
        );
        let mut req = client.get(&tree_url);
        if let Some(tok) = token.filter(|s| !s.trim().is_empty()) {
            req = req.bearer_auth(tok.trim());
        }
        let resp = tokio::time::timeout(REQ_TIMEOUT, req.send())
            .await
            .map_err(|_| ManagerError::Refused("Hugging Face yanıt vermedi.".into()))?
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let wait = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(10);
            return Err(ManagerError::Refused(format!(
                "Hugging Face hız sınırı aşıldı; {wait} sn sonra tekrar deneyin."
            )));
        }
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED
            || resp.status() == reqwest::StatusCode::FORBIDDEN
        {
            return Err(ManagerError::Refused(
                "Bu Hugging Face deposu erişim kısıtlı; HF token girin.".into(),
            ));
        }
        if !resp.status().is_success() {
            return Err(ManagerError::Refused(format!(
                "Hugging Face yanıtı: HTTP {}",
                resp.status().as_u16()
            )));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let entries: Vec<serde_json::Value> =
            serde_json::from_str(&text).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let base_prefix = if hf.is_dataset {
            format!(
                "https://huggingface.co/datasets/{}/resolve/{pinned_rev}",
                hf.repo
            )
        } else {
            format!("https://huggingface.co/{}/resolve/{pinned_rev}", hf.repo)
        };
        let mut items = Vec::new();
        for e in entries {
            if e.get("type").and_then(|v| v.as_str()) != Some("file") {
                continue;
            }
            let Some(path) = e.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            if !matches_ext(path, exts) {
                continue;
            }
            let size = e
                .get("lfs")
                .and_then(|l| l.get("size"))
                .or_else(|| e.get("size"))
                .and_then(|v| v.as_u64());
            let sha256 = e
                .get("lfs")
                .and_then(|l| l.get("oid"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_ascii_lowercase());
            let file_name = path.rsplit('/').next().unwrap_or(path).to_string();
            items.push(GrabItem {
                url: format!("{base_prefix}/{path}"),
                name: file_name,
                size,
                sha256,
                status: LinkStatus::Online,
                is_html: false,
                checked: true,
                package_hint: Some(hf.repo.clone()),
                package_kind: Some(PackageKind::HuggingFace),
            });
        }
        let mut packages = group_into_packages(items, Some(&hf.repo));
        if let Some(p) = packages.first_mut() {
            p.note = Some(format!(
                "commit: {}",
                &pinned_rev[..pinned_rev.len().min(12)]
            ));
        }
        Ok(GrabResult {
            packages,
            notices: Vec::new(),
        })
    }

    /// G04: GitHub Release (`latest` ve etiket) varlıkları tek pakette.
    async fn grab_github_release(
        &self,
        gh: &GhReleaseTarget,
        exts: &[String],
    ) -> Result<GrabResult, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        let api_url = match &gh.tag {
            Some(tag) => format!(
                "https://api.github.com/repos/{}/{}/releases/tags/{tag}",
                gh.owner, gh.repo
            ),
            None => format!(
                "https://api.github.com/repos/{}/{}/releases/latest",
                gh.owner, gh.repo
            ),
        };
        let resp = tokio::time::timeout(
            REQ_TIMEOUT,
            client
                .get(&api_url)
                .header(
                    reqwest::header::USER_AGENT,
                    format!("Akis/{}", env!("CARGO_PKG_VERSION")),
                )
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .send(),
        )
        .await
        .map_err(|_| ManagerError::Refused("GitHub yanıt vermedi.".into()))?
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(ManagerError::Refused(format!(
                "GitHub Release yanıtı: HTTP {}",
                resp.status().as_u16()
            )));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let val: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let tag = val
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or("release");
        let pkg_name = format!("{} {tag}", gh.repo);
        let mut items = Vec::new();
        if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
            for a in assets {
                let Some(url) = a.get("browser_download_url").and_then(|v| v.as_str()) else {
                    continue;
                };
                let fname = a
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("asset")
                    .to_string();
                if !matches_ext(&fname, exts) {
                    continue;
                }
                let size = a.get("size").and_then(|v| v.as_u64());
                let sha256 = a
                    .get("digest")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.strip_prefix("sha256:"))
                    .map(|s| s.to_ascii_lowercase());
                items.push(GrabItem {
                    url: url.into(),
                    name: fname,
                    size,
                    sha256,
                    status: LinkStatus::Online,
                    is_html: false,
                    checked: true,
                    package_hint: Some(pkg_name.clone()),
                    package_kind: Some(PackageKind::GitHubRelease),
                });
            }
        }
        Ok(GrabResult {
            packages: group_into_packages(items, Some(&pkg_name)),
            notices: Vec::new(),
        })
    }

    /// G05: Google Drive paylaşılan klasörleri (Docs/Sheets/Slides/Drawings dönüşümü + 50 öğe sınırı).
    async fn grab_gdrive_folder(
        &self,
        folder_id: &str,
        exts: &[String],
        cookie: Option<&str>,
    ) -> Result<GrabResult, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        let url = format!("https://drive.google.com/embeddedfolderview?id={folder_id}#list");
        let mut req = client.get(&url);
        if let Some(c) = cookie.filter(|s| !s.trim().is_empty()) {
            req = req.header(reqwest::header::COOKIE, c.trim());
        }
        let resp = tokio::time::timeout(REQ_TIMEOUT, req.send())
            .await
            .map_err(|_| ManagerError::Refused("Google Drive yanıt vermedi.".into()))?
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(ManagerError::Refused(format!(
                "Google Drive klasörü okunamadı (HTTP {}).",
                resp.status().as_u16()
            )));
        }
        let html = resp
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let pkg_name = extract_html_title(&html)
            .map(|t| sanitize_drive_name(&t))
            .unwrap_or_else(|| format!("Google Drive ({folder_id})"));

        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for href in extract_attr_values(&html, "href") {
            let (id, mime) = if let Some(rest) = href.split("drive.google.com/file/d/").nth(1) {
                (
                    rest.split('/').next().unwrap_or(""),
                    "application/octet-stream",
                )
            } else if let Some(rest) = href.split("docs.google.com/document/d/").nth(1) {
                (
                    rest.split('/').next().unwrap_or(""),
                    "application/vnd.google-apps.document",
                )
            } else if let Some(rest) = href.split("docs.google.com/spreadsheets/d/").nth(1) {
                (
                    rest.split('/').next().unwrap_or(""),
                    "application/vnd.google-apps.spreadsheet",
                )
            } else if let Some(rest) = href.split("docs.google.com/presentation/d/").nth(1) {
                (
                    rest.split('/').next().unwrap_or(""),
                    "application/vnd.google-apps.presentation",
                )
            } else if let Some(rest) = href.split("docs.google.com/drawings/d/").nth(1) {
                (
                    rest.split('/').next().unwrap_or(""),
                    "application/vnd.google-apps.drawing",
                )
            } else {
                continue;
            };
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            let (dl_url, fname) = gdrive_export_target(id, mime, id);
            if !matches_ext(&fname, exts) {
                continue;
            }
            items.push(GrabItem {
                url: dl_url,
                name: fname,
                size: None,
                sha256: None,
                status: LinkStatus::Online,
                is_html: false,
                checked: true,
                package_hint: Some(pkg_name.clone()),
                package_kind: Some(PackageKind::GoogleDrive),
            });
        }
        let mut notices = Vec::new();
        if items.len() >= 50 {
            notices
                .push("Google Drive herkese açık klasör görünümü ilk 50 öğeyle sınırlıdır.".into());
        }
        Ok(GrabResult {
            packages: group_into_packages(items, Some(&pkg_name)),
            notices,
        })
    }

    /// G06: Bağlantı denetimi (Çevrimiçi / Çevrimdışı 404 / Giriş gerekli / Meşgul / web sayfası).
    pub async fn check_grab_links(&self, urls: Vec<String>) -> HashMap<String, GrabCheck> {
        // Site kuralı aynı olan adresler tek istemciyi (bağlantı havuzunu) paylaşır.
        let net = self.network();
        let mut clients: HashMap<(bool, Vec<String>), reqwest::Client> = HashMap::new();
        let mut jobs = Vec::with_capacity(urls.len());
        for u in urls {
            let parsed = Url::parse(&u).ok();
            let key = parsed.as_ref().map_or_else(Default::default, |p| {
                (self.allow_http_for(p), self.trusted_certs_for(p))
            });
            let client = match clients.get(&key) {
                Some(c) => c.clone(),
                None => {
                    let Ok(c) = net.client_with(key.0, &key.1, None) else {
                        continue;
                    };
                    clients.insert(key, c.clone());
                    c
                }
            };
            let auth = parsed.as_ref().and_then(|p| self.authorization(p));
            jobs.push((u, client, auth));
        }
        let results: Vec<(String, GrabCheck)> = stream::iter(jobs)
            .map(|(u, client, auth)| async move {
                let check = probe_one(&client, &u, auth.as_deref()).await;
                (u, check)
            })
            .buffer_unordered(CHECK_CONCURRENCY)
            .collect()
            .await;
        results.into_iter().collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrabCheck {
    pub status: LinkStatus,
    pub size: Option<u64>,
    pub is_html: bool,
}

async fn probe_one(client: &reqwest::Client, url: &str, auth: Option<&str>) -> GrabCheck {
    let mut req = client.head(url);
    if let Some(a) = auth {
        req = req.header(reqwest::header::AUTHORIZATION, a);
    }
    let res = tokio::time::timeout(Duration::from_secs(10), req.send()).await;
    let Ok(Ok(resp)) = res else {
        return GrabCheck {
            status: LinkStatus::Unchecked,
            size: None,
            is_html: false,
        };
    };
    let code = resp.status().as_u16();
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let size = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let status = match code {
        200..=299 => LinkStatus::Online,
        401 | 403 => LinkStatus::LoginRequired,
        404 | 410 => LinkStatus::Offline,
        429 | 503 => LinkStatus::Busy,
        _ => LinkStatus::Unchecked,
    };
    GrabCheck {
        status,
        size,
        is_html: ct.contains("text/html"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FtpDirEntry {
    name: String,
    is_dir: bool,
    size: Option<u64>,
}

/// WebDAV girdisinden toplayıcı öğesi (adres `http(s)://`; indirme aynı oturum bilgisiyle).
fn webdav_item(e: &super::protocols::WebDavEntry, folder: Option<String>) -> GrabItem {
    GrabItem {
        url: e.url.clone(),
        name: e.name.clone(),
        size: e.size,
        sha256: None,
        status: LinkStatus::Online,
        is_html: false,
        checked: true,
        package_kind: folder.as_ref().map(|_| PackageKind::Folder),
        package_hint: folder,
    }
}

fn parse_ftp_listing(mlsd: bool, text: &str) -> Vec<FtpDirEntry> {
    if mlsd {
        text.lines().filter_map(parse_mlsd_line).collect()
    } else {
        text.lines().filter_map(parse_list_line).collect()
    }
}

fn parse_mlsd_line(line: &str) -> Option<FtpDirEntry> {
    let line = line.trim_end_matches(['\r', '\n']);
    let (facts, raw_name) = line.split_once(' ')?;
    let name = raw_name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        return None;
    }
    let mut is_dir = false;
    let mut size = None;
    for part in facts.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        if k.eq_ignore_ascii_case("type") {
            let vl = v.to_ascii_lowercase();
            if vl == "cdir" || vl == "pdir" {
                return None;
            }
            is_dir = vl == "dir";
        } else if k.eq_ignore_ascii_case("size") {
            size = v.parse::<u64>().ok();
        }
    }
    Some(FtpDirEntry {
        name: name.to_string(),
        is_dir,
        size,
    })
}

fn parse_list_line(line: &str) -> Option<FtpDirEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("total ") {
        return None;
    }
    let first = line.as_bytes()[0];
    if matches!(first, b'-' | b'd' | b'l') && line.len() > 10 {
        let is_dir = first == b'd';
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 9 {
            let size = tokens[4].parse::<u64>().ok();
            let mut rest = line;
            for _ in 0..8 {
                rest = rest.trim_start();
                let end = rest.find(char::is_whitespace)?;
                rest = &rest[end..];
            }
            let name = rest.trim().split(" -> ").next().unwrap_or("").trim();
            if !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\']) {
                return Some(FtpDirEntry {
                    name: name.to_string(),
                    is_dir,
                    size: if is_dir { None } else { size },
                });
            }
        }
        return None;
    }
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() >= 4 {
        let is_dir = tokens[2].eq_ignore_ascii_case("<dir>");
        let size = if is_dir {
            None
        } else {
            tokens[2].parse::<u64>().ok()
        };
        if is_dir || size.is_some() {
            let mut rest = line;
            for _ in 0..3 {
                rest = rest.trim_start();
                let end = rest.find(char::is_whitespace)?;
                rest = &rest[end..];
            }
            let name = rest.trim();
            if !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\']) {
                return Some(FtpDirEntry {
                    name: name.to_string(),
                    is_dir,
                    size,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart_archives_group_into_single_package() {
        assert_eq!(multipart_stem("oyun.part01.rar").as_deref(), Some("oyun"));
        assert_eq!(multipart_stem("oyun.part2.rar").as_deref(), Some("oyun"));
        assert_eq!(multipart_stem("arsiv.7z.001").as_deref(), Some("arsiv"));
        assert_eq!(multipart_stem("yedek.tar.gz.002").as_deref(), Some("yedek"));
        assert_eq!(multipart_stem("eski.r00").as_deref(), Some("eski"));
        assert_eq!(multipart_stem("normal.zip"), None);

        let items = vec![
            item_from_url(&Url::parse("https://a/oyun.part1.rar").unwrap(), None, None),
            item_from_url(&Url::parse("https://a/oyun.part2.rar").unwrap(), None, None),
            item_from_url(&Url::parse("https://a/not.txt").unwrap(), None, None),
        ];
        let pkgs = group_into_packages(items, None);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].name, "oyun");
        assert_eq!(pkgs[0].kind, PackageKind::Archive);
        assert_eq!(pkgs[0].items.len(), 2);
        assert_eq!(pkgs[1].name, "Çeşitli dosyalar");
        assert_eq!(pkgs[1].kind, PackageKind::Misc);
    }

    #[test]
    fn index_of_parser_splits_files_and_subdirs_safely() {
        let base = Url::parse("https://files.example.org/pub/").unwrap();
        let html = r#"
            <html><head><title>Index of /pub/</title></head><body>
            <a href="../">Parent Directory</a>
            <a href="?C=N;O=D">Name</a>
            <a href="sub/">sub/</a>
            <a href="a.tar.gz">a.tar.gz</a>
            <a href="https://evil.other/x.exe">external</a>
            </body></html>
        "#;
        let (files, dirs) = parse_index_of(&base, html).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].as_str(), "https://files.example.org/pub/a.tar.gz");
        assert_eq!(dirs.len(), 1);
        assert_eq!(dirs[0].as_str(), "https://files.example.org/pub/sub/");
    }

    #[test]
    fn parses_hf_github_and_gdrive_urls() {
        let hf = parse_huggingface_url("https://huggingface.co/datasets/org/data/tree/v1/train")
            .unwrap();
        assert!(hf.is_dataset);
        assert_eq!(hf.repo, "org/data");
        assert_eq!(hf.revision, "v1");
        assert_eq!(hf.subpath, "train");

        let gh = parse_github_release_url("https://github.com/rust-lang/rust/releases/tag/1.90.0")
            .unwrap();
        assert_eq!(gh.owner, "rust-lang");
        assert_eq!(gh.repo, "rust");
        assert_eq!(gh.tag.as_deref(), Some("1.90.0"));

        let gh_latest =
            parse_github_release_url("https://github.com/rust-lang/rust/releases/latest").unwrap();
        assert_eq!(gh_latest.tag, None);

        assert_eq!(
            parse_gdrive_folder_id("https://drive.google.com/drive/folders/1AbCdEfGh").as_deref(),
            Some("1AbCdEfGh")
        );
        let (dl, fname) = gdrive_export_target(
            "abc",
            "application/vnd.google-apps.document",
            "Rapor: 2026?",
        );
        assert!(dl.contains("format=docx"));
        assert_eq!(fname, "Rapor_ 2026_.docx");
    }

    #[test]
    fn parses_ftp_mlsd_and_list_entries() {
        let mlsd = "type=pdir; ..\ntype=dir; weights\ntype=file;size=4096; model.gguf\n";
        let entries = parse_ftp_listing(true, mlsd);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].name, "weights");
        assert_eq!(entries[1].name, "model.gguf");
        assert_eq!(entries[1].size, Some(4096));

        let unix = "total 16\ndrwxr-xr-x 2 user grp 4096 Jan 01 12:00 sub\n-rw-r--r-- 1 user grp 999 Jan 01 12:00 a b.iso\n01-01-24 12:00AM <DIR> dosdir\n";
        let list = parse_ftp_listing(false, unix);
        assert_eq!(list.len(), 3);
        assert!(list[0].is_dir && list[0].name == "sub");
        assert!(!list[1].is_dir && list[1].name == "a b.iso" && list[1].size == Some(999));
        assert!(list[2].is_dir && list[2].name == "dosdir");
    }

    #[test]
    fn a03_classifies_magnet_gallery_video_webpage_and_direct_file() {
        assert_eq!(
            classify_url_target("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"),
            UrlTargetKind::Magnet
        );
        assert_eq!(
            classify_url_target("https://www.flickr.com/photos/nasa/albums/123"),
            UrlTargetKind::Gallery
        );
        assert_eq!(
            classify_url_target("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            UrlTargetKind::Video
        );
        assert_eq!(
            classify_url_target("https://github.com/rust-lang/rust/releases/latest"),
            UrlTargetKind::WebPage
        );
        assert_eq!(
            classify_url_target("https://example.org/blog/post.html"),
            UrlTargetKind::WebPage
        );
        assert_eq!(
            classify_url_target("https://example.org/pub/files/"),
            UrlTargetKind::WebPage
        );
        assert_eq!(
            classify_url_target("https://cdn.example.org/releases/app-1.0.zip"),
            UrlTargetKind::DirectFile
        );
        assert_eq!(
            classify_url_target("https://drive.google.com/file/d/1AbCdEf/view"),
            UrlTargetKind::DirectFile
        );
    }
}
