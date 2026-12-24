//! Yerleşik HLS/DASH akış motoru, AES-128 çözme ve canlı yayın kaydı (I09, I10).
//!
//! - I09: HLS (M3U8) ve DASH (MPD) ayrıştırma, paralel parça indirme, RFC 8216 AES-128-CBC
//!   çözme (yerleşik FIPS-197 çözücümüzle), kapatıp açınca kaldığı parçadan devam (`.akis.stream.json`),
//!   YouTube için ≤ 10 MB aralık planlama (`MAX_YT_CHUNK_BYTES`).
//! - fMP4/CMAF: `#EXT-X-MAP` başlatma bölümü ve `#EXT-X-BYTERANGE` (HTTP Range) desteği.
//! - SAMPLE-AES / DRM'li ve canlı listeler sessizce bozuk dosya üretmek yerine açık hatayla reddedilir.
//! - Ana listede ayrı ses akışı (`#EXT-X-MEDIA:TYPE=AUDIO`) varsa ses de indirilir; FFmpeg
//!   bulunursa videoya eklenir, yoksa ayrı dosyada bırakılıp sonuç notuyla bildirilir.
//! - I10: Canlı yayın kaydı (`record_live_hls`), "Durdur ve kaydet" sinyaliyle durma, FFmpeg
//!   ile MP4'e dönüştürme + FFprobe süre denetimi (olmazsa `.ts` olarak koruma) ve çok parçalı
//!   kayıtları birleştirme.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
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
/// Canlı kayıtta liste üst üste bu kadar kez alınamazsa yayın bitmiş sayılır.
const LIVE_LIST_RETRIES: u32 = 4;
/// Yarıda susan parça bu kadar sonra bırakılıp yeniden istenir.
const SEG_IDLE: Duration = Duration::from_secs(10);
/// Geçici hatada parça başına deneme; aralarında bu süreler beklenir.
const SEG_RETRY: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(2)];

/// SAMPLE-AES / DRM'li akışlar için kullanıcıya gösterilen hata.
pub const HLS_DRM_MESSAGE: &str = "Bu akış SAMPLE-AES / DRM ile korunuyor; Akış bunu indiremez.";
/// Canlı listeyi dosya olarak indirme isteğine verilen hata.
pub const HLS_LIVE_MESSAGE: &str = "Bu bir canlı yayın (listede #EXT-X-ENDLIST yok); dosya olarak \
     indirilemez. \"Canlı kaydet\" ile kaydedin.";

/// Uzantısı akış türüne göre düzeltilebilecek çıkış uzantıları.
const MEDIA_EXTS: &[&str] = &[
    "ts", "mp4", "m4s", "m4v", "m4a", "aac", "mp3", "ac3", "ec3", "mts", "m2ts",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlsKey {
    pub method: String,
    pub uri: String,
    pub iv: Option<[u8; 16]>,
    /// `KEYFORMAT` (yoksa ya da `identity` ise düz AES-128 anahtarıdır; başkası DRM'dir).
    #[serde(default)]
    pub keyformat: Option<String>,
}

/// RFC 8216 §4.3.2.2: `n[@o]` bayt aralığı (uzunluk, başlangıç).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlsByteRange {
    pub length: u64,
    pub offset: u64,
}

