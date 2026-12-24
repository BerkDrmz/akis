//! Video indirme işi: yt-dlp'yi ana listedeki sıradan bir indirme gibi yürütür.
//!
//! Kayıt `settings.video` taşıyorsa `Manager::launch` motor yerine buraya gelir; böylece yüzde,
//! hız, duraklatma, kuyruk, bildirim ve hata açıklaması öbür indirmelerle aynıdır.
//!
//! - İlerleme yt-dlp'nin satır satır yazdığı şablondan okunur (`AKISDL` / `AKISPP` / `AKISFILE`).
//! - Ara dosyalar hedef klasörün içindeki gizli `.akis-video-<no>` klasöründe durur; duraklatılan
//!   indirme oradan sürer, bitince ya da kayıt silinince klasör kalkar.
//! - İptal, yt-dlp'nin bütün süreç grubunu (içindeki FFmpeg dahil) sonlandırır.
//! - FFmpeg yoksa birleştirme gerektirmeyen tek parça sürüm seçilir; ayrı kalmış ses/görüntü
//!   dosyası bırakılmaz.
//! - Çözümlemede alınan bilgi kısa süre bellekte tutulur; indirme siteyi ikinci kez sorgulamaz.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::tools::{
    ToolKind, ToolUseGuard, apply_network_to_tool_cmd, find_tool, safe_tool_command,
};
use super::video::{
    AudioOutputFormat, COOKIE_BROWSERS, ClipMode, VideoDownloadRequest, clip_filename_suffix,
    looks_like_video_url, shorten_title_for_path,
};
use super::{AddRequest, DuplicatePolicy, Manager, ManagerError};
use crate::download::{DownloadError, LiveDetail, Outcome, Progress, Stage};
use crate::explain::Code;
use crate::net::NetworkConfig;
use crate::state::{DownloadId, Record, Status};

const POLL: Duration = Duration::from_millis(150);
/// İndirme sırasında hiç satır gelmezse bağlantı ölmüş sayılır.
const STALL: Duration = Duration::from_secs(120);
/// Çözümleme bilgisi bu süre boyunca yeniden kullanılır (adreslerin ömründen çok kısa).
const INFO_TTL: Duration = Duration::from_secs(20 * 60);
const INFO_KEEP: usize = 6;
const STDERR_KEEP: usize = 64 * 1024;

/// Bir video indirmesinin seçimleri; kayıtla birlikte saklanır (çerezin kendisi asla).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSpec {
    /// En çok bu yükseklik (1080 gibi); yoksa en iyisi.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    /// "En uyumlu": H.264 + AAC varsa yalnızca o.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub compatible: bool,
    /// Elle seçilen biçim; `max_height`'tan önce gelir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_only: Option<AudioOutputFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_lang: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub embed_thumbnail: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtitle_langs: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub embed_subtitles: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub embed_chapters: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub split_chapters: bool,
    /// Kesim aralığı (ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_ms: Option<(u64, u64)>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clip_exact: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookie_browser: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookie_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
}

fn filled(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

impl From<&VideoDownloadRequest> for VideoSpec {
    fn from(r: &VideoDownloadRequest) -> Self {
        let clip_ms = match (r.clip_start_secs, r.clip_end_secs) {
            (Some(s), Some(e)) if s >= 0.0 && e > s => {
                Some(((s * 1000.0) as u64, (e * 1000.0) as u64))
            }
            _ => None,
        };
        Self {
            max_height: r.max_height.filter(|h| *h > 0),
            compatible: r.compatible,
            format_id: filled(&r.format_id),
            audio_only: r.audio_only,
            audio_lang: filled(&r.audio_lang),
            embed_thumbnail: r.embed_thumbnail,
            subtitle_langs: r.subtitle_langs.clone(),
            embed_subtitles: r.embed_subtitles,
            embed_chapters: r.embed_chapters,
            split_chapters: r.split_chapters,
            clip_ms,
            clip_exact: clip_ms.is_some() && r.clip_mode == Some(ClipMode::ExactReencode),
            cookie_browser: filled(&r.cookie_browser),
            cookie_profile: filled(&r.cookie_profile),
            referrer: filled(&r.referrer)
                .filter(|u| u.starts_with("http") && !u.contains(char::is_control)),
        }
    }
}

impl VideoSpec {
    /// Listede görünecek uzantı (kesin ad iş bitince yt-dlp'den gelir).
    pub fn expected_ext(&self) -> &'static str {
        match self.audio_only {
            None => "mp4",
            Some(AudioOutputFormat::Original) => "m4a",
            Some(AudioOutputFormat::OpusCopy) => "opus",
            Some(AudioOutputFormat::Flac) => "flac",
            Some(_) => "mp3",
        }
    }

    /// Seçim FFmpeg olmadan yapılabilir mi?
    pub fn needs_ffmpeg(&self) -> bool {
        self.audio_only
            .is_some_and(|a| a != AudioOutputFormat::Original)
            || self.clip_ms.is_some()
            || self.split_chapters
            || self.embed_subtitles
    }
}

