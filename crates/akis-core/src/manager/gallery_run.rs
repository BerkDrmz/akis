//! Resim galerisi işi: bir galeri ana listede tek satırdır (J01–J02).
//!
//! Kayıt `settings.gallery` taşıyorsa `Manager::launch` dosya motoru yerine buraya gelir.
//! `gallery-dl` yalnızca adresleri listeler (satır satır, listeleme sürerken indirme başlar);
//! resimleri Akış'ın kendi motoru 4'er 4'er indirir. Böylece site kuralı, proxy, hız sınırı, kota
//! ve "internetten geldi" işareti öbür indirmelerle aynıdır.
//!
//! - Resimler galerinin kendi klasörüne iner; durdurunca inenler kalır.
//! - Site "çok sık istiyorsun" derse (429, 503) verdiği süre kadar beklenir, kalan resimler tek tek
//!   alınır.
//! - Hangi resimlerin alındığı galeri adresiyle saklanır: sürdürünce ya da aynı galeri yeniden
//!   eklenince yalnızca yenileri iner. Klasör silinmişse baştan alınır.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use super::gallery::{GalleryImage, GalleryLine, GalleryStartRequest, is_gallery_file, parse_line};
use super::throttle::TokenBucket;
use super::tools::{
    ToolKind, ToolUseGuard, apply_network_to_tool_cmd, find_tool, safe_tool_command,
};
use super::video::{COOKIE_BROWSERS, shorten_title_for_path};
use super::video_run::run_tool;
use super::{AddRequest, DuplicatePolicy, Manager, ManagerError};
use crate::download::{self, DownloadError, LiveDetail, Outcome, Progress, Stage};
use crate::explain::Code;
use crate::rules::{DownloadSettings, is_cookie_header};
use crate::state::{QueueId, Record, Status};
use crate::storage::{self, PART_SUFFIX};

/// Aynı anda inen resim sayısı (J02).
pub const GALLERY_CONCURRENCY: usize = 4;
const TICK: Duration = Duration::from_millis(250);
/// İnen resimlerin listesi en geç bu aralıkla diske yazılır.
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// Hiçbiri inmeden bu kadar resim üst üste başarısızsa durulur; site boşuna zorlanmaz.
const GIVE_UP_AFTER: usize = 8;
/// Site süre vermeden "çok sık istiyorsun" derse ilk bekleme; üst üste oldukça iki katına çıkar.
const REST: Duration = Duration::from_secs(30);
/// Site bundan uzun beklemek isterse iş durur.
const MAX_REST: Duration = Duration::from_secs(30 * 60);
/// Arada hiç resim inmeden bu kadar kez beklendiyse durulur.
const MAX_RESTS: u32 = 3;
const NO_TOOL: &str =
    "gallery-dl kurulu değil. Resim galerisi ekranında Kur'a basınca Akış indirir.";

/// Kaydın galeri seçimleri.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GallerySpec {
    /// "En fazla N dosya".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_files: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookie_browser: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookie_profile: Option<String>,
}

impl From<&GalleryStartRequest> for GallerySpec {
    fn from(r: &GalleryStartRequest) -> Self {
        let filled = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        };
        Self {
            max_files: r.max_files.filter(|n| *n > 0),
            cookie_browser: filled(&r.cookie_browser),
            cookie_profile: filled(&r.cookie_profile),
        }
    }
}

/// Galerinin klasörü ve alınmış resimleri; kayıt listeden silinse de kalır.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Memory {
    dir: PathBuf,
    seen: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GalleryOutcome {
    pub dir: PathBuf,
    /// Bu çalıştırmada inen.
    pub new_files: usize,
    /// Daha önce alındığı için atlanan.
    pub skipped: usize,
    /// Sitede artık olmayan (404).
    pub gone: usize,
    /// Klasördeki toplam boyut.
    pub size: u64,
}

/// Bir çalıştırma için gerekenler; listedeki kayıttan ya da komut satırından gelir.
struct Job {
    url: String,
    /// Galeri klasörünün içine açılacağı klasör.
    parent: PathBuf,
    /// Galeri klasörünün adı; yoksa galerinin başlığı.
    name: Option<String>,
    spec: GallerySpec,
    settings: DownloadSettings,
    limiter: Option<Arc<TokenBucket>>,
}

fn memory_key(url: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, url.as_bytes());
    format!("gallery:{}", hex::encode(&d.as_ref()[..12]))
}

