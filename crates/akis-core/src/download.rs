//! Tek bir indirmenin yürütülmesi: yoklama, çok bağlantılı aralık indirme, devam, doğrulama, yayımlama.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::name;
use crate::net::Network;
use crate::planner::{Assignment, PlanConfig, Planner, SegId};
use crate::storage::{self, PartFile};

/// MDM ile eşdeğer üst sınırlar (PARITY C06).
pub const DEFAULT_CONNECTIONS: usize = 8;
pub const MAX_CONNECTIONS: usize = 32;
pub const MAX_CONNECTIONS_UNLOCKED: usize = 128;

/// Swift 0.7.0'daki geri çekilme aralıkları.
const BACKOFF: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];
/// Sunucu bundan uzun beklemek isterse otomatik deneme durur.
const MAX_SERVER_WAIT: Duration = Duration::from_secs(300);
/// Boştaki bağlantının bölünecek iş için yeniden bakma aralığı.
const IDLE_POLL: Duration = Duration::from_millis(150);
/// Hız ölçümü için en kısa süre.
const RATE_WINDOW: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub url: String,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub connections: usize,
    pub allow_more_connections: bool,
    pub expected_sha256: Option<String>,
    /// Şifresiz HTTP ve HTTPS → HTTP yönlendirme (ürün kararı: varsayılan kapalı).
    pub allow_insecure_http: bool,
    pub headers: Vec<(String, String)>,
    pub plan: PlanConfig,
    /// Proxy, DNS ve bağdaştırıcı ayarları (paylaşılan çözümleyiciyle).
    pub network: Network,
}