/// Biçim seçimi, sıralama ve son işlem argümanları.
///
/// Aynı çözünürlükte MP4 (H.264, yoksa AV1) + AAC yeğlenir: sistemin kendi oynatıcısında açılır.
/// VP9 yalnızca başka seçenek yoksa alınır; MKV olur ve QuickTime onu açamaz.
/// `max_height` yt-dlp'nin sıralamasına verilir; o yükseklik yoksa altındaki en yakını seçilir.
pub fn selection_args(spec: &VideoSpec, ffmpeg: bool) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    let lang = spec.audio_lang.as_deref().filter(|l| safe_token(l));
    if let Some(fmt) = spec.audio_only {
        if !ffmpeg {
            push(&["-f", "ba[ext=m4a]/ba"]);
            return a;
        }
        match lang {
            Some(l) => push(&["-f", &format!("ba[language={l}]/ba/b"), "-x"]),
            None => push(&["-f", "ba/b", "-x"]),
        }
        // Çok kanallı iz hem büyük hem kulaklıkta kısık çıkar: stereo yeğlenir.
        if !matches!(
            fmt,
            AudioOutputFormat::Original | AudioOutputFormat::OpusCopy
        ) {
            push(&["-S", "channels:2"]);
        }
        match fmt {
            AudioOutputFormat::Original => push(&["-S", "channels:2,acodec:m4a"]),
            AudioOutputFormat::Mp3Vbr => push(&["--audio-format", "mp3", "--audio-quality", "0"]),
            AudioOutputFormat::Mp3_320 => {
                push(&["--audio-format", "mp3", "--audio-quality", "320K"])
            }
            AudioOutputFormat::Mp3_256 => {
                push(&["--audio-format", "mp3", "--audio-quality", "256K"])
            }
            AudioOutputFormat::Mp3_192 => {
                push(&["--audio-format", "mp3", "--audio-quality", "192K"])
            }
            AudioOutputFormat::Mp3_128 => {
                push(&["--audio-format", "mp3", "--audio-quality", "128K"])
            }
            AudioOutputFormat::OpusCopy => {
                push(&["-S", "channels:2,acodec:opus", "--audio-format", "opus"])
            }
            AudioOutputFormat::Flac => push(&["--audio-format", "flac"]),
        }
    } else {
        let fid = spec.format_id.as_deref().filter(|f| safe_token(f));
        let selector = match (fid, ffmpeg) {
            // Tek parça sürüm: birleştirme gerekmez.
            (Some(f), false) => format!("{f}[vcodec!=none][acodec!=none]"),
            (None, false) => "b".into(),
            (None, true) if spec.compatible => {
                let any = "bv[vcodec^=avc1]+ba[ext=m4a]/b[vcodec^=avc1]/bv*+ba/b";
                match lang {
                    Some(l) => format!("bv[vcodec^=avc1]+ba[ext=m4a][language={l}]/{any}"),
                    None => any.into(),
                }
            }
            (Some(f), true) => match lang {
                Some(l) => format!("{f}+ba[language={l}]/{f}+ba/{f}"),
                None => format!("{f}+ba/{f}"),
            },
            (None, true) => match lang {
                Some(l) => format!("bv*+ba[language={l}]/bv*+ba/b"),
                None => "bv*+ba/b".into(),
            },
        };
        push(&["-f", &selector]);
        if fid.is_none() {
            let res = spec
                .max_height
                .map_or_else(|| "res".into(), |h| format!("res:{h}"));
            push(&[
                "-S",
                &format!("{res},fps,vext,proto,vcodec:h264,channels:2,acodec:m4a"),
            ]);
        } else {
            push(&["-S", "channels:2,acodec:m4a"]);
        }
        if ffmpeg {
            push(&["--merge-output-format", "mp4/mkv"]);
        }
    }
    if !ffmpeg {
        if !spec.subtitle_langs.is_empty() {
            push(&["--write-subs", "--write-auto-subs", "--sub-langs"]);
            a.push(spec.subtitle_langs.join(","));
        }
        return a;
    }
    if spec.embed_thumbnail {
        push(&["--embed-thumbnail"]);
    }
    if !spec.subtitle_langs.is_empty() {
        push(&["--write-subs", "--write-auto-subs", "--convert-subs", "srt"]);
        push(&["--sub-langs", &spec.subtitle_langs.join(",")]);
        if spec.embed_subtitles {
            push(&["--embed-subs"]);
        }
    }
    if spec.embed_chapters {
        push(&["--embed-chapters"]);
    }
    if spec.split_chapters {
        push(&["--split-chapters"]);
    }
    if let Some((s, e)) = spec.clip_ms {
        push(&[
            "--download-sections",
            &format!("*{:.2}-{:.2}", s as f64 / 1000.0, e as f64 / 1000.0),
        ]);
        if spec.clip_exact {
            push(&["--force-keyframes-at-cuts"]);
        }
    }
    a
}

/// Biçim kimliği ve dil kodu seçiciye yazılmadan önce: yalnızca zararsız karakterler.
fn safe_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// Gerekli araçların bulunduğu yerler.
#[derive(Debug, Clone)]
pub(super) struct Tools {
    pub ytdlp: PathBuf,
    pub ffmpeg: Option<PathBuf>,
    /// FFmpeg'in yanında FFprobe var mı (yt-dlp yalnızca orada arar).
    pub probe: bool,
    pub js: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

fn has_ffprobe(ffmpeg: &Path) -> bool {
    ToolKind::Ffprobe
        .bin_names()
        .iter()
        .any(|n| ffmpeg.with_file_name(n).is_file())
}

pub(super) const NO_YTDLP: &str =
    "yt-dlp kurulu değil. Video penceresinde Kur'a basınca Akış resmî kaynağından indirir.";
const NO_FFMPEG: &str = "Bu seçim için FFmpeg gerekiyor ama kurulu değil. Video penceresinde Kur'a basınca Akış indirir.";

impl Manager {
    pub(super) fn video_tools(&self) -> Option<Tools> {
        let cfg = self.tools_config();
        let mdir = self.tools_managed_dir();
        let find = |k| find_tool(k, &cfg, Some(&mdir)).map(|(p, _)| p);
        let ffmpeg = find(ToolKind::Ffmpeg);
        Some(Tools {
            ytdlp: find(ToolKind::YtDlp)?,
            probe: ffmpeg.as_deref().is_some_and(has_ffprobe),
            ffmpeg,
            js: find(ToolKind::JsRuntime),
            config: cfg
                .yt_dlp_config_path
                .map(PathBuf::from)
                .filter(|p| p.is_file()),
        })
    }

