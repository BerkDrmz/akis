//! Başka indirme yöneticilerinden içe aktarma (§13 #30):
//! - aria2 girdi / oturum dosyaları (`URL` + girintili `dir=` / `out=` / `header=` / `referer=`)
//! - JDownloader `.crawljob` paket dosyaları (`text=`, `packageName=`, `downloadFolder=`, `extractPasswords=`)
//! - Motrix JSON dışa aktarımları
//! - Chrome / Firefox indirme geçmişi JSON / CSV dışa aktarımları

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_IMPORT_ENTRIES: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceKind {
    Aria2Session,
    JDownloaderCrawljob,
    MotrixJson,
    BrowserHistory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedTask {
    pub url: String,
    pub name: Option<String>,
    pub dir: Option<String>,
    pub package: Option<String>,
    pub headers: Vec<(String, String)>,
    pub archive_passwords: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagerImportBatch {
    pub source: ImportSourceKind,
    pub tasks: Vec<ImportedTask>,
    pub skipped: usize,
}

fn is_supported_url(raw: &str) -> bool {
    let l = raw.trim().to_ascii_lowercase();
    l.starts_with("http://")
        || l.starts_with("https://")
        || l.starts_with("ftp://")
        || l.starts_with("ftps://")
        || l.starts_with("ftpes://")
        || l.starts_with("magnet:?")
}

fn clean_filename(raw: &str) -> Option<String> {
    let base = Path::new(raw.trim()).file_name()?.to_str()?;
    let trimmed = base.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Dosya adı ve içeriğe bakarak kaynak yönetici biçimini otomatik tanır ve içe aktarır.
pub fn import_from_manager_text(filename: &str, raw: &str) -> Result<ManagerImportBatch, String> {
    let lower_name = filename.to_ascii_lowercase();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("İçe aktarılacak dosya boş.".into());
    }
    if lower_name.ends_with(".crawljob")
        || trimmed.contains("packageName=")
        || trimmed.contains("downloadFolder=")
    {
        return Ok(parse_jdownloader_crawljob(trimmed));
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        return parse_json_manager_export(trimmed);
    }
    if trimmed.lines().next().is_some_and(|l| {
        l.to_ascii_lowercase().contains("url,") || l.to_ascii_lowercase().contains("target_path")
    }) {
        return Ok(parse_browser_history_csv(trimmed));
    }
    Ok(parse_aria2_session(trimmed))
}

/// aria2 oturum / girdi dosyası ayrıştırıcısı.
pub fn parse_aria2_session(raw: &str) -> ManagerImportBatch {
    let mut tasks: Vec<ImportedTask> = Vec::new();
    let mut skipped = 0usize;
    let mut current: Option<ImportedTask> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(ref mut cur) = current
                && let Some((k, v)) = trimmed.split_once('=')
            {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "dir" if !val.is_empty() => cur.dir = Some(val.to_string()),
                    "out" => cur.name = clean_filename(val),
                    "referer" if !val.is_empty() => {
                        cur.headers.push(("Referer".into(), val.to_string()))
                    }
                    "user-agent" if !val.is_empty() => {
                        cur.headers.push(("User-Agent".into(), val.to_string()))
                    }
                    "header" => {
                        if let Some((hk, hv)) = val.split_once(':') {
                            cur.headers.push((hk.trim().into(), hv.trim().into()));
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }

        if let Some(prev) = current.take()
            && tasks.len() < MAX_IMPORT_ENTRIES
        {
            tasks.push(prev);
        }
        // aria2 aynı satırda tab ile ayrılmış aynaları destekler; ilk geçerli URL'yi al.
        let first_url = trimmed.split('\t').next().unwrap_or(trimmed).trim();
        if is_supported_url(first_url) {
            current = Some(ImportedTask {
                url: first_url.to_string(),
                name: None,
                dir: None,
                package: None,
                headers: Vec::new(),
                archive_passwords: Vec::new(),
            });
        } else {
            skipped += 1;
        }
    }
    if let Some(prev) = current.take()
        && tasks.len() < MAX_IMPORT_ENTRIES
    {
        tasks.push(prev);
    }

    ManagerImportBatch {
        source: ImportSourceKind::Aria2Session,
        tasks,
        skipped,
    }
}

/// JDownloader `.crawljob` ayrıştırıcısı (anahtar=değer blokları; boş satır yeni görev başlatır).
pub fn parse_jdownloader_crawljob(raw: &str) -> ManagerImportBatch {
    let mut tasks = Vec::new();
    let mut skipped = 0usize;

    let mut flush_block = |urls: &mut Vec<String>,
                           pkg: &mut Option<String>,
                           dir: &mut Option<String>,
                           fname: &mut Option<String>,
                           pws: &mut Vec<String>| {
        for u in urls.drain(..) {
            if is_supported_url(&u) && tasks.len() < MAX_IMPORT_ENTRIES {
                tasks.push(ImportedTask {
                    url: u,
                    name: fname.clone(),
                    dir: dir.clone(),
                    package: pkg.clone(),
                    headers: Vec::new(),
                    archive_passwords: pws.clone(),
                });
            } else {
                skipped += 1;
            }
        }
        *pkg = None;
        *dir = None;
        *fname = None;
        pws.clear();
    };

    let mut urls = Vec::new();
    let mut pkg = None;
    let mut dir = None;
    let mut fname = None;
    let mut pws = Vec::new();

    for line in raw.lines() {
        let s = line.trim();
        if s.is_empty() {
            if !urls.is_empty() {
                flush_block(&mut urls, &mut pkg, &mut dir, &mut fname, &mut pws);
            }
            continue;
        }
        if s.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = s.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            match key {
                "text" => {
                    for token in val.split_whitespace() {
                        urls.push(token.to_string());
                    }
                }
                "packageName" if !val.is_empty() => pkg = Some(val.to_string()),
                "downloadFolder" if !val.is_empty() => dir = Some(val.to_string()),
                "filename" => fname = clean_filename(val),
                "extractPasswords" => {
                    let clean = val.trim_matches(['[', ']']);
                    for part in clean.split(',') {
                        let p = part.trim().trim_matches('"').trim_matches('\'');
                        if !p.is_empty() {
                            pws.push(p.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if !urls.is_empty() {
        flush_block(&mut urls, &mut pkg, &mut dir, &mut fname, &mut pws);
    }

    ManagerImportBatch {
        source: ImportSourceKind::JDownloaderCrawljob,
        tasks,
        skipped,
    }
}

/// Motrix görev JSON'ı veya tarayıcı indirme geçmişi JSON'ını ayrıştırır.
fn parse_json_manager_export(raw: &str) -> Result<ManagerImportBatch, String> {
    let val: Value = serde_json::from_str(raw).map_err(|e| format!("Geçersiz JSON: {e}"))?;
    let items = val
        .as_array()
        .or_else(|| val.get("tasks").and_then(|v| v.as_array()))
        .or_else(|| val.get("downloads").and_then(|v| v.as_array()))
        .ok_or("JSON içinde görev dizisi bulunamadı.")?;

    let mut is_browser = false;
    let mut tasks = Vec::new();
    let mut skipped = 0usize;

    for it in items {
        if tasks.len() >= MAX_IMPORT_ENTRIES {
            break;
        }
        if it.get("target_path").is_some() || it.get("tab_url").is_some() {
            is_browser = true;
        }
        let url = it
            .get("url")
            .or_else(|| it.get("uri"))
            .or_else(|| it.get("finalUrl"))
            .and_then(|v| v.as_str())
            .or_else(|| {
                it.get("uris")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_str())
            });
        let Some(u) = url.filter(|u| is_supported_url(u)) else {
            skipped += 1;
            continue;
        };
        let name = it
            .get("out")
            .or_else(|| it.get("name"))
            .or_else(|| it.get("filename"))
            .or_else(|| it.get("target_path"))
            .and_then(|v| v.as_str())
            .and_then(clean_filename);
        let dir = it.get("dir").and_then(|v| v.as_str()).map(String::from);
        let mut headers = Vec::new();
        if let Some(ref_url) = it
            .get("referer")
            .or_else(|| it.get("tab_url"))
            .and_then(|v| v.as_str())
            && !ref_url.is_empty()
        {
            headers.push(("Referer".into(), ref_url.to_string()));
        }
        tasks.push(ImportedTask {
            url: u.to_string(),
            name,
            dir,
            package: None,
            headers,
            archive_passwords: Vec::new(),
        });
    }

    Ok(ManagerImportBatch {
        source: if is_browser {
            ImportSourceKind::BrowserHistory
        } else {
            ImportSourceKind::MotrixJson
        },
        tasks,
        skipped,
    })
}

fn parse_browser_history_csv(raw: &str) -> ManagerImportBatch {
    let mut tasks = Vec::new();
    let mut skipped = 0usize;
    let mut lines = raw.lines();
    let _header = lines.next();
    for line in lines {
        if tasks.len() >= MAX_IMPORT_ENTRIES {
            break;
        }
        let cols: Vec<&str> = line
            .split(',')
            .map(|s| s.trim().trim_matches('"'))
            .collect();
        let Some(url) = cols.iter().copied().find(|c| is_supported_url(c)) else {
            if !line.trim().is_empty() {
                skipped += 1;
            }
            continue;
        };
        let name = cols
            .iter()
            .copied()
            .find(|c| *c != url && !c.is_empty())
            .and_then(clean_filename);
        tasks.push(ImportedTask {
            url: url.to_string(),
            name,
            dir: None,
            package: None,
            headers: Vec::new(),
            archive_passwords: Vec::new(),
        });
    }
    ManagerImportBatch {
        source: ImportSourceKind::BrowserHistory,
        tasks,
        skipped,
    }
}
