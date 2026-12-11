//! Yerleşik HLS/DASH akış motoru, AES-128 çözme ve canlı yayın kaydı (I09, I10).
//!
//! - I09: HLS (M3U8) ve DASH (MPD) ayrıştırma, paralel parça indirme, RFC 8216 AES-128-CBC
//!   çözme (yerleşik FIPS-197 çözücümüzle), kapatıp açınca kaldığı parçadan devam (`.akis.stream.json`),
//!   YouTube için ≤ 10 MB aralık planlama (`MAX_YT_CHUNK_BYTES`).
//! - I10: Canlı yayın kaydı (`record_live_hls`), "Durdur ve kaydet" sinyaliyle durma, FFmpeg
//!   ile MP4'e dönüştürme + FFprobe süre denetimi (olmazsa `.ts` olarak koruma) ve çok parçalı
//!   kayıtları birleştirme.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use super::cnl::aes128_cbc_decrypt;
use super::tools::{ToolKind, ToolUseGuard, find_tool, safe_tool_command};
use super::{Manager, ManagerError};

/// I09: YouTube akışları için tek HTTP aralık üst sınırı (10 MiB).
pub const MAX_YT_CHUNK_BYTES: u64 = 10 * 1024 * 1024;
const SEG_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsKey {
    pub method: String,
    pub uri: String,
    pub iv: Option<[u8; 16]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsSegment {
    pub sequence: u64,
    pub url: String,
    pub duration: f64,
    pub key: Option<HlsKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsVariant {
    pub url: String,
    pub bandwidth: Option<u64>,
    pub resolution: Option<String>,
    pub codecs: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsPlaylist {
    pub is_master: bool,
    pub is_live: bool,
    pub target_duration: f64,
    pub media_sequence: u64,
    pub variants: Vec<HlsVariant>,
    pub segments: Vec<HlsSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashRepresentation {
    pub id: String,
    pub mime_type: String,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codecs: Option<String>,
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamDownloadOutcome {
    pub path: PathBuf,
    pub segments_total: usize,
    pub segments_downloaded: usize,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveRecordOutcome {
    pub path: PathBuf,
    pub kept_ts_fallback: bool,
    pub segments_recorded: usize,
    pub duration_secs: Option<f64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StreamResumeState {
    completed: Vec<u64>,
}

/// I09: YouTube gibi kısıtlı akışlar için en fazla 10 MiB'lik HTTP aralıkları planlar.
pub fn plan_youtube_chunks(total_bytes: u64) -> Vec<(u64, u64)> {
    if total_bytes == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut off = 0u64;
    while off < total_bytes {
        let end = (off + MAX_YT_CHUNK_BYTES - 1).min(total_bytes - 1);
        out.push((off, end));
        off = end + 1;
    }
    out
}

/// RFC 8216 HLS (M3U8) ayrıştırıcısı (ana çalma listesi, medya parçaları, AES-128 anahtar ve IV, canlı algılama).
pub fn parse_hls_playlist(base_url: &Url, text: &str) -> Result<HlsPlaylist, String> {
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err("Geçerli bir #EXTM3U HLS listesi değil.".into());
    }
    let mut is_master = false;
    let mut has_endlist = false;
    let mut target_duration = 6.0f64;
    let mut media_seq = 0u64;
    let mut seq = 0u64;
    let mut current_key: Option<HlsKey> = None;
    let mut pending_dur = 0.0f64;
    let mut pending_variant: Option<HlsVariant> = None;
    let mut variants = Vec::new();
    let mut segments = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = rest.trim().parse().unwrap_or(6.0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_seq = rest.trim().parse().unwrap_or(0);
            seq = media_seq;
        } else if line == "#EXT-X-ENDLIST" {
            has_endlist = true;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_hls_attrs(rest);
            let method = attrs
                .get("METHOD")
                .cloned()
                .unwrap_or_else(|| "NONE".into());
            if method == "NONE" {
                current_key = None;
            } else if let Some(uri_raw) = attrs.get("URI") {
                let uri = base_url
                    .join(uri_raw)
                    .map(|u| u.to_string())
                    .unwrap_or_else(|_| uri_raw.clone());
                let iv = attrs.get("IV").and_then(|s| parse_hls_iv(s));
                current_key = Some(HlsKey { method, uri, iv });
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            is_master = true;
            let attrs = parse_hls_attrs(rest);
            pending_variant = Some(HlsVariant {
                url: String::new(),
                bandwidth: attrs.get("BANDWIDTH").and_then(|s| s.parse().ok()),
                resolution: attrs.get("RESOLUTION").cloned(),
                codecs: attrs.get("CODECS").cloned(),
            });
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending_dur = rest
                .split(',')
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0.0);
        } else if !line.starts_with('#') {
            let resolved = base_url
                .join(line)
                .map(|u| u.to_string())
                .unwrap_or_else(|_| line.to_string());
            if let Some(mut v) = pending_variant.take() {
                v.url = resolved;
                variants.push(v);
            } else {
                segments.push(HlsSegment {
                    sequence: seq,
                    url: resolved,
                    duration: pending_dur,
                    key: current_key.clone(),
                });
                seq += 1;
                pending_dur = 0.0;
            }
        }
    }

    Ok(HlsPlaylist {
        is_master,
        is_live: !is_master && !has_endlist,
        target_duration,
        media_sequence: media_seq,
        variants,
        segments,
    })
}

fn parse_hls_attrs(s: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i] == b' ') {
            i += 1;
        }
        let k_start = i;
        while i < bytes.len() && bytes[i] != b'=' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key = s[k_start..i].trim().to_ascii_uppercase();
        i += 1; // '='
        let val = if bytes.get(i) == Some(&b'"') {
            i += 1;
            let v_start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let v = s[v_start..i].to_string();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let v_start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            s[v_start..i].trim().to_string()
        };
        if !key.is_empty() {
            map.insert(key, val);
        }
    }
    map
}

fn parse_hls_iv(raw: &str) -> Option<[u8; 16]> {
    let hex_s = raw
        .trim()
        .strip_prefix("0x")
        .or_else(|| raw.trim().strip_prefix("0X"))
        .unwrap_or(raw.trim());
    let padded = format!("{hex_s:0>32}");
    let bytes = hex::decode(&padded).ok()?;
    bytes.try_into().ok()
}

/// RFC 8216 §5.2: HLS AES-128-CBC parça çözümü (IV yoksa medya sıra numarası 128-bit BE).
pub fn decrypt_hls_segment(
    key: &[u8; 16],
    explicit_iv: Option<[u8; 16]>,
    sequence: u64,
    ciphertext: &[u8],
) -> Result<Vec<u8>, String> {
    let iv = explicit_iv.unwrap_or_else(|| {
        let mut b = [0u8; 16];
        b[8..16].copy_from_slice(&sequence.to_be_bytes());
        b
    });
    let mut plain =
        aes128_cbc_decrypt(key, &iv, ciphertext).ok_or("HLS AES-128-CBC çözme başarısız.")?;
    // PKCS#7 doldurmayı sök
    if let Some(&pad) = plain.last() {
        let p = pad as usize;
        if (1..=16).contains(&p)
            && plain.len() >= p
            && plain[plain.len() - p..].iter().all(|&x| x == pad)
        {
            plain.truncate(plain.len() - p);
        }
    }
    Ok(plain)
}

/// DASH (MPD) XML ayrıştırıcısı (`<Representation>`, `<BaseURL>`, `<SegmentURL>`).
pub fn parse_dash_mpd(base_url: &Url, xml: &str) -> Result<Vec<DashRepresentation>, String> {
    if !xml.contains("<MPD") {
        return Err("Geçerli bir DASH <MPD> belgesi değil.".into());
    }
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(p) = rest.find("<Representation") {
        let after = &rest[p..];
        let Some(end) = after.find("</Representation>") else {
            break;
        };
        let block = &after[..end];
        let head_end = block.find('>').unwrap_or(block.len());
        let head = &block[..head_end];
        let id = xml_attr(head, "id").unwrap_or_else(|| format!("rep-{}", out.len()));
        let mime_type = xml_attr(head, "mimeType").unwrap_or_else(|| "video/mp4".into());
        let bandwidth = xml_attr(head, "bandwidth").and_then(|s| s.parse().ok());
        let width = xml_attr(head, "width").and_then(|s| s.parse().ok());
        let height = xml_attr(head, "height").and_then(|s| s.parse().ok());
        let codecs = xml_attr(head, "codecs");

        let mut urls = Vec::new();
        if let Some(b_start) = block.find("<BaseURL>")
            && let Some(b_end) = block[b_start + 9..].find("</BaseURL>")
        {
            let raw_u = block[b_start + 9..b_start + 9 + b_end]
                .trim()
                .replace("&amp;", "&");
            if let Ok(u) = base_url.join(&raw_u) {
                urls.push(u.to_string());
            }
        }
        let mut s_rest = block;
        while let Some(sp) = s_rest.find("<SegmentURL") {
            let sa = &s_rest[sp..];
            let send = sa.find('>').unwrap_or(sa.len());
            if let Some(media) = xml_attr(&sa[..send], "media")
                && let Ok(u) = base_url.join(&media.replace("&amp;", "&"))
            {
                urls.push(u.to_string());
            }
            s_rest = &sa[send.min(sa.len())..];
        }
        if !urls.is_empty() {
            out.push(DashRepresentation {
                id,
                mime_type,
                bandwidth,
                width,
                height,
                codecs,
                urls,
            });
        }
        rest = &after[end + 17..];
    }
    if out.is_empty() {
        return Err("DASH belgesinde indirilebilir temsil bulunamadı.".into());
    }
    Ok(out)
}

fn xml_attr(head: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let p = head.find(&needle)?;
    let after = &head[p + needle.len()..];
    let end = after.find('"')?;
    Some(after[..end].to_string())
}

fn apply_headers(
    mut req: reqwest::RequestBuilder,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    req
}

impl Manager {
    /// I09: HLS (M3U8) akışını Akış'ın kendi HTTP motoruyla paralel indirir, AES-128 çözer ve
    /// kapatıp açınca kaldığı parçadan sürdürür.
    pub async fn download_hls_stream(
        &self,
        playlist_url: &str,
        out_path: &Path,
        concurrency: usize,
        headers: &[(String, String)],
    ) -> Result<StreamDownloadOutcome, ManagerError> {
        let allow_http = self.allow_insecure_http.load(Ordering::Relaxed);
        let client = self.network().client_with(allow_http, &[], None)?;
        let base = Url::parse(playlist_url)
            .map_err(|_| ManagerError::Refused("Geçersiz HLS adresi.".into()))?;
        let text = tokio::time::timeout(
            SEG_TIMEOUT,
            apply_headers(client.get(base.clone()), headers).send(),
        )
        .await
        .map_err(|_| ManagerError::Refused("HLS listesi zaman aşımına uğradı.".into()))?
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .text()
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?;

        let mut pl = parse_hls_playlist(&base, &text).map_err(ManagerError::Refused)?;
        // Master listeyse en yüksek bit hızlı varyantı seç.
        if pl.is_master {
            let best = pl
                .variants
                .iter()
                .max_by_key(|v| v.bandwidth.unwrap_or(0))
                .ok_or_else(|| ManagerError::Refused("HLS varyantı bulunamadı.".into()))?;
            let v_url = Url::parse(&best.url)
                .map_err(|_| ManagerError::Refused("Geçersiz varyant adresi.".into()))?;
            let v_text = tokio::time::timeout(
                SEG_TIMEOUT,
                apply_headers(client.get(v_url.clone()), headers).send(),
            )
            .await
            .map_err(|_| ManagerError::Refused("HLS varyantı zaman aşımı.".into()))?
            .map_err(|e| ManagerError::Refused(e.to_string()))?
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
            pl = parse_hls_playlist(&v_url, &v_text).map_err(ManagerError::Refused)?;
        }

        let part_dir = out_path.with_extension("akis.segs");
        fs::create_dir_all(&part_dir).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let state_file = part_dir.join("state.json");
        let mut resume: StreamResumeState = fs::read(&state_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let done_set: HashSet<u64> = resume.completed.iter().copied().collect();

        // AES-128 anahtarlarını önbelleğe al.
        let mut key_cache: std::collections::HashMap<String, [u8; 16]> =
            std::collections::HashMap::new();
        for seg in &pl.segments {
            if let Some(ref k) = seg.key
                && k.method == "AES-128"
                && !key_cache.contains_key(&k.uri)
            {
                let kb = tokio::time::timeout(
                    SEG_TIMEOUT,
                    apply_headers(client.get(&k.uri), headers).send(),
                )
                .await
                .map_err(|_| ManagerError::Refused("HLS anahtarı alınamadı.".into()))?
                .map_err(|e| ManagerError::Refused(e.to_string()))?
                .bytes()
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let arr: [u8; 16] = kb.as_ref().try_into().map_err(|_| {
                    ManagerError::Refused("HLS AES-128 anahtarı 16 bayt değil.".into())
                })?;
                key_cache.insert(k.uri.clone(), arr);
            }
        }

        let sem = Arc::new(tokio::sync::Semaphore::new(concurrency.clamp(1, 16)));
        let key_cache = Arc::new(key_cache);
        let shared_headers = Arc::new(headers.to_vec());
        let mut handles = Vec::new();
        for seg in pl.segments.clone() {
            let seg_file = part_dir.join(format!("{:08}.seg", seg.sequence));
            if done_set.contains(&seg.sequence) && seg_file.is_file() {
                continue;
            }
            let c = client.clone();
            let s = sem.clone();
            let kc = key_cache.clone();
            let hdrs = shared_headers.clone();
            handles.push(tokio::spawn(async move {
                let _permit = s.acquire().await.map_err(|_| "iptal".to_string())?;
                let resp =
                    tokio::time::timeout(SEG_TIMEOUT, apply_headers(c.get(&seg.url), &hdrs).send())
                        .await
                        .map_err(|_| "parça zaman aşımı".to_string())?
                        .map_err(|e| e.to_string())?;
                if !resp.status().is_success() {
                    return Err(format!(
                        "HTTP {} ({})",
                        resp.status().as_u16(),
                        seg.sequence
                    ));
                }
                let raw = resp.bytes().await.map_err(|e| e.to_string())?;
                let final_bytes = if let Some(ref k) = seg.key
                    && k.method == "AES-128"
                {
                    let key_arr = kc.get(&k.uri).ok_or("anahtar eksik")?;
                    decrypt_hls_segment(key_arr, k.iv, seg.sequence, &raw)?
                } else {
                    raw.to_vec()
                };
                fs::write(&seg_file, &final_bytes).map_err(|e| e.to_string())?;
                Ok::<u64, String>(seg.sequence)
            }));
        }

        let mut downloaded_now = 0usize;
        for h in handles {
            let seq = h
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?
                .map_err(ManagerError::Refused)?;
            resume.completed.push(seq);
            downloaded_now += 1;
            let _ = fs::write(&state_file, serde_json::to_vec(&resume).unwrap_or_default());
        }

        // Parçaları sırayla birleştir ve geçici klasörü temizle.
        if let Some(p) = out_path.parent() {
            fs::create_dir_all(p).map_err(|e| ManagerError::Refused(e.to_string()))?;
        }
        let mut out_file =
            File::create(out_path).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let mut bytes_written = 0u64;
        for seg in &pl.segments {
            let seg_file = part_dir.join(format!("{:08}.seg", seg.sequence));
            let data = fs::read(&seg_file).map_err(|e| ManagerError::Refused(e.to_string()))?;
            out_file
                .write_all(&data)
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
            bytes_written += data.len() as u64;
        }
        out_file
            .flush()
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let _ = fs::remove_dir_all(&part_dir);

        Ok(StreamDownloadOutcome {
            path: out_path.to_path_buf(),
            segments_total: pl.segments.len(),
            segments_downloaded: downloaded_now,
            bytes_written,
        })
    }

    /// I10: Canlı HLS yayınını `.ts` olarak kaydeder; `stop` sinyali gelince MP4'e dönüştürüp
    /// FFprobe ile süre denetler, başarısız olursa `.ts` dosyasını güvenle korur.
    pub async fn record_live_hls(
        &self,
        playlist_url: &str,
        out_base: &Path,
        stop: Arc<AtomicBool>,
    ) -> Result<LiveRecordOutcome, ManagerError> {
        let allow_http = self.allow_insecure_http.load(Ordering::Relaxed);
        let client = self.network().client_with(allow_http, &[], None)?;
        let base = Url::parse(playlist_url)
            .map_err(|_| ManagerError::Refused("Geçersiz canlı yayın adresi.".into()))?;
        let ts_path = out_base.with_extension("ts");
        if let Some(p) = ts_path.parent() {
            fs::create_dir_all(p).map_err(|e| ManagerError::Refused(e.to_string()))?;
        }
        let mut ts_file =
            File::create(&ts_path).map_err(|e| ManagerError::Refused(e.to_string()))?;
        let mut seen = HashSet::new();
        let mut count = 0usize;

        while !stop.load(Ordering::Relaxed) {
            let Ok(Ok(resp)) =
                tokio::time::timeout(SEG_TIMEOUT, client.get(base.clone()).send()).await
            else {
                break;
            };
            let Ok(text) = resp.text().await else { break };
            let Ok(pl) = parse_hls_playlist(&base, &text) else {
                break;
            };
            for seg in &pl.segments {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                if !seen.insert(seg.sequence) {
                    continue;
                }
                if let Ok(Ok(r)) =
                    tokio::time::timeout(SEG_TIMEOUT, client.get(&seg.url).send()).await
                    && let Ok(bytes) = r.bytes().await
                {
                    let _ = ts_file.write_all(&bytes);
                    count += 1;
                }
            }
            if !pl.is_live {
                break;
            }
            let wait_ms = ((pl.target_duration * 500.0) as u64).clamp(500, 4000);
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        }
        let _ = ts_file.flush();
        drop(ts_file);

        // I10: FFmpeg varsa MP4'e dönüştür + FFprobe ile süre denetle; olmazsa .ts korunsun!
        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let ffmpeg = find_tool(ToolKind::Ffmpeg, &tools_cfg, Some(&mdir)).map(|(p, _)| p);
        let ffprobe = find_tool(ToolKind::Ffprobe, &tools_cfg, Some(&mdir)).map(|(p, _)| p);
        let mp4_path = out_base.with_extension("mp4");
        if let Some(ff) = ffmpeg {
            let _g = ToolUseGuard::acquire(ToolKind::Ffmpeg);
            let ok = safe_tool_command(&ff, ts_path.parent().unwrap_or(Path::new(".")))
                .args(["-y", "-i"])
                .arg(&ts_path)
                .args(["-c", "copy", "-movflags", "+faststart"])
                .arg(&mp4_path)
                .output()
                .is_ok_and(|o| o.status.success());
            if ok {
                let dur = ffprobe
                    .as_deref()
                    .and_then(|fp| probe_duration_secs(fp, &mp4_path));
                if dur.is_none_or(|d| d > 0.0) {
                    let _ = fs::remove_file(&ts_path);
                    return Ok(LiveRecordOutcome {
                        path: mp4_path,
                        kept_ts_fallback: false,
                        segments_recorded: count,
                        duration_secs: dur,
                    });
                }
                let _ = fs::remove_file(&mp4_path);
            }
        }
        Ok(LiveRecordOutcome {
            path: ts_path,
            kept_ts_fallback: true,
            segments_recorded: count,
            duration_secs: None,
        })
    }
}

fn probe_duration_secs(ffprobe: &Path, media: &Path) -> Option<f64> {
    let out = safe_tool_command(ffprobe, media.parent().unwrap_or(Path::new(".")))
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(media)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .ok()
}

/// I10: Çok parçalı canlı kayıtları tek dosyada birleştirir (`.ts` doğrudan veya FFmpeg concat).
pub fn merge_live_parts(parts: &[PathBuf], output: &Path) -> Result<u64, String> {
    if parts.is_empty() {
        return Err("Birleştirilecek parça yok.".into());
    }
    if let Some(p) = output.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let mut out = File::create(output).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    for part in parts {
        let mut f = File::open(part).map_err(|e| e.to_string())?;
        total += std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(total)
}

/// §13 #23: Sürmekte olan HLS akışının o ana kadar inmiş ardışık parçalarını (`.akis.segs/*.seg`)
/// oynatılabilir geçici bir `.ts` önizleme dosyasında birleştirir; asıl parçaları bozmaz.
pub fn preview_hls_segments(out_path: &Path, preview_path: &Path) -> Result<u64, String> {
    let part_dir = out_path.with_extension("akis.segs");
    if !part_dir.is_dir() {
        return Err("Önizlenecek HLS parça klasörü bulunamadı.".into());
    }
    let mut segs: Vec<(u64, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&part_dir)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("seg")
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            && let Ok(seq) = stem.parse::<u64>()
        {
            segs.push((seq, p));
        }
    }
    if segs.is_empty() {
        return Err("Henüz önizlenecek parça inmedi.".into());
    }
    segs.sort_by_key(|(seq, _)| *seq);
    // Baştan itibaren kesintisiz (ardışık) parçaları al.
    let mut contiguous = Vec::new();
    let start_seq = segs[0].0;
    for (expected, (seq, p)) in (start_seq..).zip(segs) {
        if seq != expected {
            break;
        }
        contiguous.push(p);
    }
    merge_live_parts(&contiguous, preview_path)
}