impl DownloadOptions {
    pub fn new(url: impl Into<String>, dir: impl Into<PathBuf>) -> Self {
        Self {
            url: url.into(),
            dir: dir.into(),
            name: None,
            connections: DEFAULT_CONNECTIONS,
            allow_more_connections: false,
            expected_sha256: None,
            allow_insecure_http: false,
            headers: Vec::new(),
            network: Network::default(),
            plan: PlanConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub bytes_per_sec: f64,
    pub connections: usize,
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    /// Ağdan alınan toplam bayt (fazla indirme ölçümü için).
    pub received: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("adres geçersiz: {0}")]
    BadUrl(String),
    #[error("şifresiz bağlantı kapalı; Ayarlar'dan açılabilir")]
    InsecureRefused,
    #[error("sunucu yanıtı: HTTP {0}")]
    Status(u16),
    #[error("sunucu aralık isteğini yanlış yanıtladı")]
    BadRange,
    #[error("dosya sunucuda değişti; baştan indirilmeli")]
    Changed,
    #[error("SHA-256 uyuşmuyor: beklenen {expected}, gelen {actual}")]
    Checksum { expected: String, actual: String },
    /// Proxy, DNS, sertifika veya bağdaştırıcı: yeniden denenmez.
    #[error("{0}")]
    Unreachable(String),
    #[error("duraklatıldı")]
    Paused,
    #[error("ağ hatası: {0}")]
    Network(String),
    #[error("disk hatası: {0}")]
    Io(#[from] std::io::Error),
}

impl From<reqwest::Error> for DownloadError {
    fn from(e: reqwest::Error) -> Self {
        let (msg, kind) = classify(&e);
        match kind {
            // Ayar veya güven sorunu: yeniden denemek aynı sonucu verir, kullanıcı hemen görsün.
            Kind::Permanent => DownloadError::Unreachable(msg),
            Kind::Transient => DownloadError::Network(msg),
        }
    }
}

enum Kind {
    Transient,
    Permanent,
}

/// reqwest hatasını kullanıcının anlayacağı metne çevirir (MDM D05).
pub fn explain(e: &reqwest::Error) -> String {
    classify(e).0
}

fn classify(e: &reqwest::Error) -> (String, Kind) {
    let mut chain = Vec::new();
    let mut cur: Option<&dyn std::error::Error> = Some(e);
    while let Some(c) = cur {
        chain.push(c.to_string());
        cur = c.source();
    }
    let all = chain.join(": ").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| all.contains(w));
    let detail = chain.last().cloned().unwrap_or_else(|| e.to_string());
    let with = |hint: &str, kind| (format!("{hint} ({detail})"), kind);
    use Kind::{Permanent, Transient};

    if has(&["certificate", "unknownissuer"]) {
        with(
            "Sunucunun sertifikası doğrulanamadı. Saat yanlışsa düzeltin; kurum ağındaysanız kurumun kök sertifikasının sisteme yüklü olduğundan emin olun.",
            Permanent,
        )
    } else if has(&["proxy", "socks"]) {
        with(
            "Proxy'ye bağlanılamadı veya proxy isteği reddetti. Ağ ayarlarındaki proxy adresini ve \"Test\" sonucunu kontrol edin.",
            Permanent,
        )
    } else if has(&[
        "device not configured",
        "no such device",
        "os error 6)",
        "os error 19)",
    ]) {
        with(
            "Seçili ağ bağdaştırıcısı yok veya kapalı. Bağdaştırıcıya bağlama açık olduğu için trafik başka yoldan gönderilmedi.",
            Permanent,
        )
    } else if has(&["temporary failure", "try again", "server misbehaving"])
        && has(&["dns", "resolve", "lookup", "name"])
    {
        with(
            "Ad şu an çözümlenemiyor (DNS geçici olarak yanıt vermiyor).",
            Transient,
        )
    } else if has(&[
        "dns",
        "failed to lookup",
        "no record",
        "nodename nor servname",
        "name or service not known",
        "no such host",
    ]) {
        with(
            "Ad çözümlenemedi (DNS). Bağlantıyı ve Ağ ayarlarındaki DNS seçimini kontrol edin.",
            Permanent,
        )
    } else if e.is_timeout() || has(&["timed out"]) {
        with("Sunucu zamanında yanıt vermedi.", Transient)
    } else if has(&["connection refused"]) {
        with("Sunucu bağlantıyı reddetti.", Transient)
    } else if has(&[
        "network is unreachable",
        "no route to host",
        "network is down",
    ]) {
        with(
            "Ağa ulaşılamıyor; bağlantı geri gelince yeniden denenecek.",
            Transient,
        )
    } else {
        (detail, Transient)
    }
}

/// Devam bilgisi: `<ad>.akis.part.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct ResumeState {
    url: String,
    size: u64,
    etag: Option<String>,
    last_modified: Option<String>,
    done: Vec<(u64, u64)>,
}

struct Probe {
    url: reqwest::Url,
    size: Option<u64>,
    ranges: bool,
    etag: Option<String>,
    last_modified: Option<String>,
    name: Option<String>,
    /// Sunucu aralığı yok sayıp 200 ile tüm dosyayı göndermeye başladıysa o yanıt;
    /// ikinci istek açmak yerine buradan okunur.
    full_body: Option<reqwest::Response>,
}