/// RFC 8216 §4.3.2.5: `#EXT-X-MAP` başlatma bölümü (fMP4 `init.mp4`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlsMap {
    pub uri: String,
    pub byte_range: Option<HlsByteRange>,
    /// MAP'e uygulanan AES-128 anahtarı (varsa).
    pub key: Option<HlsKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsSegment {
    pub sequence: u64,
    pub url: String,
    pub duration: f64,
    pub key: Option<HlsKey>,
    #[serde(default)]
    pub byte_range: Option<HlsByteRange>,
    #[serde(default)]
    pub map: Option<HlsMap>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsVariant {
    pub url: String,
    pub bandwidth: Option<u64>,
    pub resolution: Option<String>,
    pub codecs: Option<String>,
    /// `AUDIO` grup kimliği (ayrı ses akışı için).
    #[serde(default)]
    pub audio: Option<String>,
}

/// Ana listedeki `#EXT-X-MEDIA` (ayrı ses / altyazı) tanımı.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsMedia {
    pub media_type: String,
    pub group_id: String,
    pub name: Option<String>,
    pub language: Option<String>,
    pub default: bool,
    pub autoselect: bool,
    /// Yoksa bu medya varyantın içindedir.
    pub uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlsPlaylist {
    pub is_master: bool,
    pub is_live: bool,
    pub target_duration: f64,
    pub media_sequence: u64,
    pub variants: Vec<HlsVariant>,
    pub segments: Vec<HlsSegment>,
    #[serde(default)]
    pub media: Vec<HlsMedia>,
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
    /// Ses ayrı dosyada kaldıysa (FFmpeg yok / birleştirme başarısız) onun yolu.
    #[serde(default)]
    pub audio_path: Option<PathBuf>,
    /// Kullanıcıya gösterilecek uyarılar.
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveRecordOutcome {
    pub path: PathBuf,
    pub kept_ts_fallback: bool,
    pub segments_recorded: usize,
    pub duration_secs: Option<f64>,
    /// Üst üste alınamadığı için atlanan parça sayısı.
    #[serde(default)]
    pub segments_skipped: usize,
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

/// RFC 8216 HLS (M3U8) ayrıştırıcısı (ana çalma listesi, medya parçaları, AES-128 anahtar ve IV,
/// `EXT-X-MAP`, `EXT-X-BYTERANGE`, ayrı ses akışları, canlı algılama).
pub fn parse_hls_playlist(base_url: &Url, text: &str) -> Result<HlsPlaylist, String> {
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err("Geçerli bir #EXTM3U HLS listesi değil.".into());
    }
    let resolve = |raw: &str| {
        base_url
            .join(raw)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| raw.to_string())
    };
    let mut is_master = false;
    let mut has_endlist = false;
    let mut is_vod = false;
    let mut target_duration = 6.0f64;
    let mut media_seq = 0u64;
    let mut seq = 0u64;
    let mut current_key: Option<HlsKey> = None;
    let mut current_map: Option<HlsMap> = None;
    let mut pending_dur = 0.0f64;
    let mut pending_range: Option<(u64, Option<u64>)> = None;
    // Önceki parçanın aralığı: (adres, bitiş) — başlangıçsız BYTERANGE buradan sürer.
    let mut last_range_end: Option<(String, u64)> = None;
    let mut pending_variant: Option<HlsVariant> = None;
    let mut variants = Vec::new();
    let mut segments = Vec::new();
    let mut media = Vec::new();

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
        } else if let Some(rest) = line.strip_prefix("#EXT-X-PLAYLIST-TYPE:") {
            is_vod = rest.trim().eq_ignore_ascii_case("VOD");
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_hls_attrs(rest);
            let method = attrs
                .get("METHOD")
                .cloned()
                .unwrap_or_else(|| "NONE".into());
            if method == "NONE" {
                current_key = None;
            } else {
                // URI'siz anahtar da tutulur: indirmeden önce açık hatayla reddedilir.
                let uri = attrs.get("URI").map(|u| resolve(u)).unwrap_or_default();
                let iv = attrs.get("IV").and_then(|s| parse_hls_iv(s));
                let keyformat = attrs.get("KEYFORMAT").cloned();
                current_key = Some(HlsKey {
                    method,
                    uri,
                    iv,
                    keyformat,
                });
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_hls_attrs(rest);
            let uri = attrs.get("URI").ok_or("#EXT-X-MAP etiketinde URI yok.")?;
            let byte_range = match attrs.get("BYTERANGE") {
                Some(r) => {
                    let (length, offset) = parse_byte_range(r)
                        .ok_or_else(|| format!("Geçersiz EXT-X-MAP BYTERANGE: {r}"))?;
                    Some(HlsByteRange {
                        length,
                        offset: offset.unwrap_or(0),
                    })
                }
                None => None,
            };
            current_map = Some(HlsMap {
                uri: resolve(uri),
                byte_range,
                key: current_key.clone(),
            });
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            pending_range = Some(
                parse_byte_range(rest)
                    .ok_or_else(|| format!("Geçersiz #EXT-X-BYTERANGE: {rest}"))?,
            );
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_hls_attrs(rest);
            let yes = |k: &str| attrs.get(k).is_some_and(|v| v.eq_ignore_ascii_case("YES"));
            media.push(HlsMedia {
                media_type: attrs.get("TYPE").cloned().unwrap_or_default(),
                group_id: attrs.get("GROUP-ID").cloned().unwrap_or_default(),
                name: attrs.get("NAME").cloned(),
                language: attrs.get("LANGUAGE").cloned(),
                default: yes("DEFAULT"),
                autoselect: yes("AUTOSELECT"),
                uri: attrs.get("URI").map(|u| resolve(u)),
            });
        } else if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            is_master = true;
            let attrs = parse_hls_attrs(rest);
            pending_variant = Some(HlsVariant {
                url: String::new(),
                bandwidth: attrs.get("BANDWIDTH").and_then(|s| s.parse().ok()),
                resolution: attrs.get("RESOLUTION").cloned(),
                codecs: attrs.get("CODECS").cloned(),
                audio: attrs.get("AUDIO").cloned(),
            });
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending_dur = rest
                .split(',')
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0.0);
        } else if !line.starts_with('#') {
            let resolved = resolve(line);
            if let Some(mut v) = pending_variant.take() {
                v.url = resolved;
                variants.push(v);
            } else {
                let byte_range = match pending_range.take() {
                    Some((length, Some(offset))) => Some(HlsByteRange { length, offset }),
                    Some((length, None)) => match &last_range_end {
                        Some((u, end)) if *u == resolved => Some(HlsByteRange {
                            length,
                            offset: *end,
                        }),
                        _ => {
                            return Err("#EXT-X-BYTERANGE başlangıcı (@o) yok ve önceki parça \
                                        aynı dosyanın bir aralığı değil."
                                .into());
                        }
                    },
                    None => None,
                };
                last_range_end = byte_range.map(|r| (resolved.clone(), r.offset + r.length));
                segments.push(HlsSegment {
                    sequence: seq,
                    url: resolved,
                    duration: pending_dur,
                    key: current_key.clone(),
                    byte_range,
                    map: current_map.clone(),
                });
                seq += 1;
                pending_dur = 0.0;
            }
        }
    }

    Ok(HlsPlaylist {
        is_master,
        is_live: !is_master && !has_endlist && !is_vod,
        target_duration,
        media_sequence: media_seq,
        variants,
        segments,
        media,
    })
}