/// Resmin kalıcı kimliği. Site adrese her seferinde başka imza ekleyebilir; dosya adı yolda
/// yazıyorsa sorgu kısmı sayılmaz.
fn image_key(raw: &str) -> String {
    let Ok(mut u) = url::Url::parse(raw) else {
        return raw.to_string();
    };
    u.set_fragment(None);
    if Path::new(u.path()).extension().is_some() {
        u.set_query(None);
    }
    u.into()
}

fn folder_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().ends_with(PART_SUFFIX))
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

impl Manager {
    fn gallery_bin(&self) -> Option<PathBuf> {
        find_tool(
            ToolKind::GalleryDl,
            &self.tools_config(),
            Some(&self.tools_managed_dir()),
        )
        .map(|(p, _)| p)
    }

    /// Galeriyi ana listeye ekler ve başlatır. Aynı galeri listedeyse o kayıt sürer; bitmişse
    /// yalnızca yeni resimleri alır.
    pub fn add_gallery(
        self: &Arc<Self>,
        req: &GalleryStartRequest,
        queue_id: Option<QueueId>,
    ) -> Result<Record, ManagerError> {
        let url = req.url.trim().to_string();
        if !url::Url::parse(&url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return Err(ManagerError::Refused(
                "Galeri adresi http ya da https ile başlamalı.".into(),
            ));
        }
        if self.gallery_bin().is_none() {
            return Err(ManagerError::Refused(NO_TOOL.into()));
        }
        let spec = GallerySpec::from(req);
        let old = self
            .store
            .find_by_url(&url)?
            .into_iter()
            .find(|r| r.settings.gallery.is_some());
        if let Some(old) = old {
            if self.is_active(old.id) || old.status == Status::Running {
                return Ok(old);
            }
            if old.status == Status::Done {
                self.store.prepare_redownload(old.id, None)?;
            }
            let settings = DownloadSettings {
                gallery: Some(spec),
                ..old.settings.clone()
            };
            self.store
                .set_settings(old.id, &settings, old.connections)?;
            return self.resume(old.id);
        }
        self.add(AddRequest {
            url,
            dir: req.dir.clone(),
            name: req.title.as_deref().and_then(folder_name),
            category: Some("images".into()),
            settings: DownloadSettings {
                gallery: Some(spec),
                ..Default::default()
            },
            queue: queue_id.is_some(),
            queue_id,
            on_duplicate: Some(DuplicatePolicy::Number),
            ..Default::default()
        })
    }

