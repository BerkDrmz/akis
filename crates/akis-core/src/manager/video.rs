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
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::tools::{ToolKind, ToolUseGuard, find_tool, safe_tool_command};
use super::{Manager, ManagerError};

pub const VIDEO_PREFS_KEY: &str = "video_prefs";
pub const SITE_UA_MEMORY_KEY: &str = "video_site_ua";
pub const SUBTITLE_WARN_THRESHOLD: usize = 20;
pub const PLAYLIST_PAGE_SIZE: usize = 50;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoPreferences {
    pub default_audio_lang: Option<String>,
    pub prefer_compatible_h264: bool,
    pub cookie_browser: Option<String>,
    pub cookie_profile: Option<String>,
    /// I13: UA listesinin son günlük doğrulama zamanı (unix sn).
    pub ua_verified_at: i64,
}

impl Default for VideoPreferences {
    fn default() -> Self {
        Self {
            default_audio_lang: Some("tr".into()),
            prefer_compatible_h264: false,
            cookie_browser: None,
            cookie_profile: None,
            ua_verified_at: 0,
        }
    }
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
    ];
    video_hosts
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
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
    if let Some(arr) = val.get("formats").and_then(|v| v.as_array()) {
        for f in arr {
            if f.get("has_drm").and_then(|v| v.as_bool()) == Some(true) {
                drm_protected = true;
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
            let audio_only = vcodec.is_none() && acodec.is_some();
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

/// I02: "En uyumlu (H.264 + AAC)" veya seçili ses/kalite için `yt-dlp -f` seçicisi üretir.
pub fn build_format_selector(req: &VideoDownloadRequest) -> String {
    if req.audio_only.is_some() {
        return match &req.audio_lang {
            Some(lang) if !lang.trim().is_empty() => {
                format!("bestaudio[language={lang}]/bestaudio/best")
            }
            _ => "bestaudio/best".into(),
        };
    }
    if let Some(fid) = req.format_id.as_deref().filter(|s| !s.trim().is_empty()) {
        if fid == "compatible_h264" {
            return "bestvideo[vcodec^=avc1]+bestaudio[acodec^=mp4a]/best[ext=mp4]/best".into();
        }
        if let Some(lang) = req.audio_lang.as_deref().filter(|s| !s.trim().is_empty()) {
            return format!("{fid}+bestaudio[language={lang}]/{fid}+bestaudio/{fid}");
        }
        return format!("{fid}+bestaudio/{fid}");
    }
    "bestvideo+bestaudio/best".into()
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
    /// - Site başına hatırlanan UA ile başlar; reddedilirse güncel UA listesini dener (I13).
    /// - 403 alınırsa çerezsiz bir kez daha dener (I12). Çerezler asla günlüğe yazılmaz.
    pub async fn probe_video(
        &self,
        url: &str,
        cookie_header: Option<&str>,
        cookie_browser: Option<&str>,
        cookie_profile: Option<&str>,
    ) -> Result<VideoInfo, ManagerError> {
        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let (ytdlp, _) = find_tool(ToolKind::YtDlp, &tools_cfg, Some(&mdir)).ok_or_else(|| {
            ManagerError::Refused(
                "yt-dlp bulunamadı; Ayarlar veya İlk Kurulum'dan yt-dlp yolunu seçin.".into(),
            )
        })?;
        let host = Url::parse(url.trim())
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_ascii_lowercase()))
            .unwrap_or_default();

        // Aday UA sırası: önce bu site için işe yaramış olan, sonra güncel liste (I13).
        let mut uas: Vec<Option<String>> = Vec::new();
        if let Some(saved) = self.site_ua_map().get(&host) {
            uas.push(Some(saved.clone()));
        }
        uas.push(None);
        for &ua in ROTATING_USER_AGENTS {
            if !uas.iter().any(|x| x.as_deref() == Some(ua)) {
                uas.push(Some(ua.to_string()));
            }
        }

        let url_owned = url.trim().to_string();
        let default_dir = self.default_dir.clone();
        let cookie_hdr = cookie_header.map(String::from);
        let cookie_br = cookie_browser.map(String::from);
        let cookie_pr = cookie_profile.map(String::from);
        let ytdlp_cfg = tools_cfg.yt_dlp_config_path.clone();

        let (info, winning_ua) =
            tokio::task::spawn_blocking(move || -> Result<(VideoInfo, Option<String>), String> {
                let _guard = ToolUseGuard::acquire(ToolKind::YtDlp);
                let mut last_err = String::new();
                let mut try_cookies = true;

                for ua in uas {
                    let mut cmd = safe_tool_command(&ytdlp, &default_dir);
                    cmd.args(["--dump-single-json", "--no-playlist", "--no-warnings"]);
                    if let Some(ref cfg_file) = ytdlp_cfg
                        && Path::new(cfg_file).is_file()
                    {
                        cmd.arg("--config-locations").arg(cfg_file);
                    }
                    if let Some(ref u) = ua {
                        cmd.arg("--user-agent").arg(u);
                    }
                    if try_cookies {
                        if let Some(ref br) = cookie_br
                            && COOKIE_BROWSERS.contains(&br.as_str())
                        {
                            let spec = match &cookie_pr {
                                Some(p) if !p.trim().is_empty() => format!("{br}:{}", p.trim()),
                                _ => br.clone(),
                            };
                            cmd.arg("--cookies-from-browser").arg(spec);
                        } else if let Some(ref ch) = cookie_hdr
                            && !ch.trim().is_empty()
                        {
                            cmd.arg("--add-header")
                                .arg(format!("Cookie: {}", ch.trim()));
                        }
                    }
                    cmd.arg("--").arg(&url_owned);

                    let out = cmd
                        .output()
                        .map_err(|e| format!("yt-dlp çalıştırılamadı: {e}"))?;
                    if out.status.success() {
                        let val: Value = serde_json::from_slice(&out.stdout)
                            .map_err(|e| format!("yt-dlp JSON ayrıştırılamadı: {e}"))?;
                        let info = parse_ytdlp_json(&val, &default_dir, ua.clone())?;
                        return Ok((info, ua));
                    }
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    // I12: 403 alınırsa çerezsiz bir kez daha dene!
                    if try_cookies && stderr.contains("403") {
                        try_cookies = false;
                    }
                    last_err = stderr;
                }
                Err(if last_err.is_empty() {
                    "Video bilgisi alınamadı.".into()
                } else {
                    last_err
                })
            })
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?
            .map_err(ManagerError::Refused)?;

        if let Some(ua) = winning_ua
            && !host.is_empty()
        {
            self.remember_site_ua(&host, &ua);
        }
        Ok(info)
    }

    /// I08: Oynatma listesi / kanalı 50'şerli sayfalar halinde listeler.
    pub async fn probe_playlist(
        &self,
        url: &str,
        start_index: usize,
        page_size: usize,
    ) -> Result<PlaylistPage, ManagerError> {
        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let (ytdlp, _) = find_tool(ToolKind::YtDlp, &tools_cfg, Some(&mdir))
            .ok_or_else(|| ManagerError::Refused("yt-dlp bulunamadı.".into()))?;
        let start = start_index.max(1);
        let size = page_size.clamp(1, PLAYLIST_PAGE_SIZE);
        let end = start + size - 1;
        let url_owned = url.trim().to_string();
        let work_dir = self.default_dir.clone();

        tokio::task::spawn_blocking(move || -> Result<PlaylistPage, String> {
            let _guard = ToolUseGuard::acquire(ToolKind::YtDlp);
            let out = safe_tool_command(&ytdlp, &work_dir)
                .args([
                    "--dump-single-json",
                    "--flat-playlist",
                    "--no-warnings",
                    "--playlist-start",
                    &start.to_string(),
                    "--playlist-end",
                    &end.to_string(),
                    "--",
                    &url_owned,
                ])
                .output()
                .map_err(|e| format!("yt-dlp çalıştırılamadı: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            let val: Value =
                serde_json::from_slice(&out.stdout).map_err(|e| format!("JSON hatası: {e}"))?;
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
        .map_err(ManagerError::Refused)
    }

    /// I02–I07, I14: Video/ses indirmeyi yt-dlp + FFmpeg (veya DRM ise ret) üzerinden çalıştırır.
    pub async fn download_video(&self, req: VideoDownloadRequest) -> Result<PathBuf, ManagerError> {
        let info = self
            .probe_video(
                &req.url,
                req.cookies_header.as_deref(),
                req.cookie_browser.as_deref(),
                req.cookie_profile.as_deref(),
            )
            .await?;
        if info.drm_protected {
            return Err(ManagerError::Refused(
                "Bu içerik DRM ile korumalı; Akış korumalı içerikleri indirmez (I14).".into(),
            ));
        }

        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let (ytdlp, _) = find_tool(ToolKind::YtDlp, &tools_cfg, Some(&mdir))
            .ok_or_else(|| ManagerError::Refused("yt-dlp bulunamadı.".into()))?;
        let ffmpeg = find_tool(ToolKind::Ffmpeg, &tools_cfg, Some(&mdir)).map(|(p, _)| p);
        let dir = req.dir.clone().unwrap_or_else(|| self.default_dir.clone());
        let _ = fs::create_dir_all(&dir);

        let ext = match req.audio_only {
            Some(
                AudioOutputFormat::Mp3Vbr
                | AudioOutputFormat::Mp3_320
                | AudioOutputFormat::Mp3_256
                | AudioOutputFormat::Mp3_192
                | AudioOutputFormat::Mp3_128,
            ) => "mp3",
            Some(AudioOutputFormat::OpusCopy) => "opus",
            Some(AudioOutputFormat::Flac) => "flac",
            Some(AudioOutputFormat::Original) => "m4a",
            None => "mp4",
        };
        let mut base = shorten_title_for_path(&info.title, &dir, ext);
        if let (Some(s), Some(e)) = (req.clip_start_secs, req.clip_end_secs) {
            base.push_str(&clip_filename_suffix(s, e));
        }
        let template = dir.join(format!("{base}.%(ext)s"));
        let selector = build_format_selector(&req);

        tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
            let _g = ToolUseGuard::acquire(ToolKind::YtDlp);
            let mut cmd = safe_tool_command(&ytdlp, &dir);
            cmd.args(["--no-playlist", "-f", &selector, "-o"])
                .arg(&template);
            if let Some(ff) = &ffmpeg {
                cmd.arg("--ffmpeg-location").arg(ff);
            }
            if let Some(fmt) = req.audio_only {
                cmd.arg("-x");
                match fmt {
                    AudioOutputFormat::Original => {}
                    AudioOutputFormat::Mp3Vbr => {
                        cmd.args(["--audio-format", "mp3", "--audio-quality", "0"]);
                    }
                    AudioOutputFormat::Mp3_320 => {
                        cmd.args(["--audio-format", "mp3", "--audio-quality", "320K"]);
                    }
                    AudioOutputFormat::Mp3_256 => {
                        cmd.args(["--audio-format", "mp3", "--audio-quality", "256K"]);
                    }
                    AudioOutputFormat::Mp3_192 => {
                        cmd.args(["--audio-format", "mp3", "--audio-quality", "192K"]);
                    }
                    AudioOutputFormat::Mp3_128 => {
                        cmd.args(["--audio-format", "mp3", "--audio-quality", "128K"]);
                    }
                    AudioOutputFormat::OpusCopy => {
                        cmd.args(["--audio-format", "opus"]);
                    }
                    AudioOutputFormat::Flac => {
                        cmd.args(["--audio-format", "flac"]);
                    }
                }
            }
            if req.embed_thumbnail {
                cmd.arg("--embed-thumbnail");
            }
            if !req.subtitle_langs.is_empty() {
                cmd.args([
                    "--write-subs",
                    "--write-auto-subs",
                    "--convert-subs",
                    "srt",
                    "--sub-langs",
                ]);
                cmd.arg(req.subtitle_langs.join(","));
                if req.embed_subtitles {
                    cmd.arg("--embed-subs");
                }
            }
            if req.embed_chapters {
                cmd.arg("--embed-chapters");
            }
            if req.split_chapters {
                cmd.arg("--split-chapters");
            }
            if let (Some(s), Some(e)) = (req.clip_start_secs, req.clip_end_secs) {
                cmd.arg("--download-sections")
                    .arg(format!("*{s:.2}-{e:.2}"));
                if req.clip_mode == Some(ClipMode::ExactReencode) {
                    cmd.arg("--force-keyframes-at-cuts");
                }
            }
            cmd.arg("--").arg(&req.url);
            let out = cmd.output().map_err(|e| format!("yt-dlp hatası: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            Ok(dir.join(format!("{base}.{ext}")))
        })
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .map_err(ManagerError::Refused)
    }

    /// §13 #23: Video veya ses indirmeden yalnızca seçilen altyazıları indirip SRT'ye çevirir.
    pub async fn download_subtitles_only(
        &self,
        url: &str,
        langs: &[String],
        dir: Option<PathBuf>,
    ) -> Result<PathBuf, ManagerError> {
        let tools_cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let (ytdlp, _) = find_tool(ToolKind::YtDlp, &tools_cfg, Some(&mdir))
            .ok_or_else(|| ManagerError::Refused("yt-dlp bulunamadı.".into()))?;
        let out_dir = dir.unwrap_or_else(|| self.default_dir.clone());
        let _ = fs::create_dir_all(&out_dir);
        let url_owned = url.trim().to_string();
        let lang_arg = if langs.is_empty() {
            "all".to_string()
        } else {
            langs.join(",")
        };
        let template = out_dir.join("%(title).120s.%(ext)s");
        tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
            let _g = ToolUseGuard::acquire(ToolKind::YtDlp);
            let out = safe_tool_command(&ytdlp, &out_dir)
                .args([
                    "--skip-download",
                    "--no-playlist",
                    "--write-subs",
                    "--write-auto-subs",
                    "--convert-subs",
                    "srt",
                    "--sub-langs",
                    &lang_arg,
                    "-o",
                ])
                .arg(&template)
                .arg("--")
                .arg(&url_owned)
                .output()
                .map_err(|e| format!("yt-dlp hatası: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            Ok(out_dir)
        })
        .await
        .map_err(|e| ManagerError::Refused(e.to_string()))?
        .map_err(ManagerError::Refused)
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