fn parse_hls_attrs(s: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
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

/// `n[@o]` → (uzunluk, başlangıç).
fn parse_byte_range(raw: &str) -> Option<(u64, Option<u64>)> {
    let raw = raw.trim();
    let (n, o) = match raw.split_once('@') {
        Some((n, o)) => (n, Some(o)),
        None => (raw, None),
    };
    let n = n.trim().parse().ok()?;
    let o = match o {
        Some(o) => Some(o.trim().parse().ok()?),
        None => None,
    };
    Some((n, o))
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

/// Bir parçaya (ve onun MAP'ine) uygulanan anahtarlar.
fn segment_keys(seg: &HlsSegment) -> impl Iterator<Item = &HlsKey> {
    seg.key
        .iter()
        .chain(seg.map.as_ref().and_then(|m| m.key.as_ref()))
}

/// Akış'ın çözemeyeceği şifrelemeyi (SAMPLE-AES, DRM KEYFORMAT, bilinmeyen yöntem) reddeder.
fn check_hls_keys(pl: &HlsPlaylist) -> Result<(), String> {
    for k in pl.segments.iter().flat_map(segment_keys) {
        let drm_format = k
            .keyformat
            .as_deref()
            .is_some_and(|f| !f.eq_ignore_ascii_case("identity"));
        if k.method.starts_with("SAMPLE-AES") || drm_format {
            return Err(HLS_DRM_MESSAGE.into());
        }
        if k.method != "AES-128" {
            return Err(format!(
                "Desteklenmeyen HLS şifreleme yöntemi: {}. Akış bunu indiremez.",
                k.method
            ));
        }
        if k.uri.is_empty() {
            return Err("HLS AES-128 anahtar adresi (URI) eksik.".into());
        }
    }
    Ok(())
}

/// Dosya olarak indirilecek liste için: şifreleme, canlı yayın ve boş liste denetimi.
fn check_hls_vod(pl: &HlsPlaylist) -> Result<(), String> {
    check_hls_keys(pl)?;
    if pl.is_live {
        return Err(HLS_LIVE_MESSAGE.into());
    }
    if pl.segments.is_empty() {
        return Err("HLS listesinde indirilecek parça yok.".into());
    }
    Ok(())
}

/// Varyantın `AUDIO` grubundan indirilecek ayrı ses akışı. Varsayılan sesin URI'si yoksa
/// ses zaten videonun içindedir (RFC 8216 §4.3.4.1).
fn pick_audio_rendition(media: &[HlsMedia], group: &str) -> Option<String> {
    let group: Vec<&HlsMedia> = media
        .iter()
        .filter(|m| m.media_type.eq_ignore_ascii_case("AUDIO") && m.group_id == group)
        .collect();
    if let Some(d) = group.iter().find(|m| m.default) {
        return d.uri.clone();
    }
    if group.iter().any(|m| m.uri.is_none()) {
        return None;
    }
    group
        .iter()
        .find(|m| m.autoselect)
        .or(group.first())
        .and_then(|m| m.uri.clone())
}

/// Ana listeden en yüksek bit hızlı varyantı ve (varsa) ayrı ses akışını seçer.
fn pick_variant(pl: &HlsPlaylist) -> Option<(&HlsVariant, Option<String>)> {
    let best = pl
        .variants
        .iter()
        .max_by_key(|v| v.bandwidth.unwrap_or(0))?;
    let audio = best
        .audio
        .as_deref()
        .and_then(|g| pick_audio_rendition(&pl.media, g));
    Some((best, audio))
}

/// İlk baytlara bakarak çıkış uzantısını seçer (fMP4 → mp4, MPEG-TS → ts, paketli ses → aac…).
fn sniff_media_ext(head: &[u8], url_hint: &str) -> &'static str {
    if head.len() >= 8
        && matches!(
            &head[4..8],
            b"ftyp" | b"styp" | b"moof" | b"moov" | b"sidx" | b"emsg" | b"prft" | b"free"
        )
    {
        return "mp4";
    }
    if head.first() == Some(&0x47) {
        return "ts";
    }
    let adts = head.len() >= 2 && head[0] == 0xFF && head[1] & 0xF6 == 0xF0;
    if head.starts_with(b"ID3") || adts {
        // RFC 8216 §3.4 paketli ses; türü adres uzantısından anlaşılır.
        let ext = Url::parse(url_hint)
            .ok()
            .and_then(|u| {
                Path::new(u.path())
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
            })
            .unwrap_or_default();
        return match ext.as_str() {
            "mp3" => "mp3",
            "ac3" => "ac3",
            "ec3" | "eac3" => "ec3",
            _ => "aac",
        };
    }
    "ts"
}

/// Bilinen medya uzantısını (ya da uzantısızlığı) akış türüne göre düzeltir.
fn with_media_ext(path: &Path, ext: &str) -> PathBuf {
    let cur = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match cur {
        None => path.with_extension(ext),
        Some(c) if MEDIA_EXTS.contains(&c.as_str()) => path.with_extension(ext),
        Some(_) => path.to_path_buf(),
    }
}

/// Ayrı ses dosyasının taban yolu: `video.ts` → `video-ses.ts` (uzantı sonra düzeltilir).
fn audio_sidecar_base(out: &Path) -> PathBuf {
    let stem = out
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "akis-stream".into());
    out.with_file_name(format!("{stem}-ses.ts"))
}