    /// `launch`'ın galeri kolu.
    pub(super) async fn run_gallery_record(
        self: &Arc<Self>,
        rec: &Record,
        spec: &GallerySpec,
        limiter: Option<Arc<TokenBucket>>,
        tx: watch::Sender<Progress>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Outcome, DownloadError> {
        let job = Job {
            url: rec.url.clone(),
            parent: rec.dir.clone(),
            name: rec.name.clone(),
            spec: spec.clone(),
            settings: rec.settings.clone(),
            limiter,
        };
        let out = self
            .run_gallery_job(&job, cancel, &|p| {
                let _ = tx.send(p);
            })
            .await?;
        if out.gone > 0 {
            let _ = self.store.log(
                rec.id,
                "gallery_gone",
                Some(&format!("{} resim sitede artık yok, atlandı", out.gone)),
            );
        }
        Ok(Outcome {
            path: out.dir,
            size: out.size,
            sha256: String::new(),
            checks: Vec::new(),
            received: out.size,
            etag: None,
            last_modified: None,
        })
    }

    /// Listeye girmeden indirir (komut satırı).
    pub async fn download_gallery(
        &self,
        req: &GalleryStartRequest,
        cancel: Arc<AtomicBool>,
        progress: &(dyn Fn(Progress) + Sync),
    ) -> Result<GalleryOutcome, ManagerError> {
        let job = Job {
            url: req.url.trim().to_string(),
            parent: req.dir.clone().unwrap_or_else(|| self.default_dir()),
            name: req.title.as_deref().and_then(folder_name),
            spec: GallerySpec::from(req),
            settings: DownloadSettings::default(),
            limiter: None,
        };
        Ok(self.run_gallery_job(&job, cancel, progress).await?)
    }

    fn list_command(&self, bin: &Path, job: &Job) -> Command {
        let mut cmd = safe_tool_command(bin, &std::env::temp_dir());
        // Satır satır JSON: uzun galeride ilk resimler listeleme bitmeden inmeye başlar.
        // `private` resmin istediği başlıkları (Referer) da yazdırır.
        cmd.args([
            "--resolve-json",
            "-o",
            "output.jsonl=true",
            "-o",
            "output.private=true",
            // Ulaşılamayan sitede dakikalarca "Hazırlanıyor" yazmasın (varsayılan 5 kez 30 sn).
            "--http-timeout",
            "20",
            "--retries",
            "2",
        ]);
        // Önbelleği ev klasörüne değil Akış'ın araç klasörüne yazılır.
        let cache = self.tools_managed_dir();
        if fs::create_dir_all(&cache).is_ok() {
            cmd.arg("--cache-file")
                .arg(cache.join("gallery-dl-onbellek.sqlite3"));
        }
        if let Some(n) = job.spec.max_files {
            cmd.arg("--range").arg(format!("1-{n}"));
        }
        if let Some(b) = job
            .spec
            .cookie_browser
            .as_deref()
            .filter(|b| COOKIE_BROWSERS.contains(b))
        {
            cmd.arg("--cookies-from-browser")
                .arg(match &job.spec.cookie_profile {
                    Some(p) => format!("{b}:{p}"),
                    None => b.to_string(),
                });
        }
        apply_network_to_tool_cmd(&mut cmd, self.network().config(), ToolKind::GalleryDl);
        cmd.arg("--").arg(&job.url);
        cmd
    }

    fn image_options(
        &self,
        job: &Job,
        img: &GalleryImage,
        dir: &Path,
        name: &str,
    ) -> download::DownloadOptions {
        let mut settings = DownloadSettings {
            gallery: None,
            connections: Some(1),
            ..job.settings.clone()
        };
        let host = |u: &str| {
            url::Url::parse(u)
                .ok()
                .and_then(|u| u.host_str().map(String::from))
        };
        // Galeri sayfasının çerezi başka sunucudaki resme gönderilmez.
        if host(&img.url) != host(&job.url) {
            settings.headers.retain(|(k, _)| !is_cookie_header(k));
        }
        for (k, v) in &img.headers {
            settings.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(k));
            settings.headers.push((k.clone(), v.clone()));
        }
        if !settings
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("referer"))
        {
            // Çoğu resim sunucusu isteğin kendi sitesinden geldiğini görmek ister.
            settings.headers.push(("Referer".into(), job.url.clone()));
        }
        let mut opts = self.options_for(&img.url, dir.to_path_buf(), &settings);
        opts.name = Some(name.to_string());
        opts.max_server_wait = Duration::ZERO;
        opts.limiter = job.limiter.clone();
        opts
    }

    /// Galerinin klasörü: kaydın adı, daha önce kullanılan klasör ya da başlıktan yeni klasör.
    fn gallery_folder(&self, job: &Job, memory: &Memory, title: Option<&str>) -> (PathBuf, bool) {
        let known = |d: &Path| d.is_dir() && d == memory.dir;
        if let Some(n) = &job.name {
            let d = job.parent.join(n);
            // Klasör bu arada taşınmış ya da yeniden adlandırılmış olabilir.
            if known(&d) || (d.is_dir() && !memory.seen.is_empty() && !memory.dir.exists()) {
                return (d, true);
            }
            return (storage::free_name(&job.parent, n), false);
        }
        if known(&memory.dir) && memory.dir.parent() == Some(job.parent.as_path()) {
            return (memory.dir.clone(), true);
        }
        let title = title
            .and_then(folder_name)
            .unwrap_or_else(|| super::gallery::fallback_title(&job.url));
        let base = shorten_title_for_path(&title, &job.parent, "");
        (storage::free_name(&job.parent, &base), false)
    }

    async fn run_gallery_job(
        &self,
        job: &Job,
        cancel: Arc<AtomicBool>,
        send: &(dyn Fn(Progress) + Sync),
    ) -> Result<GalleryOutcome, DownloadError> {
        let bin = self
            .gallery_bin()
            .ok_or_else(|| DownloadError::Unreachable(Code::GalleryTool, NO_TOOL.into()))?;
        let key = memory_key(&job.url);
        let mut memory: Memory = self.store.setting(&key).ok().flatten().unwrap_or_default();
        send(progress(Stage::Preparing, 0, None, None, None));

        // Yeterince resim bulununca listeleme kesilir.
        let enough = Arc::new(AtomicBool::new(false));
        let (img_tx, mut found) = mpsc::unbounded_channel::<GalleryLine>();
        let lister = {
            let cmd = self.list_command(&bin, job);
            let (cancel, enough) = (cancel.clone(), enough.clone());
            tokio::task::spawn_blocking(move || {
                let _g = ToolUseGuard::acquire(ToolKind::GalleryDl);
                let stop = || cancel.load(Ordering::Relaxed) || enough.load(Ordering::Relaxed);
                run_tool(cmd, &stop, None, &mut |line| {
                    if let Some(l) = parse_line(line) {
                        let _ = img_tx.send(l);
                    }
                    true
                })
            })
        };

        let mut title: Option<String> = None;
        let mut folder: Option<PathBuf> = None;
        let mut seen: HashSet<String> = HashSet::new();
        // Aynı adlı iki resim aynı dosyaya yazılmasın; sıra her seferinde aynı olduğundan
        // sürdürülen resim de yarım dosyasını bulur.
        let mut names: HashSet<String> = HashSet::new();
        let mut keys: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<(GalleryImage, String, String)> = VecDeque::new();
        let mut running = FuturesUnordered::new();
        let mut live: HashMap<String, watch::Receiver<Progress>> = HashMap::new();
        let mut t = Tally::default();
        let mut listing = true;
        let mut fatal: Option<DownloadError> = None;
        let mut first_failure: Option<String> = None;
        let mut site_error: Option<(String, String)> = None;
        let mut saved = Instant::now();
        let mut pace = Pace::default();
        let mut tick = tokio::time::interval(TICK);

        loop {
            let halted = cancel.load(Ordering::Relaxed) || fatal.is_some();
            while !halted
                && running.len() < pace.parallel()
                && !pace.resting()
                && let (Some((img, name, id)), Some(dir)) = (queue.pop_front(), folder.as_deref())
            {
                let opts = self.image_options(job, &img, dir, &name);
                let (tx, rx) = watch::channel(Progress::default());
                live.insert(id.clone(), rx);
                let cancel = cancel.clone();
                running.push(async move {
                    let r = download::run(opts, Some(tx), cancel).await;
                    // Resimler küçük: Windows'ta beklenmeyen yazdırma arkadan yapılır.
                    if cfg!(windows)
                        && let Ok(o) = &r
                    {
                        let path = o.path.clone();
                        std::thread::spawn(move || crate::storage::flush(&path));
                    }
                    ((img, name, id), r)
                });
            }
            if running.is_empty() && (halted || (!listing && queue.is_empty())) {
                break;
            }
            tokio::select! {
                line = found.recv(), if listing && !halted => match line {
                    Some(GalleryLine::Title(s)) => title = title.or(Some(s)),
                    Some(GalleryLine::Error { kind, message }) => {
                        site_error = site_error.or(Some((kind, message)));
                    }
                    Some(GalleryLine::Image(img)) => {
                        if !is_gallery_file(&img.url) || enough.load(Ordering::Relaxed) {
                            continue;
                        }
                        let id = image_key(&img.url);
                        if !keys.insert(id.clone()) {
                            continue;
                        }
                        if folder.is_none() {
                            let (dir, known) = self.gallery_folder(job, &memory, title.as_deref());
                            fs::create_dir_all(&dir)?;
                            if known {
                                seen = memory.seen.iter().cloned().collect();
                                t.bytes = folder_size(&dir);
                            } else {
                                memory.seen.clear();
                            }
                            memory.dir = dir.clone();
                            self.remember(job, &key, &memory);
                            folder = Some(dir);
                        }
                        let mut name = img.filename.clone();
                        let mut n = 1;
                        while !names.insert(name.to_lowercase()) {
                            name = storage::numbered(&img.filename, n);
                            n += 1;
                        }
                        t.total += 1;
                        if job.spec.max_files.is_some_and(|m| t.total >= m) {
                            enough.store(true, Ordering::Relaxed);
                        }
                        if seen.contains(&id) {
                            t.skipped += 1;
                        } else {
                            queue.push_back((img, name, id));
                        }
                    }
                    None => listing = false,
                },
                Some(((img, name, id), r)) = running.next(), if !running.is_empty() => {
                    live.remove(&id);
                    match r {
                        Ok(o) => {
                            t.new_files += 1;
                            t.bytes += o.size;
                            pace.rests = 0;
                            memory.seen.push(id);
                            if saved.elapsed() >= SAVE_EVERY {
                                self.remember(job, &key, &memory);
                                saved = Instant::now();
                            }
                        }
                        Err(DownloadError::Paused) => {}
                        // Resim silinmiş: yeniden denemek sonucu değiştirmez.
                        Err(DownloadError::Status(404 | 410)) => t.gone += 1,
                        Err(DownloadError::RateLimited { wait, .. }) if pace.rest(wait) => {
                            queue.push_front((img, name, id));
                        }
                        Err(e @ (DownloadError::Io(_) | DownloadError::RateLimited { .. })) => {
                            fatal = fatal.or(Some(e));
                        }
                        Err(e) => {
                            t.failed += 1;
                            first_failure.get_or_insert_with(|| e.to_string());
                            if t.new_files == 0 && t.failed >= GIVE_UP_AFTER {
                                fatal = fatal.or(Some(e));
                            }
                        }
                    }
                }
                _ = tick.tick() => {
                    let (now, conns) = live.values().fold((0, 0), |(b, c), rx| {
                        let p = rx.borrow();
                        (b + p.downloaded, c + p.connections)
                    });
                    let name = folder.as_deref().and_then(file_name);
                    let mut p = if folder.is_none() {
                        progress(Stage::Preparing, 0, None, None, None)
                    } else {
                        let done = t.bytes + now;
                        let stage = if running.is_empty() && pace.resting() {
                            Stage::Waiting
                        } else {
                            Stage::Downloading
                        };
                        progress(stage, done, t.estimate(listing, done), name, Some((t.done(), t.total)))
                    };
                    p.bytes_per_sec = t.speed(p.downloaded);
                    p.connections = conns;
                    send(p);
                }
            }
        }
        // İş bitti ya da durdu: listeleme sürüyorsa kapanır.
        enough.store(true, Ordering::Relaxed);
        let listed = lister
            .await
            .map_err(|e| DownloadError::Io(std::io::Error::other(e.to_string())))?;
        if folder.is_some() {
            self.remember(job, &key, &memory);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Paused);
        }
        if let Some(e) = fatal {
            return Err(e);
        }
        let complete = job.spec.max_files.is_some_and(|m| t.total >= m);
        match listed {
            // Yeterince resim bulunduğu için listeleme bizim isteğimizle kesildi.
            Err(DownloadError::Paused) => {}
            // Ortak süreç yürütücüsü yt-dlp'den söz eder.
            Err(DownloadError::Unreachable(Code::VideoTool, _)) => {
                return Err(DownloadError::Unreachable(
                    Code::GalleryTool,
                    "gallery-dl çalıştırılamadı.".into(),
                ));
            }
            Err(e) if !complete => return Err(e),
            Ok(r) if !complete && (t.total == 0 || (!r.ok && site_error.is_none())) => {
                let (kind, message) =
                    site_error.unwrap_or_else(|| (String::new(), last_error(&r.stderr)));
                return Err(classify(&kind, &real_cause(&kind, message, &r.stderr)));
            }
            r => {
                // Bir albüm silinmişse kalanlar tamdır; başka hatada liste yarım kalmıştır.
                if let Some((kind, message)) = site_error
                    && !complete
                    && kind != "NotFoundError"
                {
                    let stderr = r.map(|r| r.stderr).unwrap_or_default();
                    return Err(classify(&kind, &real_cause(&kind, message, &stderr)));
                }
            }
        }
        if t.failed > 0 {
            return Err(DownloadError::Unreachable(
                Code::GalleryPartial,
                format!(
                    "{} resimden {} tanesi alınamadı: {}",
                    t.total,
                    t.failed,
                    first_failure.unwrap_or_default()
                ),
            ));
        }
        let Some(dir) = folder else {
            return Err(classify("", ""));
        };
        let size = folder_size(&dir);
        send(progress(
            Stage::Downloading,
            size,
            Some(size),
            file_name(&dir),
            Some((t.total, t.total)),
        ));
        Ok(GalleryOutcome {
            dir,
            new_files: t.new_files,
            skipped: t.skipped,
            gone: t.gone,
            size,
        })
    }

    /// Gizli pencereden gelen galerinin izi diske yazılmaz (B16).
    fn remember(&self, job: &Job, key: &str, memory: &Memory) {
        if !job.settings.private {
            let _ = self.store.set_setting(key, memory);
        }
    }
}

