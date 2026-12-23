//! Video, ses, altyazı, bölüm, kesim ve oynatma listesi çekirdeği (I01–I08, I12–I14).
//!
//! - I01: yt-dlp ile 1000+ site; video sayfası algılama (`looks_like_video_url`).
//! - I02: Kalite listesi (çözünürlük, kap, kodek, fps, HDR, tam/tahmini boyut), "En uyumlu
//!   (H.264 + AAC)", yalnızca ses (özgün, MP3 VBR/320/256/192/128, Opus kopya, FLAC).
//! - I03: Ses dili seçimi, varsayılan dil tercihi, tek ses izi.
//! - I04–I07: FFmpeg kapak gömme, altyazı (otomatik/yükleyici/hepsi, VTT→SRT dönüştürücü,
//!   gömme, >20 uyarısı), bölümler (gömme & kayıpsız anahtar kareden bölme), kısmi indirme
//!   (hızlı/tam kesim, tahmini boyut, adta zaman aralığı).
//! - I08: 50'şerli oynatma listesi/kanal listeleme.
//! - I12: Çerez devri + tarayıcı/profil seçimi + 403'te çerezsiz yeniden deneme (sıfır günlük).
//! - I13: Site reddinde güncel tarayıcı UA yedek listesi + site başına hatırlama (yalnız UA metni).
//! - I14: Yol sınırına göre başlık kısaltma + DRM "Korumalı" işareti (indirme denemez).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::tools::{ToolKind, ToolUseGuard};
use super::{Manager, ManagerError, video_run};
use crate::download::DownloadError;
use crate::explain::Code;

pub const VIDEO_PREFS_KEY: &str = "video_prefs";
pub const SITE_UA_MEMORY_KEY: &str = "video_site_ua";
pub const SUBTITLE_WARN_THRESHOLD: usize = 20;
pub const PLAYLIST_PAGE_SIZE: usize = 50;
/// Çözümleme en çok bu kadar sürer; sonra durdurulup nedeni söylenir.
const PROBE_LIMIT: Duration = Duration::from_secs(75);

/// I13: Güncel tarayıcı UA listesi (yalnızca UA metni; TLS parmak izi taklidi yok §4.3).
pub const ROTATING_USER_AGENTS: &[&str] = &[
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:138.0) Gecko/20100101 Firefox/138.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.4 Safari/605.1.15",
];