fn map_file_name(idx: usize) -> String {
    format!("init-{idx:03}.init")
}

/// Listede geçen başlatma bölümleri (ilk görülme sırasıyla, tekrarsız).
fn unique_maps(pl: &HlsPlaylist) -> Vec<HlsMap> {
    let mut out: Vec<HlsMap> = Vec::new();
    for m in pl.segments.iter().filter_map(|s| s.map.as_ref()) {
        if !out.contains(m) {
            out.push(m.clone());
        }
    }
    out
}

fn read_head(path: &Path) -> Vec<u8> {
    let mut buf = [0u8; 16];
    let n = File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    buf[..n].to_vec()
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

fn refused(msg: impl Into<String>) -> ManagerError {
    ManagerError::Refused(msg.into())
}

async fn fetch_playlist_text(
    client: &reqwest::Client,
    url: &Url,
    headers: &[(String, String)],
) -> Result<String, ManagerError> {
    let resp = tokio::time::timeout(
        SEG_TIMEOUT,
        apply_headers(client.get(url.clone()), headers).send(),
    )
    .await
    .map_err(|_| refused("HLS listesi zaman aşımına uğradı."))?
    .map_err(|e| refused(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(refused(format!(
            "HLS listesi alınamadı: HTTP {} ({url}).",
            resp.status().as_u16()
        )));
    }
    let body = read_body(resp)
        .await
        .map_err(|e| refused(format!("HLS listesi alınamadı: {e}")))?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Gövdeyi okur; `SEG_IDLE` boyunca hiç veri gelmezse bırakır.
async fn read_body(mut resp: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(c) = tokio::time::timeout(SEG_IDLE, resp.chunk())
        .await
        .map_err(|_| "sunucu veri göndermeyi bıraktı".to_string())?
        .map_err(|e| e.to_string())?
    {
        out.extend_from_slice(&c);
    }
    Ok(out)
}

/// Parça alınamadı: `Retry` geçicidir, yeniden istenir.
enum SegErr {
    Retry(String),
    Fatal(String),
}

impl SegErr {
    fn text(self) -> String {
        match self {
            Self::Retry(e) | Self::Fatal(e) => e,
        }
    }
}

/// Bir HLS kaynağını (parça, MAP, anahtar) indirir; susan ya da kopan sunucudan yeniden ister.
/// Eskiden tek kötü parça bütün videoyu düşürüyor, susan parça sonsuza dek bekletiyordu.
async fn fetch_hls_resource(
    client: &reqwest::Client,
    url: &str,
    range: Option<HlsByteRange>,
    headers: &[(String, String)],
) -> Result<Vec<u8>, String> {
    let mut waits = SEG_RETRY.iter();
    loop {
        match fetch_hls_once(client, url, range, headers).await {
            Ok(b) => return Ok(b),
            Err(SegErr::Fatal(e)) => return Err(e),
            Err(SegErr::Retry(e)) => match waits.next() {
                Some(w) => tokio::time::sleep(*w).await,
                None => return Err(e),
            },
        }
    }
}

/// Tek istek; bayt aralığı varsa HTTP Range ile ister. Sunucu Range'i yok sayıp tüm dosyayı
/// gönderirse istenen aralık kesilir.
async fn fetch_hls_once(
    client: &reqwest::Client,
    url: &str,
    range: Option<HlsByteRange>,
    headers: &[(String, String)],
) -> Result<Vec<u8>, SegErr> {
    let mut req = apply_headers(client.get(url), headers);
    if let Some(r) = range {
        if r.length == 0 {
            return Ok(Vec::new());
        }
        req = req.header(
            reqwest::header::RANGE,
            format!("bytes={}-{}", r.offset, r.offset + r.length - 1),
        );
    }
    let resp = tokio::time::timeout(SEG_TIMEOUT, req.send())
        .await
        .map_err(|_| SegErr::Retry(format!("parça zaman aşımı ({url})")))?
        .map_err(|e| SegErr::Retry(e.to_string()))?;
    let status = resp.status();
    if !status.is_success() {
        let e = format!("HTTP {} ({url})", status.as_u16());
        return Err(
            if status.is_server_error() || matches!(status.as_u16(), 408 | 425 | 429) {
                SegErr::Retry(e)
            } else {
                SegErr::Fatal(e)
            },
        );
    }
    let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let range_start = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes "))
        .and_then(|v| v.split('-').next())
        .and_then(|v| v.trim().parse::<u64>().ok());
    let body = read_body(resp)
        .await
        .map_err(|e| SegErr::Retry(format!("{e} ({url})")))?;
    let Some(r) = range else {
        return Ok(body);
    };
    if partial {
        if range_start.is_some_and(|s| s != r.offset) || body.len() as u64 != r.length {
            return Err(SegErr::Fatal(format!(
                "Sunucu istenen bayt aralığını ({}@{}) göndermedi ({url}).",
                r.length, r.offset
            )));
        }
        return Ok(body);
    }
    let end = r.offset + r.length;
    if (body.len() as u64) < end {
        return Err(SegErr::Fatal(format!(
            "Dosya istenen bayt aralığından ({}@{}) kısa ({url}).",
            r.length, r.offset
        )));
    }
    Ok(body[r.offset as usize..end as usize].to_vec())
}

/// Listedeki AES-128 anahtarlarını (parça ve MAP) önbelleğe alır.
async fn load_hls_keys(
    client: &reqwest::Client,
    pl: &HlsPlaylist,
    headers: &[(String, String)],
    cache: &mut HashMap<String, [u8; 16]>,
) -> Result<(), String> {
    for k in pl.segments.iter().flat_map(segment_keys) {
        if k.method != "AES-128" || cache.contains_key(&k.uri) {
            continue;
        }
        let kb = fetch_hls_resource(client, &k.uri, None, headers)
            .await
            .map_err(|e| format!("HLS anahtarı alınamadı: {e}"))?;
        let arr: [u8; 16] = kb
            .as_slice()
            .try_into()
            .map_err(|_| "HLS AES-128 anahtarı 16 bayt değil.".to_string())?;
        cache.insert(k.uri.clone(), arr);
    }
    Ok(())
}

/// Anahtar varsa AES-128 çözer; çözülemeyecek bir yöntemde bayt döndürmez.
fn decode_hls_bytes(
    key: Option<&HlsKey>,
    keys: &HashMap<String, [u8; 16]>,
    sequence: u64,
    raw: Vec<u8>,
) -> Result<Vec<u8>, String> {
    match key {
        None => Ok(raw),
        Some(k) if k.method == "AES-128" => {
            let key_arr = keys.get(&k.uri).ok_or("HLS anahtarı eksik.")?;
            decrypt_hls_segment(key_arr, k.iv, sequence, &raw)
        }
        Some(_) => Err(HLS_DRM_MESSAGE.into()),
    }
}

/// MAP başlatma bölümünü indirir (şifreliyse RFC 8216 gereği IV zorunludur).
async fn fetch_hls_map(
    client: &reqwest::Client,
    map: &HlsMap,
    keys: &HashMap<String, [u8; 16]>,
    headers: &[(String, String)],
) -> Result<Vec<u8>, String> {
    if map.key.as_ref().is_some_and(|k| k.iv.is_none()) {
        return Err("Şifreli #EXT-X-MAP için IV belirtilmemiş.".into());
    }
    let raw = fetch_hls_resource(client, &map.uri, map.byte_range, headers)
        .await
        .map_err(|e| format!("HLS başlatma bölümü (EXT-X-MAP) alınamadı: {e}"))?;
    decode_hls_bytes(map.key.as_ref(), keys, 0, raw)
}

/// Bir medya listesinin MAP ve parçalarını `part_dir` içine indirir (kaldığı yerden sürer).
/// Dönüş: bu çalıştırmada inen parça sayısı.
async fn fetch_hls_parts(
    client: &reqwest::Client,
    pl: &HlsPlaylist,
    part_dir: &Path,
    concurrency: usize,
    headers: &[(String, String)],
) -> Result<usize, ManagerError> {
    fs::create_dir_all(part_dir).map_err(|e| refused(e.to_string()))?;
    let state_file = part_dir.join("state.json");
    let mut resume: StreamResumeState = fs::read(&state_file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let done_set: HashSet<u64> = resume.completed.iter().copied().collect();

    let mut keys = HashMap::new();
    load_hls_keys(client, pl, headers, &mut keys)
        .await
        .map_err(refused)?;

    // Başlatma bölümleri küçüktür; her seferinde yeniden alınır.
    for (i, m) in unique_maps(pl).iter().enumerate() {
        let data = fetch_hls_map(client, m, &keys, headers)
            .await
            .map_err(refused)?;
        fs::write(part_dir.join(map_file_name(i)), &data).map_err(|e| refused(e.to_string()))?;
    }

    let sem = Arc::new(tokio::sync::Semaphore::new(concurrency.clamp(1, 16)));
    let keys = Arc::new(keys);
    let shared_headers = Arc::new(headers.to_vec());
    let mut handles = Vec::new();
    for seg in pl.segments.clone() {
        let seg_file = part_dir.join(format!("{:08}.seg", seg.sequence));
        if done_set.contains(&seg.sequence) && seg_file.is_file() {
            continue;
        }
        let c = client.clone();
        let s = sem.clone();
        let kc = keys.clone();
        let hdrs = shared_headers.clone();
        handles.push(tokio::spawn(async move {
            let _permit = s.acquire().await.map_err(|_| "iptal".to_string())?;
            let raw = fetch_hls_resource(&c, &seg.url, seg.byte_range, &hdrs)
                .await
                .map_err(|e| format!("{e} (parça {})", seg.sequence))?;
            let final_bytes = decode_hls_bytes(seg.key.as_ref(), &kc, seg.sequence, raw)?;
            fs::write(&seg_file, &final_bytes).map_err(|e| e.to_string())?;
            Ok::<u64, String>(seg.sequence)
        }));
    }

    let mut downloaded_now = 0usize;
    for h in handles {
        let seq = h
            .await
            .map_err(|e| refused(e.to_string()))?
            .map_err(ManagerError::Refused)?;
        resume.completed.push(seq);
        downloaded_now += 1;
        let _ = fs::write(&state_file, serde_json::to_vec(&resume).unwrap_or_default());
    }
    Ok(downloaded_now)
}

/// İnen parçaları sırayla tek dosyada birleştirir; MAP değiştikçe yeni başlatma bölümünü
/// ilgili parçadan önce yazar. Önce geçici dosyaya yazar, bitince yerine taşır; klasörü siler.
fn merge_hls_parts(
    pl: &HlsPlaylist,
    part_dir: &Path,
    out_base: &Path,
) -> Result<(PathBuf, u64), String> {
    let maps = unique_maps(pl);
    let map_path = |m: &HlsMap| {
        let idx = maps.iter().position(|x| x == m).unwrap_or(0);
        part_dir.join(map_file_name(idx))
    };
    let seg_path = |seq: u64| part_dir.join(format!("{seq:08}.seg"));
    let first = pl.segments.first().ok_or("HLS listesinde parça yok.")?;
    let head = match &first.map {
        Some(m) => read_head(&map_path(m)),
        None => read_head(&seg_path(first.sequence)),
    };
    let out = with_media_ext(out_base, sniff_media_ext(&head, &first.url));
    if let Some(p) = out.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }

    let tmp = part_dir.join("birlesik.part");
    let write_all = || -> Result<u64, String> {
        let mut out_file = File::create(&tmp).map_err(|e| e.to_string())?;
        let mut total = 0u64;
        let mut last_map: Option<&HlsMap> = None;
        for seg in &pl.segments {
            if seg.map.as_ref() != last_map {
                if let Some(m) = &seg.map {
                    let mut f = File::open(map_path(m)).map_err(|e| e.to_string())?;
                    total += std::io::copy(&mut f, &mut out_file).map_err(|e| e.to_string())?;
                }
                last_map = seg.map.as_ref();
            }
            let mut f = File::open(seg_path(seg.sequence)).map_err(|e| e.to_string())?;
            total += std::io::copy(&mut f, &mut out_file).map_err(|e| e.to_string())?;
        }
        out_file.flush().map_err(|e| e.to_string())?;
        Ok(total)
    };
    let total = match write_all() {
        Ok(t) => t,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };
    fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(part_dir);
    Ok((out, total))
}

/// FFmpeg ile ayrı video ve sesi kopyalayarak (yeniden kodlamadan) MP4'te birleştirir.
async fn mux_audio_video(
    ffmpeg: PathBuf,
    video: &Path,
    audio: &Path,
    out: &Path,
) -> Result<(), String> {
    let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let (video, audio, out) = (abs(video), abs(audio), abs(out));
    tokio::task::spawn_blocking(move || {
        let _g = ToolUseGuard::acquire(ToolKind::Ffmpeg);
        let res = safe_tool_command(&ffmpeg, out.parent().unwrap_or(Path::new(".")))
            .args(["-y", "-v", "error", "-i"])
            .arg(&video)
            .arg("-i")
            .arg(&audio)
            .args([
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-c",
                "copy",
                "-f",
                "mp4",
                "-movflags",
                "+faststart",
            ])
            .arg(&out)
            .output()
            .map_err(|e| e.to_string())?;
        if res.status.success() && out.is_file() {
            return Ok(());
        }
        let _ = fs::remove_file(&out);
        let err = String::from_utf8_lossy(&res.stderr);
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        Err(if last.is_empty() {
            format!("çıkış kodu {:?}", res.status.code())
        } else {
            last.trim().chars().take(200).collect()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

impl Manager {
    /// I09: HLS (M3U8) akışını Akış'ın kendi HTTP motoruyla paralel indirir, AES-128 çözer ve
    /// kapatıp açınca kaldığı parçadan sürdürür. fMP4 (`EXT-X-MAP`) ve `EXT-X-BYTERANGE`
    /// desteklenir; çıkış uzantısı içeriğe göre `.mp4` / `.ts` olur (dönen `path` gerçek yoldur).
    /// DRM'li ve canlı listeler, hiçbir bayt yazılmadan açık hatayla reddedilir.
    pub async fn download_hls_stream(
        &self,
        playlist_url: &str,
        out_path: &Path,
        concurrency: usize,
        headers: &[(String, String)],
    ) -> Result<StreamDownloadOutcome, ManagerError> {
        let allow_http = self.allow_insecure_http.load(Ordering::Relaxed);
        let client = self.network().client_with(allow_http, &[], None)?;
        let base = Url::parse(playlist_url).map_err(|_| refused("Geçersiz HLS adresi."))?;
        let text = fetch_playlist_text(&client, &base, headers).await?;
        let mut pl = parse_hls_playlist(&base, &text).map_err(refused)?;
        let mut audio_pl: Option<HlsPlaylist> = None;
        // Master listeyse en yüksek bit hızlı varyantı (ve ayrı sesini) seç.
        if pl.is_master {
            let (best, audio_uri) =
                pick_variant(&pl).ok_or_else(|| refused("HLS varyantı bulunamadı."))?;
            let v_url = Url::parse(&best.url).map_err(|_| refused("Geçersiz varyant adresi."))?;
            let v_text = fetch_playlist_text(&client, &v_url, headers).await?;
            let v_pl = parse_hls_playlist(&v_url, &v_text).map_err(refused)?;
            if let Some(a) = audio_uri {
                let a_url = Url::parse(&a).map_err(|_| refused("Geçersiz ses akışı adresi."))?;
                let a_text = fetch_playlist_text(&client, &a_url, headers).await?;
                audio_pl = Some(parse_hls_playlist(&a_url, &a_text).map_err(refused)?);
            }
            pl = v_pl;
        }
        // Hiçbir bayt yazmadan önce: DRM / canlı / boş liste denetimi.
        check_hls_vod(&pl).map_err(refused)?;
        if let Some(a) = &audio_pl {
            check_hls_vod(a).map_err(|e| refused(format!("Ses akışı: {e}")))?;
        }

        let part_dir = out_path.with_extension("akis.segs");
        let audio_base = audio_sidecar_base(out_path);
        let audio_dir = audio_base.with_extension("akis.segs");
        let mut downloaded = fetch_hls_parts(&client, &pl, &part_dir, concurrency, headers).await?;
        if let Some(a) = &audio_pl {
            downloaded += fetch_hls_parts(&client, a, &audio_dir, concurrency, headers).await?;
        }
        let segments_total = pl.segments.len() + audio_pl.as_ref().map_or(0, |a| a.segments.len());

        let (video_path, video_bytes) =
            merge_hls_parts(&pl, &part_dir, out_path).map_err(refused)?;
        let Some(a) = &audio_pl else {
            return Ok(StreamDownloadOutcome {
                path: video_path,
                segments_total,
                segments_downloaded: downloaded,
                bytes_written: video_bytes,
                audio_path: None,
                notes: Vec::new(),
            });
        };
        let (audio_path, audio_bytes) =
            merge_hls_parts(a, &audio_dir, &audio_base).map_err(refused)?;

        // Ayrı sesi FFmpeg (yerel araç) varsa videoya ekle; yoksa ayrı dosyada bırak ve bildir.
        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let ffmpeg = find_tool(ToolKind::Ffmpeg, &tools_cfg, Some(&mdir)).map(|(p, _)| p);
        let audio_name = audio_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let note = match ffmpeg {
            Some(ff) => {
                let target = with_media_ext(out_path, "mp4");
                let tmp = target.with_extension("akis-mux.mp4");
                match mux_audio_video(ff, &video_path, &audio_path, &tmp).await {
                    Ok(()) => {
                        let _ = fs::remove_file(&video_path);
                        let _ = fs::remove_file(&audio_path);
                        fs::rename(&tmp, &target).map_err(|e| refused(e.to_string()))?;
                        let bytes = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                        return Ok(StreamDownloadOutcome {
                            path: target,
                            segments_total,
                            segments_downloaded: downloaded,
                            bytes_written: bytes,
                            audio_path: None,
                            notes: vec!["Ayrı ses akışı FFmpeg ile videoya eklendi.".into()],
                        });
                    }
                    Err(e) => format!(
                        "Bu akışta ses ayrı geliyor; FFmpeg ile videoya eklenemedi ({e}). \
                         Ses ayrı dosyada: {audio_name}"
                    ),
                }
            }
            None => format!(
                "Bu akışta ses ayrı geliyor ve FFmpeg bulunamadı; ses ayrı dosyaya kaydedildi: \
                 {audio_name}. Birleştirmek için FFmpeg kurun."
            ),
        };
        Ok(StreamDownloadOutcome {
            path: video_path,
            segments_total,
            segments_downloaded: downloaded,
            bytes_written: video_bytes + audio_bytes,
            audio_path: Some(audio_path),
            notes: vec![note],
        })
    }

    /// I10: Canlı HLS yayınını `.ts` olarak kaydeder; `stop` sinyali gelince MP4'e dönüştürüp
    /// FFprobe ile süre denetler, başarısız olursa `.ts` dosyasını güvenle korur. Liste hedef
    /// süre aralıklarıyla yeniden çekilir, yeni parçalar sıra numarasına göre eklenir;
    /// `#EXT-X-ENDLIST` gelince ya da durdurulunca biter.
    pub async fn record_live_hls(
        &self,
        playlist_url: &str,
        out_base: &Path,
        stop: Arc<AtomicBool>,
    ) -> Result<LiveRecordOutcome, ManagerError> {
        let allow_http = self.allow_insecure_http.load(Ordering::Relaxed);
        let client = self.network().client_with(allow_http, &[], None)?;
        let mut media_url =
            Url::parse(playlist_url).map_err(|_| refused("Geçersiz canlı yayın adresi."))?;
        let ts_path = out_base.with_extension("ts");
        let mut ts_file: Option<File> = None;
        let mut keys: HashMap<String, [u8; 16]> = HashMap::new();
        let mut last_seq: Option<u64> = None;
        let mut last_map: Option<HlsMap> = None;
        let mut fail: Option<(u64, u32)> = None;
        let mut resolved_master = false;
        let mut count = 0usize;
        let mut skipped = 0usize;
        let mut list_fails = 0u32;
        let mut last_error: Option<String> = None;

        'poll: while !stop.load(Ordering::Relaxed) {
            let fetched = match fetch_playlist_text(&client, &media_url, &[]).await {
                Ok(t) => parse_hls_playlist(&media_url, &t).map_err(refused),
                Err(e) => Err(e),
            };
            let pl = match fetched {
                Ok(pl) => pl,
                Err(e) if count == 0 => return Err(e),
                Err(e) => {
                    last_error = Some(e.to_string());
                    // Listenin bir kez alınamaması yayının bittiği anlamına gelmez.
                    list_fails += 1;
                    if list_fails > LIVE_LIST_RETRIES {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            list_fails = 0;
            if pl.is_master {
                if resolved_master {
                    return Err(refused(
                        "Canlı yayın varyant listesi yine ana liste döndürdü.",
                    ));
                }
                // Canlı kayıtta ayrı ses birleştirilemez: sesi içinde olan en iyi varyant.
                let best = pl
                    .variants
                    .iter()
                    .filter(|v| {
                        v.audio
                            .as_deref()
                            .and_then(|g| pick_audio_rendition(&pl.media, g))
                            .is_none()
                    })
                    .max_by_key(|v| v.bandwidth.unwrap_or(0));
                let Some(best) = best else {
                    return Err(refused(if pl.variants.is_empty() {
                        "HLS varyantı bulunamadı."
                    } else {
                        "Bu canlı yayında ses ayrı akışta geliyor; Akış canlı kayıtta ayrı sesi \
                         birleştiremez."
                    }));
                };
                media_url =
                    Url::parse(&best.url).map_err(|_| refused("Geçersiz varyant adresi."))?;
                resolved_master = true;
                continue;
            }
            let ready = match check_hls_keys(&pl) {
                Ok(()) => load_hls_keys(&client, &pl, &[], &mut keys).await,
                Err(e) => Err(e),
            };
            if let Err(e) = ready {
                if count == 0 {
                    return Err(refused(e));
                }
                last_error = Some(e);
                break;
            }
            for seg in &pl.segments {
                if stop.load(Ordering::Relaxed) {
                    break 'poll;
                }
                if last_seq.is_some_and(|l| seg.sequence <= l) {
                    continue;
                }
                let init = if seg.map != last_map {
                    match &seg.map {
                        Some(m) => Some(fetch_hls_map(&client, m, &keys, &[]).await),
                        None => None,
                    }
                } else {
                    None
                };
                let got = match init.transpose() {
                    // Yeniden denemeyi bu döngü yapar (aşağıda); "Durdur" uzun beklemesin.
                    Ok(init) => fetch_hls_once(&client, &seg.url, seg.byte_range, &[])
                        .await
                        .map_err(SegErr::text)
                        .and_then(|raw| {
                            decode_hls_bytes(seg.key.as_ref(), &keys, seg.sequence, raw)
                        })
                        .map(|data| (init, data)),
                    Err(e) => Err(e),
                };
                match got {
                    Ok((init, data)) => {
                        if ts_file.is_none() {
                            if let Some(p) = ts_path.parent() {
                                fs::create_dir_all(p).map_err(|e| refused(e.to_string()))?;
                            }
                            ts_file =
                                Some(File::create(&ts_path).map_err(|e| refused(e.to_string()))?);
                        }
                        let f = ts_file.as_mut().expect("dosya açıldı");
                        if let Some(init) = init {
                            f.write_all(&init).map_err(|e| refused(e.to_string()))?;
                        }
                        f.write_all(&data).map_err(|e| refused(e.to_string()))?;
                        last_map = seg.map.clone();
                        last_seq = Some(seg.sequence);
                        fail = None;
                        count += 1;
                    }
                    Err(e) => {
                        // Sırayı korumak için bu turu bırak; aynı parça 3 kez alınamazsa atla.
                        let tries = match fail {
                            Some((s, n)) if s == seg.sequence => n + 1,
                            _ => 1,
                        };
                        if tries >= 3 {
                            last_seq = Some(seg.sequence);
                            skipped += 1;
                            fail = None;
                        } else {
                            fail = Some((seg.sequence, tries));
                        }
                        last_error = Some(e);
                        break;
                    }
                }
            }
            if !pl.is_live {
                break;
            }
            let wait_ms = ((pl.target_duration * 500.0) as u64).clamp(500, 4000);
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        }
        let Some(mut ts_file) = ts_file else {
            return Err(refused(match last_error {
                Some(e) => format!("Canlı yayından hiç parça kaydedilemedi: {e}"),
                None => "Canlı yayından hiç parça kaydedilemedi.".into(),
            }));
        };
        ts_file.flush().map_err(|e| refused(e.to_string()))?;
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
                        segments_skipped: skipped,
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
            segments_skipped: skipped,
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
/// fMP4 akışlarda ilk başlatma bölümü (`init-000.init`) başa eklenir.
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
    let init = part_dir.join(map_file_name(0));
    if init.is_file() {
        contiguous.push(init);
    }
    let start_seq = segs[0].0;
    for (expected, (seq, p)) in (start_seq..).zip(segs) {
        if seq != expected {
            break;
        }
        contiguous.push(p);
    }
    merge_live_parts(&contiguous, preview_path)
}
