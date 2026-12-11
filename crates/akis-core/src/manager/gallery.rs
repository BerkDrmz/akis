//! Resim galerileri çekirdeği (`gallery-dl` entegrasyonu ve Akış'ın kendi HTTP motoruyla 4'erli indirme; J01–J02).
//!
//! - J01: Wikimedia Commons, Flickr, DeviantArt, ArtStation, Imgur, Pixiv, Pinterest, Danbooru,
//!   Gelbooru, Tumblr, Bluesky ve `gallery-dl`'in desteklediği tüm galeriler.
//! - J02: "En fazla N dosya" sınırı; resimler Akış'ın kendi HTTP motoruyla 4'er 4'er indirilir;
//!   "Sürdür" yalnızca daha önce alınmamış yenileri indirir (`seen_urls` kalıcı); durdurunca
//!   inenler diskte kalır; listeden kaldırınca klasör ve dosyalar asla silinmez.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::tools::{ToolKind, ToolUseGuard, find_tool, safe_tool_command};
use super::video::shorten_title_for_path;
use super::{Manager, ManagerError};

pub const GALLERY_RECORDS_KEY: &str = "gallery_records";
pub const GALLERY_CONCURRENCY: usize = 4;
const IMG_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GalleryStatus {
    Idle,
    Running,
    Stopped,
    Done,
    Failed,
}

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