    /// Videoyu ana listeye ekler ve başlatır (`queue` ise sıraya koyar). Aynı seçimle yarım kalmış
    /// kayıt varsa o sürer; başka kalitede ya da bitmişse yeni kayıt açılır.
    pub fn add_video(
        self: &Arc<Self>,
        req: &VideoDownloadRequest,
        title: Option<&str>,
        queue_id: Option<crate::state::QueueId>,
    ) -> Result<Record, ManagerError> {
        let mut spec = VideoSpec::from(req);
        if self
            .video_tools()
            .is_some_and(|t| t.ffmpeg.is_none() && spec.needs_ffmpeg())
        {
            return Err(ManagerError::Refused(NO_FFMPEG.into()));
        }
        spec.subtitle_langs.retain(|l| safe_token(l));
        let url = req.url.trim().to_string();
        let same =
            |r: &Record| r.settings.video.as_ref() == Some(&spec) && r.status != Status::Done;
        let policy = if self.store.find_by_url(&url)?.first().is_some_and(same) {
            DuplicatePolicy::Reuse
        } else {
            DuplicatePolicy::Number
        };
        let dir = req.dir.clone();
        let name = title.map(str::trim).filter(|t| !t.is_empty()).map(|t| {
            let ext = spec.expected_ext();
            let d = dir.clone().unwrap_or_else(|| self.default_dir());
            // Dosya adında ":" olamaz; "Dizi: Bölüm" "Dizi_ Bölüm" değil "Dizi - Bölüm" olur.
            let mut base = shorten_title_for_path(&t.replace(": ", " - "), &d, ext);
            if let Some((s, e)) = spec.clip_ms {
                base.push_str(&clip_filename_suffix(s as f64 / 1000.0, e as f64 / 1000.0));
            }
            format!("{base}.{ext}")
        });
        let settings = crate::rules::DownloadSettings {
            video: Some(spec),
            ..Default::default()
        };
        self.add(AddRequest {
            url,
            dir,
            name,
            settings,
            queue: queue_id.is_some(),
            queue_id,
            on_duplicate: Some(policy),
            ..Default::default()
        })
    }