/// Bir indirmeyi baştan sona yürütür. `cancel` true olunca duraklatır ve devam bilgisini yazar.
pub async fn run(
    opts: DownloadOptions,
    progress: Option<watch::Sender<Progress>>,
    cancel: Arc<AtomicBool>,
) -> Result<Outcome, DownloadError> {
    let url = reqwest::Url::parse(&opts.url).map_err(|e| DownloadError::BadUrl(e.to_string()))?;
    match url.scheme() {
        "https" => {}
        "http" if opts.allow_insecure_http => {}
        "http" => return Err(DownloadError::InsecureRefused),
        s => return Err(DownloadError::BadUrl(format!("desteklenmeyen şema: {s}"))),
    }
    let http = opts
        .network
        .client(opts.allow_insecure_http)
        .map_err(|e| DownloadError::Network(e.to_string()))?;
    let mut probe = with_retry(&cancel, || probe(&http, &url, &opts.headers)).await?;
    let file_name = opts
        .name
        .as_deref()
        .and_then(name::sanitize)
        .or(probe.name.clone())
        .or_else(|| name::from_url(&probe.url))
        .unwrap_or_else(|| "indirme".into());
    std::fs::create_dir_all(&opts.dir)?;
    let part = Arc::new(PartFile::open(&opts.dir, &file_name, probe.size)?);
    let state_path = part.path().with_extension("part.json");
    let received = Arc::new(AtomicU64::new(0));
    let max = if opts.allow_more_connections {
        MAX_CONNECTIONS_UNLOCKED
    } else {
        MAX_CONNECTIONS
    };
    let conns = opts.connections.clamp(1, max);

    let report = |p: Progress| {
        if let Some(tx) = &progress {
            let _ = tx.send(p);
        }
    };
    // Ad ve boyut hemen bildirilir: yönetici yarım dosyayı bulabilsin (ilk rapor 250 ms sonra).
    report(Progress {
        downloaded: 0,
        total: probe.size,
        bytes_per_sec: 0.0,
        connections: 0,
        name: Some(file_name.clone()),
    });

    let size = match (probe.size, probe.ranges) {
        (Some(size), true) => {
            let done = load_resume(&state_path, &probe, size);
            if done.is_empty() {
                part.set_len(size)?;
            }
            let planner = Arc::new(Mutex::new(Planner::new(size, opts.plan, &done)));
            let ctx = Ctx {
                http: http.clone(),
                allow_insecure_http: opts.allow_insecure_http,
                network: opts.network.clone(),
                url: probe.url.clone(),
                headers: opts.headers.clone(),
                if_range: probe
                    .etag
                    .clone()
                    .filter(|e| !e.starts_with("W/"))
                    .or(probe.last_modified.clone()),
                planner: planner.clone(),
                part: part.clone(),
                received: received.clone(),
                rates: Arc::new(Mutex::new(HashMap::new())),
                cancel: cancel.clone(),
            };
            let reporter = {
                let (planner, received, name) =
                    (planner.clone(), received.clone(), file_name.clone());
                let tx = progress.clone();
                let state = (
                    state_path.clone(),
                    probe.url.to_string(),
                    probe.etag.clone(),
                    probe.last_modified.clone(),
                );
                tokio::spawn(async move {
                    let mut last = (Instant::now(), received.load(Ordering::Relaxed));
                    let mut tick = 0u32;
                    loop {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let (done, active, ranges) = {
                            let p = planner.lock().unwrap();
                            (p.done_bytes(), p.active_segments(), p.done_ranges())
                        };
                        let now = (Instant::now(), received.load(Ordering::Relaxed));
                        let bps = (now.1 - last.1) as f64
                            / now.0.duration_since(last.0).as_secs_f64().max(1e-3);
                        last = now;
                        if let Some(tx) = &tx {
                            let _ = tx.send(Progress {
                                downloaded: done,
                                total: Some(size),
                                bytes_per_sec: bps,
                                connections: active,
                                name: Some(name.clone()),
                            });
                        }
                        tick += 1;
                        if tick.is_multiple_of(8) {
                            save_resume(
                                &state.0,
                                &ResumeState {
                                    url: state.1.clone(),
                                    size,
                                    etag: state.2.clone(),
                                    last_modified: state.3.clone(),
                                    done: ranges,
                                },
                            );
                        }
                    }
                })
            };
            let result = drive(&ctx, conns).await;
            reporter.abort();
            let done_ranges = planner.lock().unwrap().done_ranges();
            let rs = ResumeState {
                url: probe.url.to_string(),
                size,
                etag: probe.etag.clone(),
                last_modified: probe.last_modified.clone(),
                done: done_ranges,
            };
            if let Err(e) = result {
                save_resume(&state_path, &rs);
                return Err(e);
            }
            size
        }
        _ => {
            single_stream(
                &http,
                &mut probe,
                &opts.headers,
                &part,
                &received,
                &cancel,
                &report,
            )
            .await?
        }
    };

    part.sync()?;
    let sha = storage::sha256_file(part.path())?;
    if let Some(expected) = &opts.expected_sha256
        && !expected.eq_ignore_ascii_case(&sha)
    {
        return Err(DownloadError::Checksum {
            expected: expected.clone(),
            actual: sha,
        });
    }
    let path = storage::publish(part.path(), &opts.dir, &file_name, Some(probe.url.as_str()))?;
    let _ = std::fs::remove_file(&state_path);
    report(Progress {
        downloaded: size,
        total: Some(size),
        bytes_per_sec: 0.0,
        connections: 0,
        name: Some(file_name),
    });
    Ok(Outcome {
        path,
        size,
        sha256: sha,
        received: received.load(Ordering::Relaxed),
    })
}