/// Sitenin kaldırdığı hız: "çok sık istiyorsun" yanıtından sonra beklenir ve tek tek sürülür.
#[derive(Default)]
struct Pace {
    until: Option<Instant>,
    slow: bool,
    /// Arada resim inmeden kaç kez beklendi.
    rests: u32,
}

impl Pace {
    fn parallel(&self) -> usize {
        if self.slow { 1 } else { GALLERY_CONCURRENCY }
    }

    fn resting(&self) -> bool {
        self.until.is_some_and(|t| Instant::now() < t)
    }

    /// Beklemeye alır; `false`: artık beklemeye değmez.
    fn rest(&mut self, wait: Option<Duration>) -> bool {
        // Aynı anda inen resimlerin hepsi reddedilir; tek bekleme sayılır.
        let again = self.resting();
        if !again {
            self.rests += 1;
        }
        let wait = wait.unwrap_or(REST * (1 << self.rests.min(5).saturating_sub(1)));
        if wait > MAX_REST || self.rests > MAX_RESTS {
            return false;
        }
        self.slow = true;
        let until = Instant::now() + wait.max(Duration::from_secs(1));
        self.until = Some(self.until.map_or(until, |t| t.max(until)));
        true
    }
}

#[derive(Default)]
struct Tally {
    total: usize,
    new_files: usize,
    skipped: usize,
    gone: usize,
    failed: usize,
    /// Klasördeki bitmiş dosyaların boyutu.
    bytes: u64,
    last: Option<(Instant, u64)>,
    bps: f64,
}

