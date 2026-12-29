//! Metalink 4 (RFC 5854), Metalink 3 ve RFC 6249 (`Link`/`Digest`/`Repr-Digest`)
//! ayna & özet keşfi ve parça başına bütünlük doğrulama (§13 #3).

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

use super::bencode::sha1_digest;
use super::remote::decode_base64;
use super::{AddRequest, DownloadSettings, Manager, ManagerError, Record};

const MAX_METALINK_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetalinkMirror {
    pub url: String,
    pub priority: u32,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetalinkPieces {
    pub algo: String,
    pub piece_length: u64,
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetalinkFile {
    pub name: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub sha1: Option<String>,
    pub md5: Option<String>,
    pub mirrors: Vec<MetalinkMirror>,
    pub pieces: Option<MetalinkPieces>,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rfc6249Discovery {
    pub mirrors: Vec<MetalinkMirror>,
    pub metalink_urls: Vec<String>,
    pub sha256: Option<String>,
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceVerificationReport {
    pub algo: String,
    pub piece_length: u64,
    pub total_pieces: usize,
    pub verified_pieces: usize,
    pub corrupted_indices: Vec<usize>,
    pub all_valid: bool,
}

fn validate_file_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\0')
        || name.split(['/', '\\']).any(|seg| seg == ".." || seg == ".")
    {
        return Err(format!("Güvensiz Metalink dosya adı reddedildi: {raw}"));
    }
    Ok(name.replace('\\', "/"))
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{}=", attr.to_ascii_lowercase());
    let mut off = 0usize;
    while let Some(pos) = lower[off..].find(&needle) {
        let abs = off + pos;
        if abs > 0 && !tag.as_bytes()[abs - 1].is_ascii_whitespace() {
            off = abs + needle.len();
            continue;
        }
        let rest = &tag[abs + needle.len()..];
        let mut chars = rest.chars();
        let quote = chars.next()?;
        if quote == '"' || quote == '\'' {
            let after = &rest[1..];
            let end = after.find(quote)?;
            return Some(unescape_xml(&after[..end]));
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        return Some(unescape_xml(&rest[..end]));
    }
    None
}

fn collect_blocks<'a>(xml: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let open = format!("<{}", tag.to_ascii_lowercase());
    let close = format!("</{}>", tag.to_ascii_lowercase());
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        let after_name = start + open.len();
        if let Some(&next_b) = xml.as_bytes().get(after_name)
            && !next_b.is_ascii_whitespace()
            && next_b != b'>'
            && next_b != b'/'
        {
            pos = after_name;
            continue;
        }
        let Some(gt_rel) = xml[start..].find('>') else {
            break;
        };
        let head = &xml[start..start + gt_rel + 1];
        if head.ends_with("/>") {
            pos = start + gt_rel + 1;
            continue;
        }
        let body_start = start + gt_rel + 1;
        let Some(end_rel) = lower[body_start..].find(&close) else {
            break;
        };
        let body = &xml[body_start..body_start + end_rel];
        out.push((head, body));
        pos = body_start + end_rel + close.len();
    }
    out
}

fn normalize_algo(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sha-256" | "sha256" => "sha-256".into(),
        "sha-1" | "sha1" | "sha" => "sha-1".into(),
        "md5" | "md-5" => "md5".into(),
        other => other.into(),
    }
}

/// RFC 5854 Metalink 4 (`.meta4`) ve Metalink 3 (`.metalink`) XML belgesini ayrıştırır.
pub fn parse_metalink4(xml: &str) -> Result<Vec<MetalinkFile>, String> {
    if xml.len() > MAX_METALINK_BYTES {
        return Err("Metalink dosyası 4 MiB sınırını aşıyor.".into());
    }
    let file_blocks = collect_blocks(xml, "file");
    if file_blocks.is_empty() {
        return Err("Metalink belgesinde <file> öğesi bulunamadı.".into());
    }

    let mut files = Vec::with_capacity(file_blocks.len());
    for (head, body) in file_blocks {
        let raw_name = extract_attr(head, "name")
            .ok_or_else(|| "Metalink <file> öğesinde `name` özniteliği eksik.".to_string())?;
        let name = validate_file_name(&raw_name)?;

        let size = collect_blocks(body, "size")
            .first()
            .and_then(|(_, b)| b.trim().parse::<u64>().ok());

        // Parça hash'lerini önce ayırıp dosya seviyesi <hash> etiketleriyle karıştırmayalım.
        let mut pieces = None;
        let mut body_without_pieces = body.to_string();
        if let Some((p_head, p_body)) = collect_blocks(body, "pieces").first() {
            let algo = extract_attr(p_head, "type")
                .map(|s| normalize_algo(&s))
                .unwrap_or_else(|| "sha-256".into());
            let piece_length = extract_attr(p_head, "length")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let hashes: Vec<String> = collect_blocks(p_body, "hash")
                .into_iter()
                .map(|(_, h)| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty())
                .collect();
            if piece_length > 0 && !hashes.is_empty() {
                pieces = Some(MetalinkPieces {
                    algo,
                    piece_length,
                    hashes,
                });
            }
            if let Some(s) = body_without_pieces.to_ascii_lowercase().find("<pieces")
                && let Some(e) = body_without_pieces[s..]
                    .to_ascii_lowercase()
                    .find("</pieces>")
            {
                body_without_pieces.replace_range(s..s + e + "</pieces>".len(), "");
            }
        }

        let mut sha256 = None;
        let mut sha1 = None;
        let mut md5 = None;
        for (h_head, h_body) in collect_blocks(&body_without_pieces, "hash") {
            let val = h_body.trim().to_ascii_lowercase();
            if val.is_empty() {
                continue;
            }
            match extract_attr(h_head, "type")
                .map(|s| normalize_algo(&s))
                .as_deref()
            {
                Some("sha-256") => sha256 = Some(val),
                Some("sha-1") => sha1 = Some(val),
                Some("md5") => md5 = Some(val),
                _ => {}
            }
        }

        let mut mirrors = Vec::new();
        for (u_head, u_body) in collect_blocks(body, "url") {
            let u = unescape_xml(u_body.trim());
            if !(u.starts_with("http://") || u.starts_with("https://") || u.starts_with("ftp://")) {
                continue;
            }
            let priority = extract_attr(u_head, "priority")
                .and_then(|s| s.parse::<u32>().ok())
                .or_else(|| {
                    extract_attr(u_head, "preference")
                        .and_then(|s| s.parse::<u32>().ok())
                        .map(|p| 101u32.saturating_sub(p.min(100)))
                })
                .unwrap_or(50);
            let location = extract_attr(u_head, "location").map(|s| s.to_ascii_lowercase());
            mirrors.push(MetalinkMirror {
                url: u,
                priority,
                location,
            });
        }
        mirrors.sort_by_key(|m| m.priority);

        let signature = collect_blocks(body, "signature")
            .first()
            .map(|(_, s)| unescape_xml(s.trim()))
            .filter(|s| !s.is_empty());

        files.push(MetalinkFile {
            name,
            size,
            sha256,
            sha1,
            md5,
            mirrors,
            pieces,
            signature,
        });
    }

    Ok(files)
}

/// Parça başına SHA-256 / SHA-1 doğrulaması yapar (RFC 5854 `<pieces>`).
pub fn verify_metalink_pieces(
    path: &Path,
    pieces: &MetalinkPieces,
) -> Result<PieceVerificationReport, String> {
    if pieces.piece_length == 0 {
        return Err("Parça uzunluğu 0 olamaz.".into());
    }
    let mut f = File::open(path).map_err(|e| format!("Dosya açılamadı: {e}"))?;
    let chunk_cap = pieces.piece_length.min(64 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; chunk_cap];
    let mut corrupted = Vec::new();
    let mut verified = 0usize;

    for (idx, expected) in pieces.hashes.iter().enumerate() {
        let mut read_total = 0usize;
        while read_total < chunk_cap {
            let n = f
                .read(&mut buf[read_total..chunk_cap])
                .map_err(|e| format!("Dosya okunamadı: {e}"))?;
            if n == 0 {
                break;
            }
            read_total += n;
        }
        if read_total == 0 {
            corrupted.push(idx);
            continue;
        }
        let slice = &buf[..read_total];
        let actual = match pieces.algo.as_str() {
            "sha-256" => hex::encode(Sha256::digest(slice)),
            "sha-1" => hex::encode(sha1_digest(slice)),
            other => return Err(format!("Desteklenmeyen parça özeti algoritması: {other}")),
        };
        if actual.eq_ignore_ascii_case(expected.trim()) {
            verified += 1;
        } else {
            corrupted.push(idx);
        }
    }

    Ok(PieceVerificationReport {
        algo: pieces.algo.clone(),
        piece_length: pieces.piece_length,
        total_pieces: pieces.hashes.len(),
        verified_pieces: verified,
        all_valid: corrupted.is_empty(),
        corrupted_indices: corrupted,
    })
}

fn split_top_level(input: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut in_angles = false;
    let mut start = 0usize;
    for (i, ch) in input.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '<' if !in_quotes => in_angles = true,
            '>' if !in_quotes => in_angles = false,
            c if c == sep && !in_quotes && !in_angles => {
                out.push(input[start..i].trim());
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

/// RFC 6249 HTTP `Link`, `Digest` (RFC 3230) ve `Repr-Digest` (RFC 9530) başlıklarını ayrıştırır.
pub fn parse_rfc6249_headers(headers: &[(String, String)], base_url: &str) -> Rfc6249Discovery {
    let base = Url::parse(base_url).ok();
    let mut out = Rfc6249Discovery::default();

    for (name, value) in headers {
        let lower = name.trim().to_ascii_lowercase();
        match lower.as_str() {
            "link" => {
                for entry in split_top_level(value, ',') {
                    let Some(lt) = entry.find('<') else { continue };
                    let Some(gt) = entry[lt + 1..].find('>') else {
                        continue;
                    };
                    let raw_target = entry[lt + 1..lt + 1 + gt].trim();
                    let resolved = match &base {
                        Some(b) => b
                            .join(raw_target)
                            .map(|u| u.to_string())
                            .unwrap_or_else(|_| raw_target.to_string()),
                        None => raw_target.to_string(),
                    };
                    if !(resolved.starts_with("http://") || resolved.starts_with("https://")) {
                        continue;
                    }
                    let rest = &entry[lt + 1 + gt + 1..];
                    let mut rel = String::new();
                    let mut pri: u32 = 50;
                    let mut geo: Option<String> = None;
                    let mut media_type = String::new();
                    for param in split_top_level(rest, ';') {
                        let Some((pk, pv)) = param.split_once('=') else {
                            continue;
                        };
                        let pkl = pk.trim().to_ascii_lowercase();
                        let pvv = pv.trim().trim_matches('"');
                        match pkl.as_str() {
                            "rel" => rel = pvv.to_ascii_lowercase(),
                            "pri" => {
                                if let Ok(n) = pvv.parse::<u32>() {
                                    pri = n;
                                }
                            }
                            "geo" => geo = Some(pvv.to_ascii_lowercase()),
                            "type" => media_type = pvv.to_ascii_lowercase(),
                            _ => {}
                        }
                    }
                    if rel.split_whitespace().any(|r| r == "duplicate") {
                        out.mirrors.push(MetalinkMirror {
                            url: resolved,
                            priority: pri,
                            location: geo,
                        });
                    } else if rel.split_whitespace().any(|r| r == "describedby")
                        && media_type.contains("metalink")
                    {
                        out.metalink_urls.push(resolved);
                    }
                }
            }
            "digest" => {
                for item in value.split(',') {
                    let Some((alg, b64)) = item.trim().split_once('=') else {
                        continue;
                    };
                    let Some(bytes) = decode_base64(b64.trim()) else {
                        continue;
                    };
                    match alg.trim().to_ascii_lowercase().as_str() {
                        "sha-256" | "sha256" if bytes.len() == 32 => {
                            out.sha256 = Some(hex::encode(bytes));
                        }
                        "sha" | "sha-1" | "sha1" if bytes.len() == 20 => {
                            out.sha1 = Some(hex::encode(bytes));
                        }
                        _ => {}
                    }
                }
            }
            "repr-digest" => {
                for item in value.split(',') {
                    let Some((alg, wrapped)) = item.trim().split_once('=') else {
                        continue;
                    };
                    let b64 = wrapped.trim().trim_matches(':');
                    let Some(bytes) = decode_base64(b64) else {
                        continue;
                    };
                    match alg.trim().to_ascii_lowercase().as_str() {
                        "sha-256" if bytes.len() == 32 => {
                            out.sha256 = Some(hex::encode(bytes));
                        }
                        "sha" | "sha-1" if bytes.len() == 20 => {
                            out.sha1 = Some(hex::encode(bytes));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    out.mirrors.sort_by_key(|m| m.priority);
    out
}

impl Manager {
    /// §13 #3: Sunucudan `HEAD` isteğiyle RFC 6249 `Link` aynalarını ve `Digest`/`Repr-Digest`
    /// özetlerini keşfeder.
    pub async fn discover_rfc6249(&self, url: &str) -> Result<Rfc6249Discovery, ManagerError> {
        let client = self
            .network()
            .client(url.starts_with("http://"))
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let resp =
            client.head(url).send().await.map_err(|e| {
                ManagerError::Refused(format!("RFC 6249 HEAD isteği başarısız: {e}"))
            })?;
        let mut hdrs = Vec::new();
        for (k, v) in resp.headers() {
            if let Ok(s) = v.to_str() {
                hdrs.push((k.as_str().to_string(), s.to_string()));
            }
        }
        Ok(parse_rfc6249_headers(&hdrs, url))
    }

    /// §13 #3: Metalink 4 (`.meta4`) belgesindeki tüm dosyaları aynaları ve SHA-256 özetiyle ekler.
    pub fn add_metalink4(
        self: &std::sync::Arc<Self>,
        xml: &str,
        dir: Option<PathBuf>,
        queue: bool,
    ) -> Result<Vec<Record>, ManagerError> {
        let files = parse_metalink4(xml).map_err(ManagerError::Refused)?;
        let mut added = Vec::new();
        for mf in files {
            let Some(primary) = mf.mirrors.first() else {
                continue;
            };
            let secondary: Vec<String> = mf.mirrors.iter().skip(1).map(|m| m.url.clone()).collect();
            let rec = self.add(AddRequest {
                hold: false,
                adopt: None,
                url: primary.url.clone(),
                dir: dir.clone(),
                name: Some(mf.name),
                connections: None,
                expected_sha256: mf.sha256,
                settings: DownloadSettings {
                    mirrors: secondary,
                    ..Default::default()
                },
                queue,
                queue_id: None,
                category: None,
                note: None,
                on_duplicate: None,
            })?;
            added.push(rec);
        }
        Ok(added)
    }
}