fn load_resume(path: &Path, probe: &Probe, size: u64) -> Vec<(u64, u64)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(s) = serde_json::from_str::<ResumeState>(&text) else {
        return Vec::new();
    };
    let same = s.size == size
        && match (&s.etag, &probe.etag) {
            (Some(a), Some(b)) => a == b && !a.starts_with("W/"),
            (None, None) => s.last_modified.is_some() && s.last_modified == probe.last_modified,
            _ => false,
        };
    if same { s.done } else { Vec::new() }
}

fn save_resume(path: &Path, s: &ResumeState) {
    if let Ok(text) = serde_json::to_vec(s) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

fn apply_headers(
    mut rb: reqwest::RequestBuilder,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    for (k, v) in headers {
        rb = rb.header(k, v);
    }
    rb
}

async fn probe(
    http: &reqwest::Client,
    url: &reqwest::Url,
    headers: &[(String, String)],
) -> Result<Probe, DownloadError> {
    let resp = apply_headers(http.get(url.clone()), headers)
        .header(header::RANGE, "bytes=0-0")
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(DownloadError::Status(status.as_u16()));
    }
    let h = resp.headers();
    let text = |k: header::HeaderName| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
    let total_from_range = text(header::CONTENT_RANGE)
        .and_then(|v| v.rsplit('/').next().and_then(|t| t.parse::<u64>().ok()));
    let (size, ranges) = if status == StatusCode::PARTIAL_CONTENT {
        (total_from_range, total_from_range.is_some())
    } else {
        (resp.content_length(), false)
    };
    let (etag, last_modified) = (text(header::ETAG), text(header::LAST_MODIFIED));
    let name = text(header::CONTENT_DISPOSITION).and_then(|v| name::from_content_disposition(&v));
    Ok(Probe {
        url: resp.url().clone(),
        size,
        ranges,
        etag,
        last_modified,
        name,
        full_body: (status == StatusCode::OK).then_some(resp),
    })
}

/// Geçici hatalarda 2 / 8 / 30 sn bekleyerek yeniden dener.
async fn with_retry<T, F, Fut>(cancel: &AtomicBool, mut f: F) -> Result<T, DownloadError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, DownloadError>>,
{
    let mut attempt = 0;
    loop {
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) if attempt < BACKOFF.len() && is_transient(&e) => {
                tokio::time::sleep(BACKOFF[attempt]).await;
                attempt += 1;
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused);
                }
            }
            Err(e) => return Err(e),
        }
    }
}

fn is_transient(e: &DownloadError) -> bool {
    matches!(e, DownloadError::Network(_))
        || matches!(e, DownloadError::Status(s) if [408, 425, 429, 500, 502, 503, 504].contains(s))
}