impl Tally {
    fn done(&self) -> usize {
        self.new_files + self.skipped + self.gone + self.failed
    }

    /// Resimlerin boyutu önceden bilinmez; inenlerin ortalamasından tahmin edilir. Liste
    /// tamamlanmadan ya da birkaç resim inmeden tahmin yoktur.
    fn estimate(&self, listing: bool, now: u64) -> Option<u64> {
        let have = self.new_files + self.skipped;
        if listing || have < 3 {
            return None;
        }
        let all = self.total.saturating_sub(self.gone + self.failed);
        Some((self.bytes as f64 / have as f64 * all as f64).max(now as f64) as u64)
    }

    fn speed(&mut self, bytes: u64) -> f64 {
        let now = Instant::now();
        if let Some((at, before)) = self.last {
            let secs = now.duration_since(at).as_secs_f64();
            if secs > 0.0 {
                let inst = bytes.saturating_sub(before) as f64 / secs;
                self.bps += (inst - self.bps) * 0.25;
            }
        }
        self.last = Some((now, bytes));
        self.bps
    }
}

fn file_name(p: &Path) -> Option<String> {
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Başlıktan klasör adı. "A / B" yalnızca "B" olmasın diye eğik çizgi tireye döner.
fn folder_name(title: &str) -> Option<String> {
    crate::name::sanitize(&title.replace(['/', '\\'], "-").replace(": ", " - "))
}

fn progress(
    s: Stage,
    downloaded: u64,
    total: Option<u64>,
    name: Option<String>,
    items: Option<(usize, usize)>,
) -> Progress {
    Progress {
        downloaded,
        total,
        name,
        detail: Some(LiveDetail {
            resumable: true,
            protocol: "gallery-dl".into(),
            stage: Some(s),
            items,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// gallery-dl hatayı "[bölüm][error] ..." satırıyla yazar.
fn last_error(stderr: &str) -> String {
    let lines = || stderr.lines().rev().filter(|l| !l.trim().is_empty());
    lines()
        .find(|l| l.contains("[error]"))
        .or_else(|| lines().next())
        .map(|l| l.rsplit_once("[error]").map_or(l, |x| x.1).trim())
        .unwrap_or("")
        .to_string()
}

/// Ağ hatasından sonra gallery-dl bazen kendi içinde de çöker ("'NoneType' object has no
/// attribute …"); o ileti bir şey anlatmaz, asıl neden önceki uyarı satırındadır.
fn real_cause(kind: &str, message: String, stderr: &str) -> String {
    let internal = matches!(
        kind,
        "AttributeError" | "TypeError" | "KeyError" | "IndexError" | "ValueError"
    );
    stderr
        .lines()
        .filter(|_| internal)
        .filter_map(|l| l.split_once("[warning]"))
        .map(|(_, l)| l.trim())
        .find(|l| {
            ["SSLError", "Timeout", "ConnectionError"]
                .iter()
                .any(|x| l.contains(x))
        })
        .map_or(message, String::from)
}

/// gallery-dl'in hata türünü ve iletisini koda çevirir. Ham ileti "Ayrıntı" için sonda kalır.
pub fn classify(kind: &str, message: &str) -> DownloadError {
    let low = message.to_ascii_lowercase();
    let has = |xs: &[&str]| xs.iter().any(|x| low.contains(x));
    let (code, why) = if matches!(
        kind,
        "AuthRequired" | "AuthenticationError" | "AuthorizationError" | "LoginRequired"
    ) || has(&[
        "login",
        "credentials",
        "authenticated cookies",
        "age-restricted",
    ]) {
        (Code::GalleryLogin, "Site oturum açmanızı istiyor.")
    } else if has(&["unsupported url"]) {
        (
            Code::GalleryEmpty,
            "Bu site ya da sayfa türü desteklenmiyor.",
        )
    } else if kind == "NotFoundError" || (kind.is_empty() && message.is_empty()) {
        (Code::GalleryEmpty, "Bu adreste resim bulunamadı.")
    } else if has(&[
        "name resolution",
        "nodename nor servname",
        "failed to resolve",
    ]) {
        (Code::Dns, "Site adı bulunamadı.")
    } else if has(&["certificate_verify_failed", "certificate verify failed"]) {
        (Code::Cert, "Sitenin kimliği doğrulanamadı.")
    } else if has(&["timed out", "timeouterror"]) {
        (Code::Timeout, "Site yanıt vermedi.")
    } else {
        (Code::GalleryFailed, "Site resimleri vermedi.")
    };
    let raw: String = message.trim().chars().take(300).collect();
    let text = if raw.is_empty() {
        why.to_string()
    } else {
        format!("{why} ({raw})")
    };
    DownloadError::Unreachable(code, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_key_ignores_rotating_signature_but_keeps_ids_in_query() {
        assert_eq!(
            image_key("https://c.test/a/b.jpg?sig=1&exp=2#x"),
            "https://c.test/a/b.jpg"
        );
        assert_ne!(
            image_key("https://c.test/indir?id=1"),
            image_key("https://c.test/indir?id=2")
        );
    }

    #[test]
    fn errors_become_plain_reasons() {
        let code = |k: &str, m: &str| classify(k, m).code();
        assert_eq!(
            code("AuthRequired", "'api-key' required"),
            Code::GalleryLogin
        );
        assert_eq!(code("HttpError", "login required"), Code::GalleryLogin);
        assert_eq!(code("NotFoundError", "album"), Code::GalleryEmpty);
        assert_eq!(
            code("", "Unsupported URL 'https://x.test'"),
            Code::GalleryEmpty
        );
        assert_eq!(code("HttpError", "'403 Forbidden'"), Code::GalleryFailed);
        assert_eq!(
            code(
                "HttpError",
                "ConnectTimeoutError: Connection to x.test timed out."
            ),
            Code::Timeout
        );
        let e = "[pixiv][warning] No 'PHPSESSID' cookie set.\n\
                 [pixiv][warning]  SSLError: CERTIFICATE_VERIFY_FAILED] certificate verify failed\n\
                 [pixiv][warning] JSONDecodeError: Expecting value\n";
        let m = real_cause("AttributeError", "'NoneType' object".into(), e);
        assert_eq!(code("AttributeError", &m), Code::Cert);
        assert_eq!(real_cause("HttpError", "403".into(), e), "403");
        assert_eq!(code("", ""), Code::GalleryEmpty);
        assert_eq!(
            last_error("[gallery-dl][info] a\n[gallery-dl][error] Unsupported URL 'x'\n"),
            "Unsupported URL 'x'"
        );
    }

    #[test]
    fn folder_name_keeps_the_whole_title() {
        assert_eq!(
            folder_name("Kış / Yaz: 2026").as_deref(),
            Some("Kış - Yaz - 2026")
        );
        assert_eq!(folder_name("..").as_deref(), None);
    }

    #[test]
    fn size_estimate_waits_for_the_full_list() {
        let t = Tally {
            total: 10,
            new_files: 4,
            bytes: 400,
            ..Default::default()
        };
        assert_eq!(t.estimate(true, 400), None);
        assert_eq!(t.estimate(false, 400), Some(1000));
    }
}