pub fn looks_like_gallery_url(raw_url: &str) -> bool {
    detect_gallery_site(raw_url).is_some()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GalleryImage {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub referer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GalleryRecord {
    pub id: u64,
    pub url: String,
    pub site: String,
    pub title: String,
    pub dir: PathBuf,
    pub max_files: Option<usize>,
    pub seen_urls: Vec<String>,
    pub downloaded_count: usize,
    pub total_known: usize,
    pub status: GalleryStatus,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GalleryStartRequest {
    pub url: String,
    pub title: Option<String>,
    pub dir: Option<PathBuf>,
    pub max_files: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GalleryRunOutcome {
    pub record: GalleryRecord,
    pub newly_downloaded: usize,
    pub skipped_existing: usize,
    pub stopped_early: bool,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `gallery-dl --dump-json` çıktısını çözümler.
/// Desteklenen biçimler:
/// - `gallery-dl` yerel dizi biçimi: `[ [2, {dir meta}], [3, "https://...", {filename, extension, ...}], ... ]`
/// - NDJSON / satır başına `[3, url, meta]` veya `{"url": ..., "filename": ...}` nesneleri.
pub fn parse_gallery_dl_json(raw: &str) -> Result<(Option<String>, Vec<GalleryImage>), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((None, Vec::new()));
    }
    let mut title: Option<String> = None;
    let mut out = Vec::new();
    let mut seq = 0usize;

    let mut handle_entry = |val: &Value| {
        if let Some(arr) = val.as_array() {
            let tag = arr.first().and_then(|v| v.as_i64()).unwrap_or(0);
            if tag == 2
                && let Some(meta) = arr.get(1)
                && title.is_none()
            {
                title = meta
                    .get("title")
                    .or_else(|| meta.get("album"))
                    .or_else(|| meta.get("category"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
            } else if tag == 3
                && let Some(url) = arr.get(1).and_then(|v| v.as_str())
            {
                seq += 1;
                let meta = arr.get(2);
                let filename = build_image_filename(url, meta, seq);
                let id = meta
                    .and_then(|m| {
                        m.get("id")
                            .or_else(|| m.get("post_id"))
                            .or_else(|| m.get("md5"))
                    })
                    .and_then(|v| {
                        v.as_str()
                            .map(String::from)
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    })
                    .unwrap_or_else(|| url.to_string());
                let referer = meta
                    .and_then(|m| m.get("referer").or_else(|| m.get("page_url")))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                out.push(GalleryImage {
                    id,
                    url: url.to_string(),
                    filename,
                    referer,
                });
            }
        } else if let Some(obj) = val.as_object()
            && let Some(url) = obj.get("url").and_then(|v| v.as_str())
        {
            seq += 1;
            let filename = build_image_filename(url, Some(val), seq);
            let id = obj
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or(url)
                .to_string();
            let referer = obj
                .get("referer")
                .and_then(|v| v.as_str())
                .map(String::from);
            out.push(GalleryImage {
                id,
                url: url.to_string(),
                filename,
                referer,
            });
        }
    };

    if let Ok(root) = serde_json::from_str::<Value>(trimmed) {
        if let Some(items) = root.as_array() {
            // Tek bir `[3, url, meta]` mi yoksa giriş listesi mi?
            if items.first().and_then(|v| v.as_i64()).is_some() {
                handle_entry(&root);
            } else {
                for item in items {
                    handle_entry(item);
                }
            }
        } else {
            handle_entry(&root);
        }
    } else {
        for line in trimmed.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                handle_entry(&v);
            }
        }
    }

    Ok((title, out))
}

fn build_image_filename(url: &str, meta: Option<&Value>, seq: usize) -> String {
    let ext = meta
        .and_then(|m| m.get("extension"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.len() <= 8)
        .or_else(|| {
            Url::parse(url)
                .ok()
                .and_then(|u| {
                    Path::new(u.path())
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                })
                .filter(|s| !s.is_empty() && s.len() <= 8)
        })
        .unwrap_or_else(|| "jpg".into());

    let stem = meta
        .and_then(|m| m.get("filename"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Url::parse(url).ok().and_then(|u| {
                Path::new(u.path())
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(String::from)
            })
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("resim-{seq:04}"));

    let safe_stem = sanitize_name(&stem);
    if safe_stem.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
        safe_stem
    } else {
        format!("{safe_stem}.{ext}")
    }
}

fn sanitize_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .take(120)
        .collect();
    let trimmed = cleaned.trim_matches([' ', '.']);
    if trimmed.is_empty() {
        "resim".into()
    } else {
        trimmed.to_string()
    }
}

fn non_colliding_path(dir: &Path, filename: &str) -> PathBuf {
    let first = dir.join(filename);
    if !first.exists() {
        return first;
    }
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("resim");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    for i in 2..10_000 {
        let cand = if ext.is_empty() {
            dir.join(format!("{stem} ({i})"))
        } else {
            dir.join(format!("{stem} ({i}).{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{stem}-{}.{}", now_unix(), ext))
}

impl Manager {
    pub fn list_galleries(&self) -> Vec<GalleryRecord> {
        self.store
            .setting::<Vec<GalleryRecord>>(GALLERY_RECORDS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn save_galleries(&self, list: &Vec<GalleryRecord>) -> Result<(), ManagerError> {
        self.store.set_setting(GALLERY_RECORDS_KEY, list)?;
        Ok(())
    }

    /// J02: Galeriyi listeden kaldırır — indirilen klasör ve dosyalar ASLA silinmez!
    pub fn remove_gallery(&self, id: u64) -> Result<bool, ManagerError> {
        let mut list = self.list_galleries();
        let before = list.len();
        list.retain(|g| g.id != id);
        if list.len() == before {
            return Ok(false);
        }
        self.save_galleries(&list)?;
        Ok(true)
    }

    /// J01: `gallery-dl --dump-json` ile galeri öğelerini listeler.
    pub async fn probe_gallery(
        &self,
        url: &str,
        max_files: Option<usize>,
    ) -> Result<(Option<String>, Vec<GalleryImage>), ManagerError> {
        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let (bin, _) =
            find_tool(ToolKind::GalleryDl, &tools_cfg, Some(&mdir)).ok_or_else(|| {
                ManagerError::Refused(
                    "gallery-dl bulunamadı. Yardımcı Araçlar sekmesinden kurun veya yol seçin."
                        .into(),
                )
            })?;
        let url_owned = url.trim().to_string();
        let work_dir = self.default_dir.clone();

        tokio::task::spawn_blocking(
            move || -> Result<(Option<String>, Vec<GalleryImage>), String> {
                let _guard = ToolUseGuard::acquire(ToolKind::GalleryDl);
                let mut cmd = safe_tool_command(&bin, &work_dir);
                cmd.arg("--dump-json");
                if let Some(n) = max_files
                    && n > 0
                {
                    cmd.args(["--range", &format!("1-{n}")]);
                }
                cmd.arg("--").arg(&url_owned);
                let out = cmd
                    .output()
                    .map_err(|e| format!("gallery-dl çalıştırılamadı: {e}"))?;
                if !out.status.success() {
                    let err_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    return Err(if err_txt.is_empty() {
                        "gallery-dl başarısız oldu.".into()
                    } else {
                        err_txt
                    });
                }
                let stdout = String::from_utf8_lossy(&out.stdout);
                parse_gallery_dl_json(&stdout)
            },
        )
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .map_err(ManagerError::Refused)
    }

    /// Yeni galeri kaydı oluşturur veya aynı URL'deki mevcut kaydı döner (Sürdür için).
    pub fn upsert_gallery_record(
        &self,
        req: &GalleryStartRequest,
    ) -> Result<GalleryRecord, ManagerError> {
        let url = req.url.trim().to_string();
        if url.is_empty() {
            return Err(ManagerError::Refused("Galeri adresi boş olamaz.".into()));
        }
        let mut list = self.list_galleries();
        if let Some(existing) = list.iter_mut().find(|g| g.url == url) {
            if let Some(m) = req.max_files {
                existing.max_files = Some(m);
            }
            if let Some(d) = &req.dir {
                existing.dir = d.clone();
            }
            existing.updated_at = now_unix();
            let rec = existing.clone();
            self.save_galleries(&list)?;
            return Ok(rec);
        }

        let site = detect_gallery_site(&url)
            .map(|s| s.name.to_string())
            .unwrap_or_else(|| {
                Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(String::from))
                    .unwrap_or_else(|| "Galeri".into())
            });
        let title = req
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("{site} galerisi"));
        let dir = req.dir.clone().unwrap_or_else(|| {
            let folder = shorten_title_for_path(&title, &self.default_dir, "");
            self.default_dir
                .join(if folder.is_empty() { "galeri" } else { &folder })
        });
        let next_id = list.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        let now = now_unix();
        let rec = GalleryRecord {
            id: next_id,
            url,
            site,
            title,
            dir,
            max_files: req.max_files.filter(|&n| n > 0),
            seen_urls: Vec::new(),
            downloaded_count: 0,
            total_known: 0,
            status: GalleryStatus::Idle,
            last_error: None,
            created_at: now,
            updated_at: now,
        };
        list.push(rec.clone());
        self.save_galleries(&list)?;
        Ok(rec)
    }

    /// J02: Çözümlenmiş galeri resimlerini Akış'ın kendi HTTP motoruyla 4'er 4'er indirir.
    /// - `max_files` ("En fazla N dosya") sınırını uygular.
    /// - `seen_urls` içindeki daha önce inmiş resimleri atlar ("Sürdür" yalnızca yenilerini alır).
    /// - `stop` sinyali gelirse inen dosyalar diskte korunur ve ilerleme kaydedilir.
    pub async fn download_gallery_items(
        &self,
        record_id: u64,
        items: Vec<GalleryImage>,
        stop: Arc<AtomicBool>,
    ) -> Result<GalleryRunOutcome, ManagerError> {
        let mut list = self.list_galleries();
        let idx = list
            .iter()
            .position(|g| g.id == record_id)
            .ok_or_else(|| ManagerError::Refused("Galeri kaydı bulunamadı.".into()))?;
        list[idx].status = GalleryStatus::Running;
        list[idx].total_known = items.len();
        list[idx].last_error = None;
        list[idx].updated_at = now_unix();
        let dir = list[idx].dir.clone();
        let max_files = list[idx].max_files;
        let seen_set: HashSet<String> = list[idx].seen_urls.iter().cloned().collect();
        self.save_galleries(&list)?;

        fs::create_dir_all(&dir).map_err(|e| ManagerError::Refused(e.to_string()))?;

        // "En fazla N dosya" sınırını ve zaten inmiş öğeleri uygula.
        let capped: Vec<GalleryImage> = match max_files {
            Some(limit) => items.into_iter().take(limit).collect(),
            None => items,
        };
        let mut skipped_existing = 0usize;
        let mut todo = Vec::new();
        for img in capped {
            if seen_set.contains(&img.url) || seen_set.contains(&img.id) {
                skipped_existing += 1;
            } else {
                todo.push(img);
            }
        }

        let allow_http = self.allow_insecure_http.load(Ordering::Relaxed);
        let client = self.network().client_with(allow_http, &[], None)?;
        let sem = Arc::new(tokio::sync::Semaphore::new(GALLERY_CONCURRENCY));
        let mut handles = Vec::new();

        for img in todo {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let c = client.clone();
            let s = sem.clone();
            let d = dir.clone();
            let st = stop.clone();
            handles.push(tokio::spawn(async move {
                let _permit = s.acquire().await.map_err(|_| "iptal".to_string())?;
                if st.load(Ordering::Relaxed) {
                    return Ok::<Option<(String, String)>, String>(None);
                }
                let mut req = c.get(&img.url);
                if let Some(ref r) = img.referer {
                    req = req.header("Referer", r.as_str());
                }
                let resp = tokio::time::timeout(IMG_TIMEOUT, req.send())
                    .await
                    .map_err(|_| "zaman aşımı".to_string())?
                    .map_err(|e| e.to_string())?;
                if !resp.status().is_success() {
                    return Err(format!(
                        "HTTP {} ({})",
                        resp.status().as_u16(),
                        img.filename
                    ));
                }
                let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
                let target = non_colliding_path(&d, &img.filename);
                fs::write(&target, &bytes).map_err(|e| e.to_string())?;
                Ok(Some((img.url, img.id)))
            }));
        }

        let mut newly_downloaded = 0usize;
        let mut last_err: Option<String> = None;
        let mut newly_seen = Vec::new();
        for h in handles {
            match h.await {
                Ok(Ok(Some((u, id)))) => {
                    newly_downloaded += 1;
                    newly_seen.push(u);
                    if !newly_seen.contains(&id) {
                        newly_seen.push(id);
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => last_err = Some(e),
                Err(e) => last_err = Some(e.to_string()),
            }
        }

        let stopped_early = stop.load(Ordering::Relaxed);
        let mut list = self.list_galleries();
        let rec = if let Some(g) = list.iter_mut().find(|g| g.id == record_id) {
            for key in newly_seen {
                if !g.seen_urls.contains(&key) {
                    g.seen_urls.push(key);
                }
            }
            g.downloaded_count += newly_downloaded;
            g.status = if stopped_early {
                GalleryStatus::Stopped
            } else if last_err.is_some() && newly_downloaded == 0 {
                GalleryStatus::Failed
            } else {
                GalleryStatus::Done
            };
            g.last_error = last_err;
            g.updated_at = now_unix();
            g.clone()
        } else {
            return Err(ManagerError::Refused("Galeri kaydı artık yok.".into()));
        };
        self.save_galleries(&list)?;

        Ok(GalleryRunOutcome {
            record: rec,
            newly_downloaded,
            skipped_existing,
            stopped_early,
        })
    }

    /// J01+J02 tam akışı: `gallery-dl` ile listeler ve Akış motoruyla 4'er 4'er indirir.
    pub async fn run_gallery(
        &self,
        req: GalleryStartRequest,
        stop: Arc<AtomicBool>,
    ) -> Result<GalleryRunOutcome, ManagerError> {
        let (probed_title, images) = self.probe_gallery(&req.url, req.max_files).await?;
        let mut merged = req;
        if merged.title.is_none() {
            merged.title = probed_title;
        }
        let rec = self.upsert_gallery_record(&merged)?;
        self.download_gallery_items(rec.id, images, stop).await
    }
}