    /// `launch`'ın video kolu.
    pub(super) async fn run_video(
        self: &Arc<Self>,
        rec: &Record,
        spec: &VideoSpec,
        network: NetworkConfig,
        limit_bps: u64,
        tx: watch::Sender<Progress>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Outcome, DownloadError> {
        let tools = self
            .video_tools()
            .ok_or_else(|| DownloadError::Unreachable(Code::VideoTool, NO_YTDLP.into()))?;
        let job = Job {
            url: rec.url.clone(),
            dir: rec.dir.clone(),
            base: rec.name.as_deref().map(|n| stem_of(n, spec)),
            work: work_dir(&rec.dir, rec.id),
            spec: spec.clone(),
            cookie_header: None,
            tools,
            network,
            limit_bps,
        };
        tokio::task::spawn_blocking(move || {
            let send = |p: Progress| {
                let _ = tx.send(p);
            };
            let path = run_job(&job, &cancel, &send)?;
            finish(path, &send)
        })
        .await
        .map_err(|e| DownloadError::Io(std::io::Error::other(e.to_string())))?
    }

    /// Listeye girmeden indirir (komut satırı ve cihaza gönderme); iş bitince dosyanın yolu döner.
    pub async fn download_video(&self, req: VideoDownloadRequest) -> Result<PathBuf, ManagerError> {
        let tools = self
            .video_tools()
            .ok_or_else(|| ManagerError::Refused(NO_YTDLP.into()))?;
        let spec = VideoSpec::from(&req);
        if tools.ffmpeg.is_none() && spec.needs_ffmpeg() {
            return Err(ManagerError::Refused(NO_FFMPEG.into()));
        }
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
                "Bu içerik DRM ile korumalı; Akış korumalı içerikleri indirmez.".into(),
            ));
        }
        let dir = req.dir.clone().unwrap_or_else(|| self.default_dir());
        let mut base = shorten_title_for_path(&info.title, &dir, spec.expected_ext());
        if let Some((s, e)) = spec.clip_ms {
            base.push_str(&clip_filename_suffix(s as f64 / 1000.0, e as f64 / 1000.0));
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let work = dir.join(format!(
            ".akis-video-tek-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let job = Job {
            url: req.url.trim().to_string(),
            dir,
            base: Some(base),
            work: work.clone(),
            spec,
            cookie_header: req.cookies_header.clone(),
            tools,
            network: self.network().config().clone(),
            limit_bps: 0,
        };
        let r =
            tokio::task::spawn_blocking(move || run_job(&job, &AtomicBool::new(false), &|_| {}))
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let _ = fs::remove_dir_all(&work);
        r.map_err(|e| ManagerError::Refused(e.to_string()))
    }
}

/// Kaydın ara dosya klasörü.
pub(super) fn work_dir(dir: &Path, id: DownloadId) -> PathBuf {
    dir.join(format!(".akis-video-{id}"))
}

fn stem_of(name: &str, spec: &VideoSpec) -> String {
    name.strip_suffix(&format!(".{}", spec.expected_ext()))
        .unwrap_or(name)
        .to_string()
}

struct Job {
    url: String,
    dir: PathBuf,
    /// Uzantısız ad; yoksa videonun başlığı.
    base: Option<String>,
    work: PathBuf,
    spec: VideoSpec,
    cookie_header: Option<String>,
    tools: Tools,
    network: NetworkConfig,
    limit_bps: u64,
}

/// Aynı adlı dosya varsa numaralar ("Ad (2)"); uzantıdan bağımsız bakılır.
fn free_base(dir: &Path, base: &str, exts: &[&str]) -> String {
    let taken = |b: &str| exts.iter().any(|x| dir.join(format!("{b}.{x}")).exists());
    if !taken(base) {
        return base.to_string();
    }
    (2..10_000)
        .map(|n| format!("{base} ({n})"))
        .find(|b| !taken(b))
        .unwrap_or_else(|| base.to_string())
}

/// Ortak argümanlar: çözümleme ve indirme aynı araçları, ağı ve çerezi kullanır.
pub(super) fn base_command(
    tools: &Tools,
    dir: &Path,
    network: &NetworkConfig,
    cookie_browser: Option<&str>,
    cookie_profile: Option<&str>,
    cookie_header: Option<&str>,
) -> Command {
    let mut cmd = safe_tool_command(&tools.ytdlp, dir);
    // Başka bir programın yt-dlp ayarı Akış'ın seçimlerini değiştirmesin.
    cmd.args(["--ignore-config", "--color", "never", "--encoding", "utf-8"]);
    if let Some(c) = &tools.config {
        cmd.arg("--config-locations").arg(c);
    }
    cmd.args(["--socket-timeout", "20"]);
    if let Some(js) = &tools.js {
        // Akış'ın kurduğu Deno `PATH`'te değil; yeri açıkça söylenmezse YouTube biçimleri eksik gelir.
        let stem = js
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let runtime = if stem == "qjs" {
            "quickjs"
        } else {
            stem.as_str()
        };
        if matches!(runtime, "deno" | "node" | "bun" | "quickjs") {
            cmd.arg("--js-runtimes")
                .arg(format!("{runtime}:{}", js.display()));
        }
    }
    if let Some(ff) = &tools.ffmpeg {
        cmd.arg("--ffmpeg-location").arg(ff);
    }
    apply_network_to_tool_cmd(&mut cmd, network, ToolKind::YtDlp);
    if let Some(b) = cookie_browser.filter(|b| COOKIE_BROWSERS.contains(b)) {
        let spec = match cookie_profile.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => format!("{b}:{p}"),
            None => b.to_string(),
        };
        cmd.arg("--cookies-from-browser").arg(spec);
    } else if let Some(h) = cookie_header.map(str::trim).filter(|h| !h.is_empty()) {
        cmd.arg("--add-header").arg(format!("Cookie: {h}"));
    }
    cmd
}

fn run_job(
    job: &Job,
    cancel: &AtomicBool,
    send: &dyn Fn(Progress),
) -> Result<PathBuf, DownloadError> {
    let _g = ToolUseGuard::acquire(ToolKind::YtDlp);
    let _g2 = job
        .tools
        .ffmpeg
        .as_ref()
        .map(|_| ToolUseGuard::acquire(ToolKind::Ffmpeg));
    fs::create_dir_all(&job.dir)?;
    fs::create_dir_all(&job.work)?;
    if job.tools.ffmpeg.is_none() && job.spec.needs_ffmpeg() {
        return Err(DownloadError::Unreachable(
            Code::VideoTool,
            NO_FFMPEG.into(),
        ));
    }
    let ext = job.spec.expected_ext();
    let base = job
        .base
        .as_ref()
        .map(|b| free_base(&job.dir, b, &[ext, "mkv", "webm"]));
    let name = base.as_ref().map(|b| format!("{b}.{ext}"));
    send(stage(Stage::Preparing, 0, None, name.clone()));

    let cookies = job.spec.cookie_browser.is_some() || job.cookie_header.is_some();
    // Çerezle alınan bilgi oturum taşıyabilir; diske yazılmaz, site yeniden sorulur.
    let cached = if cookies { None } else { cached_info(&job.url) };
    let info_file = job.work.join("bilgi.json");
    let mut last = Err(DownloadError::Paused);
    for attempt in 0..2 {
        let use_cache = attempt == 0 && cached.is_some();
        if attempt == 1 && cached.is_none() {
            break;
        }
        if use_cache && let Some(bytes) = &cached {
            write_private(&info_file, bytes)?;
        }
        last = run_once(
            job,
            base.as_deref(),
            name.as_deref(),
            use_cache.then_some(info_file.as_path()),
            cancel,
            send,
        );
        let _ = fs::remove_file(&info_file);
        match &last {
            Ok(_) | Err(DownloadError::Paused) => break,
            // Saklanan bilgideki adresler eskimiş olabilir: bir kez siteden taze bilgiyle.
            Err(_) => forget_info(&job.url),
        }
    }
    if last.is_ok() {
        let _ = fs::remove_dir_all(&job.work);
    }
    last
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    o.open(path)?.write_all(bytes)
}