fn retry_after(resp: &reqwest::Response) -> Option<Duration> {
    resp.headers()
        .get(header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

#[derive(Clone)]
struct Ctx {
    http: reqwest::Client,
    allow_insecure_http: bool,
    network: Network,
    url: reqwest::Url,
    headers: Vec<(String, String)>,
    if_range: Option<String>,
    planner: Arc<Mutex<Planner>>,
    part: Arc<PartFile>,
    received: Arc<AtomicU64>,
    rates: Arc<Mutex<HashMap<SegId, f64>>>,
    cancel: Arc<AtomicBool>,
}

/// Bağlantı görevlerini çalıştırır; hepsi bitince dosya tamamlanmadıysa yeniden dener.
async fn drive(ctx: &Ctx, conns: usize) -> Result<(), DownloadError> {
    let mut rounds = 0usize;
    loop {
        let initial = ctx.planner.lock().unwrap().initial(conns);
        let mut tasks = Vec::new();
        for (i, first) in (0..conns).map(|i| (i, initial.get(i).copied())) {
            let mut ctx = ctx.clone();
            // Her işçinin kendi istemcisi = kendi TCP bağlantısı. Ortak istemcide HTTP/2 tüm
            // aralıkları tek bağlantıda çoklar; akış başına hız sınırı olan sunucularda kazanç kalmaz.
            if i > 0 {
                // Ayarlar başta denetlendi; burada kurulamazsa ortak istemciyle devam edilir.
                if let Ok(c) = ctx.network.client(ctx.allow_insecure_http) {
                    ctx.http = c;
                }
            }
            tasks.push(tokio::spawn(async move {
                // Bağlantılar biraz aralıklı açılır; sunucuyu bir anda yüklememek için.
                tokio::time::sleep(Duration::from_millis(30 * i as u64)).await;
                worker(ctx, first).await
            }));
        }
        let mut first_error = None;
        for t in tasks {
            if let Ok(Err(e)) = t.await {
                first_error.get_or_insert(e);
            }
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Paused);
        }
        if ctx.planner.lock().unwrap().is_complete() {
            return Ok(());
        }
        match first_error {
            Some(e) if !is_transient(&e) => return Err(e),
            Some(e) if rounds >= BACKOFF.len() => return Err(e),
            _ => {}
        }
        if rounds >= 8 {
            return Err(DownloadError::Network("indirme ilerlemiyor".into()));
        }
        tokio::time::sleep(BACKOFF[rounds.min(BACKOFF.len() - 1)]).await;
        rounds += 1;
    }
}

async fn worker(ctx: Ctx, mut next: Option<Assignment>) -> Result<(), DownloadError> {
    let mut failures = 0usize;
    loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let asg = match next.take() {
            Some(a) => a,
            None => {
                let rates = ctx.rates.lock().unwrap().clone();
                let (asg, waiting) = {
                    let mut p = ctx.planner.lock().unwrap();
                    let a = p.next(|id| rates.get(&id).copied().unwrap_or(0.0));
                    (a, !p.is_complete() && p.active_segments() > 0)
                };
                match asg {
                    Some(a) => a,
                    // Bölünecek iş henüz yok ama segmentler sürüyor: hızlar ölçülünce tekrar bak.
                    None if waiting => {
                        tokio::time::sleep(IDLE_POLL).await;
                        continue;
                    }
                    None => return Ok(()),
                }
            }
        };
        match fetch(&ctx, asg).await {
            Ok(()) => failures = 0,
            Err((e, wait)) => {
                ctx.planner.lock().unwrap().abort(asg.seg);
                ctx.rates.lock().unwrap().remove(&asg.seg);
                if !is_transient(&e) || failures >= BACKOFF.len() {
                    return Err(e);
                }
                let wait = wait.unwrap_or(BACKOFF[failures]);
                if wait > MAX_SERVER_WAIT {
                    return Err(e);
                }
                failures += 1;
                tokio::time::sleep(wait).await;
            }
        }
    }
}

type FetchError = (DownloadError, Option<Duration>);