/// I12: Çerez okunabilecek tarayıcılar.
pub const COOKIE_BROWSERS: &[&str] = &[
    "firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium", "whale", "safari",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoPreferences {
    pub default_audio_lang: Option<String>,
    /// Dili kullanıcı seçti. Eski sürüm "tr"yi kendisi yazıyordu ve videoların yapay dublajını
    /// seçtiriyordu; seçilmemişse özgün ses iner.
    pub audio_lang_chosen: bool,
    pub prefer_compatible_h264: bool,
    pub cookie_browser: Option<String>,
    pub cookie_profile: Option<String>,
    /// Son seçilen kalite (`best`, `1080`, `audio`); pencere onunla açılır.
    pub quality: Option<String>,
    /// I13: UA listesinin son günlük doğrulama zamanı (unix sn).
    pub ua_verified_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioOutputFormat {
    Original,
    Mp3Vbr,
    Mp3_320,
    Mp3_256,
    Mp3_192,
    Mp3_128,
    OpusCopy,
    Flac,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipMode {
    FastKeyframe,
    ExactReencode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoFormat {
    pub format_id: String,
    pub ext: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub hdr: bool,
    pub filesize: Option<u64>,
    pub filesize_estimated: bool,
    pub language: Option<String>,
    pub tbr_kbps: Option<f64>,
    pub audio_channels: Option<u32>,
    pub protocol: String,
    pub direct_url: Option<String>,
    pub compatible_h264_aac: bool,
    pub audio_only: bool,
    pub video_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub lang: String,
    pub name: Option<String>,
    pub automatic: bool,
    pub url: Option<String>,
    pub ext: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoChapter {
    pub index: usize,
    pub title: String,
    pub start_secs: f64,
    pub end_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub id: String,
    pub url: String,
    pub title: String,
    pub safe_title: String,
    pub uploader: Option<String>,
    pub duration_secs: Option<f64>,
    pub thumbnail: Option<String>,
    pub is_live: bool,
    /// I14: DRM'li içerik "Korumalı" olarak işaretlenir ve indirme denenmez.
    pub drm_protected: bool,
    pub formats: Vec<VideoFormat>,
    pub audio_languages: Vec<String>,
    pub subtitles: Vec<SubtitleTrack>,
    pub subtitle_count_warning: bool,
    pub chapters: Vec<VideoChapter>,
    pub used_ua: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub index: usize,
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration_secs: Option<f64>,
    pub uploader: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistPage {
    pub title: String,
    pub start_index: usize,
    pub total_count: Option<usize>,
    pub has_more: bool,
    pub entries: Vec<PlaylistEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VideoDownloadRequest {
    pub url: String,
    pub dir: Option<PathBuf>,
    /// En çok bu yükseklik (1080 gibi); `format_id` verilmişse o geçerlidir.
    pub max_height: Option<u32>,
    /// "En uyumlu": H.264 + AAC varsa yalnızca o.
    pub compatible: bool,
    pub format_id: Option<String>,
    pub audio_only: Option<AudioOutputFormat>,
    pub audio_lang: Option<String>,
    pub embed_thumbnail: bool,
    pub subtitle_langs: Vec<String>,
    pub embed_subtitles: bool,
    pub embed_chapters: bool,
    pub split_chapters: bool,
    pub clip_start_secs: Option<f64>,
    pub clip_end_secs: Option<f64>,
    pub clip_mode: Option<ClipMode>,
    pub cookies_header: Option<String>,
    pub cookie_browser: Option<String>,
    pub cookie_profile: Option<String>,
    /// Videonun gömülü olduğu sayfa; bazı siteler akışı yalnızca oradan verir.
    #[serde(default)]
    pub referrer: Option<String>,
}

/// I01: Verilen URL'nin bir video/medya sayfası gibi görünüp görünmediğini hızla sınar.
pub fn looks_like_video_url(raw: &str) -> bool {
    let Ok(u) = Url::parse(raw.trim()) else {
        return false;
    };
    let Some(host) = u.host_str().map(|h| h.to_ascii_lowercase()) else {
        return false;
    };
    let video_hosts = [
        "youtube.com",
        "youtu.be",
        "music.youtube.com",
        "vimeo.com",
        "twitch.tv",
        "dailymotion.com",
        "tiktok.com",
        "bilibili.com",
        "soundcloud.com",
        "bandcamp.com",
        "rumble.com",
        "odysee.com",
        "kick.com",
        "x.com",
        "twitter.com",
        "instagram.com",
        "facebook.com",
        "fb.watch",
        "reddit.com",
        "ted.com",
        "loom.com",
        "streamable.com",
        "vk.com",
        "ok.ru",
        "bsky.app",
        "threads.net",
        "threads.com",
        "9gag.com",
        "coub.com",
        "vidyard.com",
        "wistia.com",
        "puhutv.com",
        "trtizle.com",
        "ntv.com.tr",
        "izlesene.com",
    ];
    if is_stream_manifest(&u) {
        return true;
    }
    video_hosts
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

/// HLS/DASH akış listesi: dosya olarak indirilirse elde yalnızca küçük bir metin kalır.
pub fn is_stream_manifest(u: &Url) -> bool {
    let p = u.path().to_ascii_lowercase();
    matches!(u.scheme(), "http" | "https") && (p.ends_with(".m3u8") || p.ends_with(".mpd"))
}

/// I14: Uzun video başlığını işletim sistemi yol sınırına (en fazla `max_bytes` UTF-8 bayt)
/// göre karakter sınırını bozmadan kısaltır ve dosya adı için temizler.
pub fn shorten_title_for_path(title: &str, dir: &Path, ext: &str) -> String {
    let clean = crate::name::sanitize(title).unwrap_or_else(|| "video".into());
    // Windows MAX_PATH=260, POSIX tek segment=255 bayt; pay bırakarak 160 bayt segment tavanı.
    let dir_len = dir.to_string_lossy().len();
    let ext_len = if ext.is_empty() { 0 } else { ext.len() + 1 };
    let path_budget = 240usize.saturating_sub(dir_len + ext_len + 16);
    let max_bytes = path_budget.clamp(24, 160);
    if clean.len() <= max_bytes {
        return clean;
    }
    let mut end = 0usize;
    for (idx, ch) in clean.char_indices() {
        if idx + ch.len_utf8() > max_bytes {
            break;
        }
        end = idx + ch.len_utf8();
    }
    clean[..end]
        .trim_end_matches([' ', '.', '-', '_'])
        .to_string()
}

/// I07: Kesilen video aralığı için tahmini bayt boyutu (`total_bytes` veya `tbr_kbps` üzerinden).
pub fn estimate_clip_size(
    total_size: Option<u64>,
    duration_secs: Option<f64>,
    tbr_kbps: Option<f64>,
    start_secs: f64,
    end_secs: f64,
) -> Option<u64> {
    let span = (end_secs - start_secs).max(0.0);
    if span <= 0.0 {
        return None;
    }
    if let (Some(sz), Some(dur)) = (total_size, duration_secs)
        && dur > 0.0
    {
        return Some(((sz as f64) * (span / dur).min(1.0)) as u64);
    }
    tbr_kbps.map(|k| ((k * 1000.0 / 8.0) * span) as u64)
}

/// I07: Kesim aralığını dosya adına güvenli biçimde ekler (`başlık [01-15..03-40]`).
pub fn clip_filename_suffix(start_secs: f64, end_secs: f64) -> String {
    let fmt = |s: f64| -> String {
        let sec = s.max(0.0).round() as u64;
        let h = sec / 3600;
        let m = (sec % 3600) / 60;
        let r = sec % 60;
        if h > 0 {
            format!("{h:02}-{m:02}-{r:02}")
        } else {
            format!("{m:02}-{r:02}")
        }
    };
    format!(" [{}..{}]", fmt(start_secs), fmt(end_secs))
}

/// I05: WebVTT altyazısını standart SRT biçimine dönüştürür (yerleşik, dış araç gerekmez).
pub fn vtt_to_srt(vtt: &str) -> String {
    let mut out = String::new();
    let mut cue_idx = 1usize;
    let lines: Vec<&str> = vtt.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.contains("-->") {
            let times = line
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
                .replace('.', ",");
            // `mm:ss,mmm` ise başına `00:` ekle
            let fixed = normalize_srt_timing_line(&times);
            i += 1;
            let mut body = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() {
                body.push(lines[i].trim());
                i += 1;
            }
            if !body.is_empty() {
                out.push_str(&format!("{cue_idx}\n{fixed}\n{}\n\n", body.join("\n")));
                cue_idx += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn normalize_srt_timing_line(line: &str) -> String {
    let Some((a, b)) = line.split_once("-->") else {
        return line.to_string();
    };
    let pad = |ts: &str| -> String {
        let t = ts.trim();
        if t.matches(':').count() == 1 {
            format!("00:{t}")
        } else {
            t.to_string()
        }
    };
    format!("{} --> {}", pad(a), pad(b))
}

/// Kodeği bildirilmeyen ama yalnızca ses olan biçim (`resolution: "audio only"`).
fn known_audio(f: &Value) -> bool {
    f.get("vcodec").and_then(Value::as_str) == Some("none")
        && f.get("resolution").and_then(Value::as_str) == Some("audio only")
}

/// Birden çok videolu gönderi (ör. X, Instagram) liste olarak gelir: ilk videosu alınır.
/// İkinci değer yanıtın kendisinin tek video olduğudur.
fn first_video(val: Value) -> (Value, bool) {
    if val.get("_type").and_then(Value::as_str) != Some("playlist") {
        return (val, true);
    }
    match val
        .get("entries")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|e| e.is_object()))
    {
        Some(e) => (e.clone(), false),
        None => (val, true),
    }
}

/// `yt-dlp --dump-single-json` çıktısını `VideoInfo` modeline çözümler (I02, I03, I05, I06, I14).
pub fn parse_ytdlp_json(
    val: &Value,
    default_dir: &Path,
    used_ua: Option<String>,
) -> Result<VideoInfo, String> {
    let id = val
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("video")
        .to_string();
    let url = val
        .get("webpage_url")
        .or_else(|| val.get("original_url"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Video")
        .to_string();
    let safe_title = shorten_title_for_path(&title, default_dir, "mp4");
    let uploader = val
        .get("uploader")
        .or_else(|| val.get("channel"))
        .and_then(|v| v.as_str())
        .map(String::from);
    let duration_secs = val.get("duration").and_then(|v| v.as_f64());
    let thumbnail = val
        .get("thumbnail")
        .and_then(|v| v.as_str())
        .map(String::from);
    let is_live = val
        .get("is_live")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // I14: DRM denetimi
    let mut drm_protected = val
        .get("_has_drm")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || val
            .get("has_drm")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

    let mut formats = Vec::new();
    let mut audio_languages = Vec::new();
    let mut drm_formats = 0usize;
    if let Some(arr) = val.get("formats").and_then(|v| v.as_array()) {
        for f in arr {
            if f.get("has_drm").and_then(|v| v.as_bool()) == Some(true) {
                drm_formats += 1;
                continue;
            }
            let Some(fid) = f.get("format_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let ext = f
                .get("ext")
                .and_then(|v| v.as_str())
                .unwrap_or("mp4")
                .to_string();
            let vcodec = f
                .get("vcodec")
                .and_then(|v| v.as_str())
                .filter(|&s| s != "none" && !s.is_empty())
                .map(String::from);
            let acodec = f
                .get("acodec")
                .and_then(|v| v.as_str())
                .filter(|&s| s != "none" && !s.is_empty())
                .map(String::from);
            // YouTube'un önizleme kareleri (storyboard, `mhtml`) indirilebilir video değildir;
            // listede kalırlarsa ilk sırada olduklarından yanlışlıkla seçiliyorlardı.
            let none = |k: &str| f.get(k).and_then(Value::as_str) == Some("none");
            if ext == "mhtml" || (none("vcodec") && none("acodec")) {
                continue;
            }
            let audio_only = vcodec.is_none() && (acodec.is_some() || known_audio(f));
            let video_only = vcodec.is_some() && acodec.is_none();
            let dyn_range = f
                .get("dynamic_range")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let hdr = dyn_range.to_ascii_uppercase().contains("HDR")
                || dyn_range.to_ascii_uppercase().contains("HLG")
                || dyn_range.to_ascii_uppercase().contains("DV");
            let exact = f.get("filesize").and_then(|v| v.as_u64());
            let approx = f.get("filesize_approx").and_then(|v| v.as_u64());
            let tbr = f.get("tbr").and_then(|v| v.as_f64());
            let (filesize, filesize_estimated) = match (exact, approx) {
                (Some(s), _) => (Some(s), false),
                (None, Some(a)) => (Some(a), true),
                (None, None) => match (tbr, duration_secs) {
                    (Some(k), Some(d)) if k > 0.0 && d > 0.0 => {
                        (Some(((k * 1000.0 / 8.0) * d) as u64), true)
                    }
                    _ => (None, false),
                },
            };
            let lang = f
                .get("language")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(String::from);
            if let Some(ref l) = lang
                && acodec.is_some()
                && !audio_languages.contains(l)
            {
                audio_languages.push(l.clone());
            }
            let is_h264 = vcodec
                .as_deref()
                .is_some_and(|v| v.starts_with("avc1") || v.contains("h264"));
            let is_aac = acodec
                .as_deref()
                .is_some_and(|a| a.starts_with("mp4a") || a.contains("aac"));
            let compatible_h264_aac =
                (is_h264 && is_aac) || (is_h264 && video_only && ext == "mp4");

            formats.push(VideoFormat {
                format_id: fid.to_string(),
                ext,
                width: f.get("width").and_then(|v| v.as_u64()).map(|n| n as u32),
                height: f.get("height").and_then(|v| v.as_u64()).map(|n| n as u32),
                fps: f.get("fps").and_then(|v| v.as_f64()),
                vcodec,
                acodec,
                hdr,
                filesize,
                filesize_estimated,
                language: lang,
                tbr_kbps: tbr,
                audio_channels: f
                    .get("audio_channels")
                    .and_then(|v| v.as_u64())
                    .map(|n| n as u32),
                protocol: f
                    .get("protocol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("https")
                    .to_string(),
                direct_url: f.get("url").and_then(|v| v.as_str()).map(String::from),
                compatible_h264_aac,
                audio_only,
                video_only,
            });
        }
    }

    // Bazı siteler korumalı biçimlerin yanında açık olanları da verir.
    if formats.is_empty() && drm_formats > 0 {
        drm_protected = true;
    }

    // I05: Altyazılar (yükleyici + otomatik)
    let mut subtitles = Vec::new();
    for (field, automatic) in [("subtitles", false), ("automatic_captions", true)] {
        if let Some(map) = val.get(field).and_then(|v| v.as_object()) {
            for (lang, tracks) in map {
                let first = tracks.as_array().and_then(|a| {
                    a.iter()
                        .find(|t| t.get("ext").and_then(|e| e.as_str()) == Some("vtt"))
                        .or_else(|| a.first())
                });
                subtitles.push(SubtitleTrack {
                    lang: lang.clone(),
                    name: first
                        .and_then(|t| t.get("name"))
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    automatic,
                    url: first
                        .and_then(|t| t.get("url"))
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    ext: first
                        .and_then(|t| t.get("ext"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("vtt")
                        .to_string(),
                });
            }
        }
    }
    subtitles.sort_by(|a, b| a.automatic.cmp(&b.automatic).then(a.lang.cmp(&b.lang)));
    let subtitle_count_warning = subtitles.len() > SUBTITLE_WARN_THRESHOLD;

    // I06: Bölümler
    let mut chapters = Vec::new();
    if let Some(arr) = val.get("chapters").and_then(|v| v.as_array()) {
        for (idx, c) in arr.iter().enumerate() {
            let start = c.get("start_time").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let end = c.get("end_time").and_then(|v| v.as_f64()).unwrap_or(start);
            let title = c
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Bölüm")
                .to_string();
            chapters.push(VideoChapter {
                index: idx + 1,
                title,
                start_secs: start,
                end_secs: end,
            });
        }
    }

    Ok(VideoInfo {
        id,
        url,
        title,
        safe_title,
        uploader,
        duration_secs,
        thumbnail,
        is_live,
        drm_protected,
        formats,
        audio_languages,
        subtitles,
        subtitle_count_warning,
        chapters,
        used_ua,
    })
}

/// I06: Kayıpsız anahtar kare bölümleme için FFmpeg argümanları üretir.
pub fn build_chapter_split_args(
    input: &Path,
    chapter: &VideoChapter,
    out_file: &Path,
) -> Vec<String> {
    vec![
        "-y".into(),
        "-ss".into(),
        format!("{:.3}", chapter.start_secs.max(0.0)),
        "-to".into(),
        format!("{:.3}", chapter.end_secs.max(chapter.start_secs)),
        "-i".into(),
        input.to_string_lossy().into_owned(),
        "-c".into(),
        "copy".into(),
        "-avoid_negative_ts".into(),
        "make_zero".into(),
        out_file.to_string_lossy().into_owned(),
    ]
}

/// I07: Hızlı (anahtar kare) veya tam (yeniden kodlama) kesim için FFmpeg argümanları.
pub fn build_clip_args(
    input: &Path,
    start_secs: f64,
    end_secs: f64,
    mode: ClipMode,
    out_file: &Path,
) -> Vec<String> {
    let mut args = vec![
        "-y".into(),
        "-ss".into(),
        format!("{:.3}", start_secs.max(0.0)),
        "-to".into(),
        format!("{:.3}", end_secs.max(start_secs)),
        "-i".into(),
        input.to_string_lossy().into_owned(),
    ];
    match mode {
        ClipMode::FastKeyframe => {
            args.extend(["-c".into(), "copy".into()]);
        }
        ClipMode::ExactReencode => {
            args.extend([
                "-c:v".into(),
                "libx264".into(),
                "-crf".into(),
                "18".into(),
                "-c:a".into(),
                "aac".into(),
            ]);
        }
    }
    args.push(out_file.to_string_lossy().into_owned());
    args
}

impl Manager {
    pub fn video_prefs(&self) -> VideoPreferences {
        let mut p: VideoPreferences = self
            .store
            .setting(VIDEO_PREFS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        // I13: UA listesinin günlük doğrulanma damgasını tazele.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if now - p.ua_verified_at >= 86_400 {
            p.ua_verified_at = now;
            let _ = self.store.set_setting(VIDEO_PREFS_KEY, &p);
        }
        p
    }

    pub fn set_video_prefs(
        &self,
        prefs: VideoPreferences,
    ) -> Result<VideoPreferences, ManagerError> {
        self.store.set_setting(VIDEO_PREFS_KEY, &prefs)?;
        Ok(prefs)
    }

    fn site_ua_map(&self) -> HashMap<String, String> {
        self.store
            .setting(SITE_UA_MEMORY_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn remember_site_ua(&self, host: &str, ua: &str) {
        let mut map = self.site_ua_map();
        map.insert(host.to_ascii_lowercase(), ua.to_string());
        let _ = self.store.set_setting(SITE_UA_MEMORY_KEY, &map);
    }

    /// I01, I12, I13, I14: `yt-dlp` ile video üst verisi sorgular.
    /// - Site başına hatırlanan tarayıcı kimliğiyle başlar; yalnızca site geri çevirirse (403)
    ///   başka kimlik dener (I13). Kaldırılmış video, ağ sorunu gibi hatalarda hemen durur.
    /// - Çerezle 403 alınırsa çerezsiz dener (I12). Çerezler asla günlüğe yazılmaz.
    /// - Yeni bir çözümleme ya da `cancel_probe` süreni durdurur.
    pub async fn probe_video(
        &self,
        url: &str,
        cookie_header: Option<&str>,
        cookie_browser: Option<&str>,
        cookie_profile: Option<&str>,
    ) -> Result<VideoInfo, ManagerError> {
        let tools = self
            .video_tools()
            .ok_or_else(|| ManagerError::Refused(video_run::NO_YTDLP.into()))?;
        let host = Url::parse(url.trim())
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_ascii_lowercase()))
            .unwrap_or_default();
        let saved = self.site_ua_map().get(&host).cloned();
        let mut uas: Vec<Option<String>> = vec![saved.clone()];
        if saved.is_some() {
            uas.push(None);
        }
        for &ua in ROTATING_USER_AGENTS.iter().take(2) {
            if !uas.iter().any(|x| x.as_deref() == Some(ua)) {
                uas.push(Some(ua.to_string()));
            }
        }

        let url_owned = url.trim().to_string();
        let default_dir = self.default_dir();
        let cookie_hdr = cookie_header.map(String::from);
        let cookie_br = cookie_browser
            .filter(|b| !b.trim().is_empty())
            .map(String::from);
        let cookie_pr = cookie_profile.map(String::from);
        let network = self.network().config().clone();
        let turn = self.probe_turn.clone();
        let mine = turn.fetch_add(1, Ordering::SeqCst) + 1;

        let (info, winning_ua) = tokio::task::spawn_blocking(
            move || -> Result<(VideoInfo, Option<String>), DownloadError> {
                let _guard = ToolUseGuard::acquire(ToolKind::YtDlp);
                let has_cookies = cookie_br.is_some() || cookie_hdr.is_some();
                let mut with_cookies = has_cookies;
                let mut queue = std::collections::VecDeque::from(uas);
                let mut last = DownloadError::Paused;
                while let Some(ua) = queue.pop_front() {
                    let mut cmd = video_run::base_command(
                        &tools,
                        &std::env::temp_dir(),
                        &network,
                        cookie_br.as_deref().filter(|_| with_cookies),
                        cookie_pr.as_deref(),
                        cookie_hdr.as_deref().filter(|_| with_cookies),
                    );
                    cmd.args([
                        "--dump-single-json",
                        "--no-playlist",
                        "--playlist-items",
                        "1",
                        "--no-warnings",
                    ]);
                    if let Some(u) = &ua {
                        cmd.arg("--user-agent").arg(u);
                    }
                    cmd.arg("--").arg(&url_owned);
                    let mut json = String::new();
                    let run = video_run::run_tool(
                        cmd,
                        &|| turn.load(Ordering::SeqCst) != mine,
                        Some(PROBE_LIMIT),
                        &mut |line| {
                            if line.starts_with('{') {
                                json = line.to_string();
                            }
                            false
                        },
                    )?;
                    if run.ok {
                        let val: Value = serde_json::from_str(&json).map_err(|_| {
                            DownloadError::Unreachable(
                                Code::VideoFailed,
                                "yt-dlp'nin yanıtı okunamadı.".into(),
                            )
                        })?;
                        let (val, single) = first_video(val);
                        let info = parse_ytdlp_json(&val, &default_dir, ua.clone())
                            .map_err(|e| DownloadError::Unreachable(Code::VideoFailed, e))?;
                        if single && !with_cookies {
                            video_run::remember_info(&url_owned, json.as_bytes());
                        }
                        return Ok((info, ua));
                    }
                    last = video_run::classify(&run.stderr, tools.ffmpeg.is_some());
                    if !run.stderr.contains("403") {
                        break;
                    }
                    // I12: çerezle geri çevrildiyse aynı kimlikle bir de çerezsiz.
                    if with_cookies {
                        with_cookies = false;
                        queue.push_front(ua);
                    }
                }
                Err(last)
            },
        )
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .map_err(ManagerError::Download)?;

        if let Some(ua) = winning_ua
            && !host.is_empty()
        {
            self.remember_site_ua(&host, &ua);
        }
        Ok(info)
    }

    /// Süren çözümlemeyi durdurur (pencere kapandı).
    pub fn cancel_probe(&self) {
        self.probe_turn.fetch_add(1, Ordering::SeqCst);
    }

    /// Video kapağını `data:` adresi olarak getirir (en çok 3 MB).
    pub async fn video_thumbnail(&self, url: &str) -> Option<String> {
        use std::fmt::Write as _;
        let u = Url::parse(url).ok().filter(|u| u.scheme() == "https")?;
        let client = self.network().client_with(false, &[], None).ok()?;
        let body = super::tools::fetch_limited(&client, u, 3 * 1024 * 1024)
            .await
            .ok()?;
        let mime = match body.as_slice() {
            [0xFF, 0xD8, ..] => "image/jpeg",
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            b if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" => "image/webp",
            _ => return None,
        };
        let mut out = String::with_capacity(body.len() * 3 + 32);
        let _ = write!(out, "data:{mime},");
        for b in &body {
            if b.is_ascii_alphanumeric() {
                out.push(*b as char);
            } else {
                let _ = write!(out, "%{b:02X}");
            }
        }
        Some(out)
    }

    /// I08: Oynatma listesi / kanalı 50'şerli sayfalar halinde listeler.
    pub async fn probe_playlist(
        &self,
        url: &str,
        start_index: usize,
        page_size: usize,
    ) -> Result<PlaylistPage, ManagerError> {
        let tools = self
            .video_tools()
            .ok_or_else(|| ManagerError::Refused(video_run::NO_YTDLP.into()))?;
        let network = self.network().config().clone();
        let start = start_index.max(1);
        let size = page_size.clamp(1, PLAYLIST_PAGE_SIZE);
        let end = start + size - 1;
        let url_owned = url.trim().to_string();
        let work_dir = std::env::temp_dir();
        let turn = self.probe_turn.clone();
        let mine = turn.fetch_add(1, Ordering::SeqCst) + 1;

        tokio::task::spawn_blocking(move || -> Result<PlaylistPage, DownloadError> {
            let _guard = ToolUseGuard::acquire(ToolKind::YtDlp);
            let mut cmd = video_run::base_command(&tools, &work_dir, &network, None, None, None);
            cmd.args([
                "--dump-single-json",
                "--flat-playlist",
                "--no-warnings",
                "--playlist-start",
                &start.to_string(),
                "--playlist-end",
                &end.to_string(),
                "--",
                &url_owned,
            ]);
            let mut json = String::new();
            let run = video_run::run_tool(
                cmd,
                &|| turn.load(Ordering::SeqCst) != mine,
                Some(PROBE_LIMIT),
                &mut |line| {
                    if line.starts_with('{') {
                        json = line.to_string();
                    }
                    false
                },
            )?;
            if !run.ok {
                return Err(video_run::classify(&run.stderr, tools.ffmpeg.is_some()));
            }
            let val: Value = serde_json::from_str(&json).map_err(|_| {
                DownloadError::Unreachable(Code::VideoFailed, "yt-dlp'nin yanıtı okunamadı.".into())
            })?;
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Oynatma listesi")
                .to_string();
            let total_count = val
                .get("playlist_count")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            let mut entries = Vec::new();
            if let Some(arr) = val.get("entries").and_then(|v| v.as_array()) {
                for (i, e) in arr.iter().enumerate() {
                    let entry_url = e
                        .get("url")
                        .or_else(|| e.get("webpage_url"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if entry_url.is_empty() {
                        continue;
                    }
                    entries.push(PlaylistEntry {
                        index: start + i,
                        id: e.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                        title: e
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Video")
                            .into(),
                        url: entry_url,
                        duration_secs: e.get("duration").and_then(|v| v.as_f64()),
                        uploader: e.get("uploader").and_then(|v| v.as_str()).map(String::from),
                    });
                }
            }
            let has_more = match total_count {
                Some(tot) => start + entries.len() <= tot,
                None => entries.len() >= size,
            };
            Ok(PlaylistPage {
                title,
                start_index: start,
                total_count,
                has_more,
                entries,
            })
        })
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .map_err(ManagerError::Download)
    }

    /// §13 #23: Video veya ses indirmeden yalnızca seçilen altyazıları indirip SRT'ye çevirir.
    pub async fn download_subtitles_only(
        &self,
        url: &str,
        langs: &[String],
        dir: Option<PathBuf>,
    ) -> Result<PathBuf, ManagerError> {
        let tools = self
            .video_tools()
            .ok_or_else(|| ManagerError::Refused(video_run::NO_YTDLP.into()))?;
        let network = self.network().config().clone();
        let out_dir = dir.unwrap_or_else(|| self.default_dir());
        let _ = fs::create_dir_all(&out_dir);
        let url_owned = url.trim().to_string();
        let lang_arg = if langs.is_empty() {
            "all".to_string()
        } else {
            langs.join(",")
        };
        let template = out_dir.join("%(title).120s.%(ext)s");
        tokio::task::spawn_blocking(move || -> Result<PathBuf, DownloadError> {
            let _g = ToolUseGuard::acquire(ToolKind::YtDlp);
            let mut cmd = video_run::base_command(&tools, &out_dir, &network, None, None, None);
            cmd.args([
                "--skip-download",
                "--no-playlist",
                "--write-subs",
                "--write-auto-subs",
                "--sub-langs",
                &lang_arg,
            ]);
            // SRT'ye çeviren FFmpeg'dir; yoksa altyazı geldiği biçimde (VTT) kalır.
            if tools.ffmpeg.is_some() {
                cmd.args(["--convert-subs", "srt"]);
            }
            cmd.arg("-o").arg(&template).arg("--").arg(&url_owned);
            let run = video_run::run_tool(cmd, &|| false, Some(PROBE_LIMIT * 3), &mut |_| false)?;
            if !run.ok {
                return Err(video_run::classify(&run.stderr, tools.ffmpeg.is_some()));
            }
            Ok(out_dir)
        })
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .map_err(ManagerError::Download)
    }
}

/// §13 #23: WebVTT altyazı metinlerini doğrudan SRT dosyaları olarak diske yazar.
pub fn write_subtitles_only_srt(
    base_name: &str,
    tracks: &[(&str, &str)],
    out_dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let mut created = Vec::new();
    for (lang, vtt) in tracks {
        let srt = vtt_to_srt(vtt);
        let safe_base = shorten_title_for_path(base_name, out_dir, "srt");
        let safe_lang: String = lang
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let p = out_dir.join(format!("{safe_base}.{safe_lang}.srt"));
        fs::write(&p, srt).map_err(|e| e.to_string())?;
        created.push(p);
    }
    Ok(created)
}