fn stage(s: Stage, downloaded: u64, total: Option<u64>, name: Option<String>) -> Progress {
    Progress {
        downloaded,
        total,
        name,
        detail: Some(LiveDetail {
            resumable: true,
            protocol: "yt-dlp".into(),
            stage: Some(s),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn run_once(
    job: &Job,
    base: Option<&str>,
    name: Option<&str>,
    info: Option<&Path>,
    cancel: &AtomicBool,
    send: &dyn Fn(Progress),
) -> Result<PathBuf, DownloadError> {
    let mut cmd = base_command(
        &job.tools,
        &job.dir,
        &job.network,
        job.spec.cookie_browser.as_deref(),
        job.spec.cookie_profile.as_deref(),
        job.cookie_header.as_deref(),
    );
    if let Some(r) = &job.spec.referrer {
        cmd.arg("--add-header").arg(format!("Referer: {r}"));
    }
    cmd.args([
        "--no-playlist",
        "--playlist-items",
        "1",
        "--newline",
        "--progress",
        "--retries",
        "10",
        "--fragment-retries",
        "10",
        "--concurrent-fragments",
        "4",
        "--progress-template",
        "download:AKISDL\t%(progress.status)s\t%(progress.downloaded_bytes)s\t%(progress.total_bytes,progress.total_bytes_estimate)s\t%(progress.speed)s\t%(info.format_id)s",
        "--progress-template",
        "postprocess:AKISPP\t%(progress.status)s\t%(progress.postprocessor)s",
        "--print",
        "before_dl:AKISPLAN\t%(filesize,filesize_approx)s\t%(title)s",
        "--print",
        "after_move:AKISFILE\t%(filepath)s",
    ]);
    let mut spec = job.spec.clone();
    // Kapak FFprobe ister; o yoksa (henüz kurulmadıysa) video kapaksız iner, iş yarıda kalmaz.
    spec.embed_thumbnail &= job.tools.probe;
    cmd.args(selection_args(&spec, job.tools.ffmpeg.is_some()));
    if job.limit_bps > 0 {
        cmd.arg("--limit-rate").arg(job.limit_bps.to_string());
    }
    cmd.arg("--paths")
        .arg(format!("home:{}", job.dir.display()))
        .arg("--paths")
        .arg(format!("temp:{}", job.work.display()))
        .arg("-o")
        .arg(match base {
            Some(b) => format!("{}.%(ext)s", b.replace('%', "%%")),
            None => "%(title).150B.%(ext)s".to_string(),
        });
    match info {
        Some(p) => cmd.arg("--load-info-json").arg(p),
        None => cmd.arg("--").arg(&job.url),
    };

    let mut meter = Meter::default();
    let mut name = name.map(String::from);
    let mut file: Option<PathBuf> = None;
    let mut post = false;
    // Birleştirme başladıysa artık indirme yoktur. İlerleme stdout'tan, adımlar stderr'den gelir;
    // geç okunan bir ilerleme satırı adımı geri alırsa uzun birleştirme "takıldı" sayılırdı.
    let mut downloaded_all = None;
    let run = run_tool(cmd, &|| cancel.load(Ordering::Relaxed), None, &mut |line| {
        let mut f = line.splitn(6, '\t');
        match f.next() {
            Some("AKISPLAN") => {
                meter.plan = f.next().and_then(number);
                if name.is_none() {
                    name = f.next().map(|t| {
                        let e = job.spec.expected_ext();
                        format!("{}.{e}", shorten_title_for_path(t, &job.dir, e))
                    });
                }
            }
            Some("AKISDL") => {
                let status = f.next().unwrap_or("");
                let done = f.next().and_then(number);
                let total = f.next().and_then(number);
                let speed = f.next().and_then(|s| s.trim().parse::<f64>().ok());
                meter.update(f.next().unwrap_or(""), status, done, total);
                let (downloaded, total) = meter.sum();
                if let Some(s) = downloaded_all {
                    send(stage(s, downloaded, total, name.clone()));
                    return false;
                }
                post = false;
                send(Progress {
                    bytes_per_sec: if status == "finished" {
                        0.0
                    } else {
                        speed.unwrap_or(0.0)
                    },
                    connections: 1,
                    ..stage(Stage::Downloading, downloaded, total, name.clone())
                });
            }
            Some("AKISPP") => {
                let started = f.next() == Some("started");
                let what = f.next().unwrap_or("");
                // "MoveFiles" gibi anlık adımlar gösterilmez.
                let s = match what {
                    "Merger" => Some(Stage::Merging),
                    "MoveFiles" | "" => None,
                    _ => Some(Stage::Converting),
                };
                if let (true, Some(s)) = (started, s) {
                    post = true;
                    // Bunlar indirmeden önce çalışır.
                    let early = ["SubtitlesConvertor", "ThumbnailsConvertor", "SponsorBlock"];
                    if !early.contains(&what) {
                        downloaded_all = Some(s);
                    }
                    let (downloaded, total) = meter.sum();
                    send(stage(s, downloaded, total, name.clone()));
                }
            }
            Some("AKISFILE") => file = f.next().map(PathBuf::from),
            _ => {}
        }
        // Birleştirme ve dönüştürme sessiz sürebilir; yalnızca indirirken susma hatadır.
        !post && job.spec.clip_ms.is_none()
    })?;
    if !run.ok {
        return Err(classify(&run.stderr, job.tools.ffmpeg.is_some()));
    }
    match file {
        Some(p) if p.is_file() => Ok(p),
        _ => Err(DownloadError::Unreachable(
            Code::VideoFailed,
            "yt-dlp bitti ama dosya bulunamadı.".into(),
        )),
    }
}

/// yt-dlp sayıyı `NA`, tamsayı ya da ondalık yazar.
fn number(s: &str) -> Option<u64> {
    let v: f64 = s.trim().parse().ok()?;
    (v.is_finite() && v >= 0.0).then_some(v as u64)
}

/// Görüntü ve ses ayrı iner; ikisi tek ilerleme çubuğunda toplanır.
#[derive(Default)]
struct Meter {
    plan: Option<u64>,
    parts: Vec<(String, u64, Option<u64>)>,
}

impl Meter {
    fn update(&mut self, id: &str, status: &str, done: Option<u64>, total: Option<u64>) {
        let i = match self.parts.iter().position(|p| p.0 == id) {
            Some(i) => i,
            None => {
                self.parts.push((id.to_string(), 0, None));
                self.parts.len() - 1
            }
        };
        let p = &mut self.parts[i];
        p.2 = total.or(p.2);
        // "finished" satırında inen bayt yerine yalnızca toplam gelebilir (önceden inmiş parça).
        let now = done.or(if status == "finished" { total } else { None });
        p.1 = now.unwrap_or(p.1).max(p.1);
        if status == "finished" {
            p.2 = Some(p.1);
        }
    }

    fn sum(&self) -> (u64, Option<u64>) {
        let done: u64 = self.parts.iter().map(|p| p.1).sum();
        let known: Option<u64> = self.parts.iter().map(|p| p.2).sum();
        let total = match (self.plan, known) {
            (Some(p), Some(k)) => Some(p.max(k)),
            (p, k) => p.or(k),
        };
        (done, total.map(|t| t.max(done)))
    }
}

fn finish(path: PathBuf, send: &dyn Fn(Progress)) -> Result<Outcome, DownloadError> {
    let mut f = fs::File::open(&path)?;
    let size = f.metadata()?.len();
    send(stage(
        Stage::Converting,
        size,
        Some(size),
        path.file_name().map(|n| n.to_string_lossy().into_owned()),
    ));
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    let sha256 = hex::encode(ctx.finish().as_ref());
    Ok(Outcome {
        path,
        size,
        sha256,
        checks: Vec::new(),
        received: size,
        etag: None,
        last_modified: None,
    })
}

// ============================================================================
// Süreç yürütme
// ============================================================================

pub(super) struct ToolRun {
    pub ok: bool,
    pub stderr: String,
}

fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        // yt-dlp bir alt süreçte çalışır, FFmpeg de onun altında: grup birlikte durur.
        unsafe { libc::kill(-pid, libc::SIGTERM) };
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .creation_flags(0x0800_0000)
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Aracı çalıştırır; her çıktı satırı `on_line`'a gider. `on_line` susmanın hata sayılıp
/// sayılmayacağını döndürür. İptalde `Paused`, süre dolunca zaman aşımı döner.
pub(super) fn run_tool(
    mut cmd: Command,
    cancelled: &dyn Fn() -> bool,
    limit: Option<Duration>,
    on_line: &mut dyn FnMut(&str) -> bool,
) -> Result<ToolRun, DownloadError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| {
        DownloadError::Unreachable(Code::VideoTool, format!("yt-dlp çalıştırılamadı: {e}"))
    })?;
    let out = child.stdout.take().expect("stdout");
    let err = child.stderr.take().expect("stderr");
    let (tx, rx) = mpsc::channel::<String>();
    let tx_err = tx.clone();
    std::thread::spawn(move || {
        let mut r = BufReader::new(out);
        let mut raw = Vec::new();
        while r.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
            let line = String::from_utf8_lossy(&raw).trim_end().to_string();
            raw.clear();
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let err_text = std::thread::spawn(move || {
        let mut r = BufReader::new(err);
        let mut raw = Vec::new();
        let mut all = String::new();
        while r.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
            // yt-dlp `--print` ile birlikte son işlem adımlarını stdout'a değil buraya yazar.
            if raw.starts_with(b"AKISPP") {
                let line = String::from_utf8_lossy(&raw).trim_end().to_string();
                let _ = tx_err.send(line);
            } else if all.len() < STDERR_KEEP {
                all.push_str(&String::from_utf8_lossy(&raw));
            }
            raw.clear();
        }
        all
    });

    let started = Instant::now();
    let mut heard = Instant::now();
    let mut watch_silence = limit.is_none();
    loop {
        match rx.recv_timeout(POLL) {
            Ok(line) => {
                heard = Instant::now();
                watch_silence = on_line(&line) && limit.is_none();
            }
            // Çıktı kapandı: süreç bitti ya da bitmek üzere.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancelled() {
            kill_group(&mut child);
            return Err(DownloadError::Paused);
        }
        if limit.is_some_and(|l| started.elapsed() > l)
            || (watch_silence && heard.elapsed() > STALL)
        {
            kill_group(&mut child);
            return Err(DownloadError::Network(
                Code::Timeout,
                "Site zamanında yanıt vermedi.".into(),
            ));
        }
    }
    let status = child.wait()?;
    Ok(ToolRun {
        ok: status.success(),
        stderr: err_text.join().unwrap_or_default(),
    })
}

/// yt-dlp'nin İngilizce hata çıktısını koda ve sade bir cümleye çevirir. Ham satır sonda kalır:
/// arayüz onu "Ayrıntı" altında gösterir.
pub fn classify(stderr: &str, ffmpeg: bool) -> DownloadError {
    let raw = stderr
        .lines()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("yt-dlp nedenini bildirmeden durdu")
        .trim_start_matches("ERROR:")
        .trim();
    let raw: String = raw.chars().take(400).collect();
    let low = raw.to_ascii_lowercase();
    let has = |xs: &[&str]| xs.iter().any(|x| low.contains(x));
    let (code, why) = if has(&["no space left"]) {
        (Code::DiskFull, "Diskte yer kalmadı.")
    } else if has(&["is not a valid url"]) {
        (Code::VideoUnsupported, "Bu geçerli bir adres değil.")
    } else if has(&["ffmpeg", "ffprobe"]) && has(&["not found", "not installed", "install"]) {
        (Code::VideoTool, "FFmpeg kurulu değil.")
    } else if has(&["requested format is not available"]) && !ffmpeg {
        (
            Code::VideoTool,
            "Bu videonun görüntüsü ve sesi ayrı; birleştirmek için FFmpeg gerekiyor.",
        )
    } else if has(&["drm"]) {
        (
            Code::VideoUnavailable,
            "Bu içerik DRM ile korumalı; Akış korumalı içerikleri indirmez.",
        )
    } else if has(&[
        "sign in",
        "log in",
        "login",
        "logged-in",
        "private video",
        "members-only",
        "join this channel",
        "cookies",
        "age-restricted",
        "confirm your age",
        "account",
    ]) && !has(&["account associated", "account has been terminated"])
    {
        (Code::VideoLogin, "Site oturum açmanızı istiyor.")
    } else if has(&[
        "unsupported url",
        "no video could be found",
        "no video formats",
        "there's no video",
    ]) {
        (
            Code::VideoUnsupported,
            "Bu sayfada indirilebilir video bulunamadı.",
        )
    } else if has(&[
        "video unavailable",
        "is unavailable",
        "not available",
        "has been removed",
        "no longer available",
        "terminated",
        "copyright",
        "in your country",
        "geo",
        "does not exist",
        "http error 404",
        "http error 410",
    ]) {
        (
            Code::VideoUnavailable,
            "Video kaldırılmış ya da bulunduğunuz yerde açık değil.",
        )
    } else if has(&["http error 429", "too many requests", "rate-limit"]) {
        (
            Code::RateLimited,
            "Site çok sık istek aldığı için bekletiyor.",
        )
    } else if has(&["timed out", "timeout"]) {
        (Code::Timeout, "Site zamanında yanıt vermedi.")
    } else if has(&[
        "failed to resolve",
        "getaddrinfo",
        "name or service not known",
        "nodename nor servname",
        "network is unreachable",
        "connection refused",
        "connection reset",
        "unable to connect",
    ]) {
        (Code::Network, "Siteye ulaşılamadı.")
    } else if has(&["permission denied", "operation not permitted"]) {
        (Code::Permission, "Klasöre yazılamıyor.")
    } else {
        (Code::VideoFailed, "Video indirilemedi.")
    };
    DownloadError::Unreachable(code, format!("{why} ({raw})"))
}

// ============================================================================
// Çözümleme bilgisini kısa süre saklama
// ============================================================================

type InfoEntry = (Instant, Arc<Vec<u8>>);
static INFO: Mutex<Option<HashMap<String, InfoEntry>>> = Mutex::new(None);

pub(super) fn remember_info(url: &str, json: &[u8]) {
    let mut g = INFO.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, (t, _)| t.elapsed() < INFO_TTL);
    if map.len() >= INFO_KEEP
        && let Some(old) = map
            .iter()
            .min_by_key(|(_, (t, _))| *t)
            .map(|(k, _)| k.clone())
    {
        map.remove(&old);
    }
    map.insert(
        url.trim().to_string(),
        (Instant::now(), Arc::new(json.to_vec())),
    );
}

pub(super) fn cached_info(url: &str) -> Option<Arc<Vec<u8>>> {
    let g = INFO.lock().unwrap();
    let (t, b) = g.as_ref()?.get(url.trim())?;
    (t.elapsed() < INFO_TTL).then(|| b.clone())
}

fn forget_info(url: &str) {
    if let Some(m) = INFO.lock().unwrap().as_mut() {
        m.remove(url.trim());
    }
}

/// Adres tek bir video sayfası mı? Yalnızca kesin olanlar: böyle bir adres dosya olarak
/// indirilirse elde web sayfası kalır, o yüzden `add` onu video olarak ekler.
pub fn is_video_page(raw: &str) -> bool {
    if !looks_like_video_url(raw) || looks_like_playlist_url(raw) {
        return false;
    }
    let Ok(u) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if super::video::is_stream_manifest(&u) {
        return true;
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let on = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    let path = u.path().to_ascii_lowercase();
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let first = segs.first().copied().unwrap_or("");
    if on("youtu.be") || on("fb.watch") {
        return segs.len() == 1;
    }
    if on("youtube.com") {
        return (first == "watch" && u.query_pairs().any(|(k, v)| k == "v" && !v.is_empty()))
            || (matches!(first, "shorts" | "live" | "embed") && segs.len() == 2);
    }
    if on("vimeo.com") {
        return segs
            .last()
            .is_some_and(|s| s.len() >= 5 && s.bytes().all(|b| b.is_ascii_digit()));
    }
    if on("x.com") || on("twitter.com") {
        return segs.len() >= 3 && segs[1] == "status";
    }
    if on("instagram.com") {
        return segs.iter().any(|s| matches!(*s, "reel" | "reels" | "tv")) && segs.len() >= 2;
    }
    if on("tiktok.com") {
        return segs.contains(&"video") || host.starts_with("vm.") || host.starts_with("vt.");
    }
    if on("twitch.tv") {
        return host.starts_with("clips.") || matches!(first, "videos") || segs.contains(&"clip");
    }
    if on("dailymotion.com") || on("facebook.com") {
        return segs
            .iter()
            .any(|s| matches!(*s, "video" | "videos" | "reel"))
            || (first == "watch" && u.query().is_some());
    }
    false
}

/// Oynatma listesi ya da kanal: tek video gibi çözümlenirse yt-dlp bütün listeyi gezer.
pub fn looks_like_playlist_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw.trim()) else {
        return false;
    };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if host != "youtube.com" && !host.ends_with(".youtube.com") {
        return false;
    }
    let p = u.path();
    p == "/playlist"
        || p.starts_with("/@")
        || ["/channel/", "/c/", "/user/"]
            .iter()
            .any(|x| p.starts_with(x))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_prefer_playable_formats_and_avoid_split_files_without_ffmpeg() {
        let hd = VideoSpec {
            max_height: Some(1080),
            embed_thumbnail: true,
            ..Default::default()
        };
        let a = selection_args(&hd, true).join(" ");
        assert!(
            a.contains("-f bv*+ba/b") && a.contains("res:1080,fps,vext,proto,vcodec:h264"),
            "{a}"
        );
        assert!(a.contains("--merge-output-format mp4/mkv") && a.contains("--embed-thumbnail"));
        let b = selection_args(&hd, false).join(" ");
        assert!(b.starts_with("-f b -S"), "{b}");
        assert!(!b.contains('+') && !b.contains("--embed"), "{b}");
        // Seçiciye karışabilecek kimlik ve dil yok sayılır.
        let odd = VideoSpec {
            format_id: Some("18/best --exec x".into()),
            audio_lang: Some("tr]+b".into()),
            ..Default::default()
        };
        assert!(
            selection_args(&odd, true)
                .join(" ")
                .contains("-f bv*+ba/b ")
        );
    }

    #[test]
    fn progress_of_picture_and_sound_adds_up_and_never_goes_back() {
        let mut m = Meter {
            plan: Some(1000),
            ..Default::default()
        };
        m.update("137", "downloading", Some(400), Some(800));
        assert_eq!(m.sum(), (400, Some(1000)));
        m.update("137", "finished", None, Some(800));
        assert_eq!(m.sum(), (800, Some(1000)));
        m.update("140", "downloading", Some(100), Some(300));
        assert_eq!(m.sum(), (900, Some(1100)));
        m.update("140", "downloading", Some(50), Some(300));
        assert_eq!(m.sum().0, 900);
        assert_eq!(number("NA"), None);
        assert_eq!(number("1234.7"), Some(1234));
    }

    #[test]
    fn tool_errors_become_plain_reasons() {
        let code = |s: &str| classify(s, true).code();
        assert_eq!(
            code(
                "WARNING: x\nERROR: [youtube] a: Sign in to confirm you’re not a bot. Use --cookies"
            ),
            Code::VideoLogin
        );
        assert_eq!(
            code("ERROR: [youtube] a: Video unavailable"),
            Code::VideoUnavailable
        );
        assert_eq!(
            code("ERROR: Unsupported URL: https://x.test/"),
            Code::VideoUnsupported
        );
        assert_eq!(
            code("ERROR: [generic] 'h' is not a valid URL"),
            Code::VideoUnsupported
        );
        assert_eq!(
            code("ERROR: unable to download: HTTP Error 403: Forbidden"),
            Code::VideoFailed
        );
        assert_eq!(
            code("ERROR: HTTP Error 429: Too Many Requests"),
            Code::RateLimited
        );
        assert_eq!(
            code("ERROR: [generic] Failed to resolve 'x.test'"),
            Code::Network
        );
        assert_eq!(
            code("ERROR: Postprocessing: ffprobe and ffmpeg not found. Please install"),
            Code::VideoTool
        );
        assert_eq!(
            classify("ERROR: Requested format is not available", false).code(),
            Code::VideoTool
        );
        assert_eq!(
            code("ERROR: [youtube] a: This video is unavailable"),
            code("ERROR: [youtube] a: Video unavailable")
        );
        let e = classify("ERROR: [youtube] a: Video unavailable", true).to_string();
        assert!(e.starts_with("Video kaldırılmış") && e.contains("Video unavailable"));
    }

    #[test]
    fn only_certain_video_pages_are_added_as_video() {
        for u in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtu.be/aqz-KE-bpKQ?t=3",
            "https://www.youtube.com/shorts/abc",
            "https://vimeo.com/123456",
            "https://x.com/a/status/1",
            "https://www.instagram.com/reel/abc/",
            "https://cdn.example.org/a/master.m3u8?t=1",
        ] {
            assert!(is_video_page(u), "{u}");
        }
        for u in [
            "https://www.youtube.com/",
            "https://www.youtube.com/playlist?list=PL1",
            "https://www.youtube.com/@kanal",
            "https://example.org/watch?v=1",
            "https://x.com/a",
            "https://www.reddit.com/r/a/dosya.zip",
        ] {
            assert!(!is_video_page(u), "{u}");
        }
        assert!(looks_like_playlist_url(
            "https://www.youtube.com/@kanal/videos"
        ));
    }

    #[test]
    fn existing_names_are_numbered() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(free_base(d.path(), "a", &["mp4"]), "a");
        fs::write(d.path().join("a.mp4"), b"x").unwrap();
        assert_eq!(free_base(d.path(), "a", &["mp4"]), "a (2)");
    }
}