async fn fetch(ctx: &Ctx, asg: Assignment) -> Result<(), FetchError> {
    let mut rb = apply_headers(ctx.http.get(ctx.url.clone()), &ctx.headers).header(
        header::RANGE,
        format!("bytes={}-{}", asg.start, asg.end - 1),
    );
    if let Some(v) = &ctx.if_range {
        rb = rb.header(header::IF_RANGE, v);
    }
    let resp = rb.send().await.map_err(|e| (e.into(), None))?;
    let status = resp.status();
    if status == StatusCode::OK {
        // If-Range uyuşmadı veya sunucu aralığı yok saydı: dosya değişmiş olabilir.
        return Err((DownloadError::Changed, None));
    }
    if status != StatusCode::PARTIAL_CONTENT {
        let wait = retry_after(&resp);
        return Err((DownloadError::Status(status.as_u16()), wait));
    }
    let starts_right = resp
        .headers()
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes "))
        .and_then(|v| v.split('-').next())
        .and_then(|v| v.parse::<u64>().ok())
        == Some(asg.start);
    if !starts_right {
        return Err((DownloadError::BadRange, None));
    }

    let mut first_byte: Option<(Instant, u64)> = None;
    let mut got = 0u64;
    let mut longest_gap = Duration::ZERO;
    let mut last = Instant::now();
    let mut stream = resp.bytes_stream();
    loop {
        let stall = if got == 0 {
            Duration::from_secs(30)
        } else {
            (longest_gap * 4)
                .max(Duration::from_secs(2))
                .min(Duration::from_secs(60))
        };
        let item = match tokio::time::timeout(stall, stream.next()).await {
            Ok(i) => i,
            Err(_) => {
                return Err((
                    DownloadError::Network("bağlantı takıldı".into()),
                    Some(Duration::ZERO),
                ));
            }
        };
        let Some(chunk) = item else {
            // Sunucu beklenenden az gönderdi.
            ctx.planner.lock().unwrap().short(asg.seg);
            return Ok(());
        };
        let chunk = chunk.map_err(|e| (e.into(), None))?;
        if got > 0 {
            longest_gap = longest_gap.max(last.elapsed());
        }
        last = Instant::now();
        ctx.received
            .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        got += chunk.len() as u64;
        let acc = ctx
            .planner
            .lock()
            .unwrap()
            .accept(asg.seg, chunk.len() as u64);
        if acc.len > 0 {
            ctx.part
                .write_at(&chunk[..acc.len as usize], acc.offset)
                .map_err(|e| (e.into(), None))?;
        }
        // Hız ilk bayttan itibaren ve en az RATE_WINDOW sonra bildirilir; ilk yanıt gecikmesi
        // hızı düşük gösterip gereksiz bölmeye yol açmasın.
        let (t0, base) = *first_byte.get_or_insert((Instant::now(), got));
        let span = t0.elapsed();
        if span >= RATE_WINDOW {
            ctx.rates
                .lock()
                .unwrap()
                .insert(asg.seg, (got - base) as f64 / span.as_secs_f64());
        }
        if acc.stop {
            ctx.rates.lock().unwrap().remove(&asg.seg);
            return Ok(());
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            return Err((DownloadError::Paused, None));
        }
    }
}

/// Aralık desteklemeyen veya boyutu bilinmeyen sunucular: tek akış, baştan sona.
async fn single_stream(
    http: &reqwest::Client,
    probe: &mut Probe,
    headers: &[(String, String)],
    part: &PartFile,
    received: &AtomicU64,
    cancel: &AtomicBool,
    report: &impl Fn(Progress),
) -> Result<u64, DownloadError> {
    let resp = match probe.full_body.take() {
        Some(r) => r,
        None => {
            apply_headers(http.get(probe.url.clone()), headers)
                .send()
                .await?
        }
    };
    if !resp.status().is_success() {
        return Err(DownloadError::Status(resp.status().as_u16()));
    }
    part.set_len(0)?;
    let mut offset = 0u64;
    let started = Instant::now();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .map_err(|_| DownloadError::Network("bağlantı takıldı".into()))?
    {
        let chunk = chunk?;
        part.write_at(&chunk, offset)?;
        offset += chunk.len() as u64;
        received.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        report(Progress {
            downloaded: offset,
            total: probe.size,
            bytes_per_sec: offset as f64 / started.elapsed().as_secs_f64().max(1e-3),
            connections: 1,
            name: None,
        });
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Paused);
        }
    }
    if let Some(size) = probe.size
        && offset != size
    {
        return Err(DownloadError::Network(format!(
            "{offset} / {size} bayt alındı"
        )));
    }
    Ok(offset)
}
