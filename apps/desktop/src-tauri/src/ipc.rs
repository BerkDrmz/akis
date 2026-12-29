//! Güvenli yerel IPC sunucusu (M3, §10): tarayıcı uzantısının native host köprüsüyle konuşur.
//!
//! - macOS ve Linux: `0700` klasörde `0600` izinli Unix soketi + eş UID doğrulaması
//!   (`getpeereid` / `SO_PEERCRED`). Token dosyası yoktur (§10).
//! - Windows: yalnızca mevcut kullanıcıya erişilebilir named pipe.
//! - Çerçeve biçimi: 4 bayt little-endian uzunluk + UTF-8 JSON (en çok 1,5 MiB).

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akis_core::manager::adopt::Adopt;
use akis_core::manager::hold::HOLD_LIMIT;
use akis_core::manager::tools::ToolKind;
use akis_core::manager::video::{AudioOutputFormat, VideoDownloadRequest, VideoFormat, VideoInfo};
use akis_core::rules::RuleProxy;
use akis_core::{
    AddRequest, DownloadId, DownloadSettings, DuplicatePolicy, ManagerError, Record, Status,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter as _, Manager as _};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::Mgr;
use crate::browsers::{BrowserConfig, BrowserState, VideoBtnSize};

pub const PROTOCOL_VERSION: u32 = 1;
/// Tek IPC çerçevesinin üst sınırı (1,5 MiB — 1 MiB parçalı toplu listeler için yeterli, L08).
pub const MAX_FRAME: usize = 1_500_000;
/// Tarayıcıdan arayüze iş geldi; arayüz `browser_inbox_take` ile alır.
const INBOX_EVENT: &str = "akis://browser-inbox";

/// Uzantının pencerede açılmasını istediği işler. Akış o anda yeni açılıyorsa olay kaybolurdu;
/// kutuda bekler, pencere hazır olunca alır.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InboxItem {
    Batch { urls: Vec<String> },
    Video { url: String },
}

static INBOX: Mutex<Vec<InboxItem>> = Mutex::new(Vec::new());

fn find(mgr: &Mgr, id: DownloadId) -> Result<Record, String> {
    let all = mgr.list().map_err(|e| e.to_string())?;
    all.into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "indirme bulunamadı".to_string())
}

/// Tarayıcının kendi kopyasını bırakmadan denettiği indirmeler: başlangıç ve beklenen boy.
static TRIALS: Mutex<BTreeMap<DownloadId, (Instant, u64, Duration)>> = Mutex::new(BTreeMap::new());
/// `background.js` `reallyStarted` ~6 sn bakar; sonrası olağan bir indirmedir.
const TRIAL: Duration = Duration::from_secs(8);

/// `download_state` yanıtının en uzun bekletilmesi.
const MAX_STATE_WAIT: Duration = Duration::from_secs(1);

fn begin_trial(id: DownloadId, size: u64, limit: Duration) {
    let mut t = TRIALS.lock().unwrap();
    t.retain(|_, (at, _, limit)| at.elapsed() < *limit);
    t.insert(id, (Instant::now(), size, limit));
}

/// Site dosyayı yalnızca tarayıcıya veriyorsa indirme orada sürer, uzantı buradaki kaydı atar.
/// Kullanıcı için bir şey başarısız olmadığından bildirim, pencere ve bitiş işleri de çalışmaz.
pub fn rejected_trial(rec: &Record) -> bool {
    let trial = TRIALS.lock().unwrap().get(&rec.id).copied();
    trial.is_some_and(|(at, size, limit)| {
        at.elapsed() < limit
            && match rec.status {
                Status::Failed => true,
                Status::Done => {
                    (size > 0 && rec.size.is_some_and(|s| s != size)) || page_instead_of_file(rec)
                }
                _ => false,
            }
    })
}

/// Dosya beklenirken web sayfası inmiş (ör. `rapor.zip` adıyla oturum açma sayfası). Tarayıcının
/// boyu bildirmediği indirmelerde yanlış dosyayı ele veren tek iz budur.
fn page_instead_of_file(rec: &Record) -> bool {
    rec.status == Status::Done && rec.path.as_deref().is_some_and(is_page_under_file_name)
}

/// Uzantısı dosya türü söyleyen ama içi HTML olan dosya.
fn is_page_under_file_name(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    // Uzantısız ya da metin türündeki dosya sahiden HTML içerebilir.
    if [
        "", "html", "htm", "xhtml", "mhtml", "php", "asp", "aspx", "jsp", "txt", "md", "svg", "xml",
    ]
    .iter()
    .any(|e| ext.eq_ignore_ascii_case(e))
    {
        return false;
    }
    let mut head = Vec::new();
    if std::fs::File::open(path)
        .and_then(|f| f.take(512).read_to_end(&mut head))
        .is_err()
    {
        return false;
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let head = head.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    head.starts_with("<!doctype html") || head.starts_with("<html")
}

/// Aynı bağlantıya yeniden tıklayan kullanıcı dosyayı istiyordur; tarayıcıda soracak pencere yok.
/// "Sor" ayarında yarım kalan sürdürülür, bitmiş olan numaralı adla yeniden iner. İkinci değer:
/// kayıt önceden vardı (uzantı onu silmemeli).
fn add_from_browser(mgr: &Mgr, req: AddRequest) -> Result<(Record, bool), ManagerError> {
    let old = match mgr.add(req.clone()) {
        Err(ManagerError::Duplicate(old)) => old,
        r => return r.map(|rec| (rec, false)),
    };
    let policy = match mgr.preferences().duplicates {
        DuplicatePolicy::Ask if old.status == Status::Done => DuplicatePolicy::Number,
        DuplicatePolicy::Ask => DuplicatePolicy::Reuse,
        p => p,
    };
    let rec = mgr.add(AddRequest {
        on_duplicate: Some(policy),
        ..req
    })?;
    let existing = rec.id == old.id;
    Ok((rec, existing))
}

fn deliver(app: &AppHandle, item: InboxItem) {
    {
        let mut inbox = INBOX.lock().unwrap();
        if inbox.len() < 16 {
            inbox.push(item);
        }
    }
    crate::shell::show_main(app);
    let _ = app.emit(INBOX_EVENT, ());
}

#[tauri::command]
pub fn browser_inbox_take() -> Vec<InboxItem> {
    std::mem::take(&mut *INBOX.lock().unwrap())
}

/// Tarayıcının bitirdiği dosya (`downloads.search` yanıtındaki yol ve boy).
#[derive(Debug, Clone, Deserialize)]
pub struct Adopted {
    path: PathBuf,
    size: u64,
}

/// Uzantının kendini tanıttığı alanlar.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Hello {
    #[serde(default)]
    browser: String,
    #[serde(default)]
    ext_version: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping(Hello),
    GetConfig(Hello),
    /// İndirmenin gerçekten başlayıp başlamadığı; tarayıcı kendi kopyasını buna göre bırakır.
    DownloadState {
        id: DownloadId,
        /// İlk veri gelene (ya da indirme bitene) kadar yanıt en çok bu kadar bekletilir (ms).
        #[serde(default)]
        wait_ms: Option<u64>,
    },
    /// Sayfadaki videonun sunduğu kaliteler.
    VideoInfo {
        url: String,
    },
    AddVideo {
        url: String,
        #[serde(default)]
        title: Option<String>,
        /// Yoksa en iyisi.
        #[serde(default)]
        max_height: Option<u32>,
        #[serde(default)]
        audio: bool,
        #[serde(default)]
        referrer: Option<String>,
    },
    /// Akış'ın video penceresini bu adresle açar.
    OpenVideo {
        url: String,
    },
    ListRecent {
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Tarayıcıda bir dosya bağlantısına basıldı: sunucuya boş bağlantı hazırlanır, istek gitmez.
    Warm {
        url: String,
    },
    AddDownload {
        url: String,
        #[serde(default)]
        referrer: Option<String>,
        #[serde(default)]
        user_agent: Option<String>,
        #[serde(default)]
        cookies: Option<String>,
        #[serde(default)]
        headers: Vec<(String, String)>,
        #[serde(default)]
        filename: Option<String>,
        #[serde(default)]
        proxy: Option<String>,
        #[serde(default)]
        incognito: bool,
        #[serde(default)]
        queue: bool,
        #[serde(default)]
        note: Option<String>,
        /// Tarayıcının kendi kopyası hâlâ duruyor (bkz. [`rejected_trial`]); bildirdiği boy, yoksa 0.
        #[serde(default)]
        trial_size: Option<u64>,
        /// Bağlantıya tıklandı, tarayıcı indirmeyi henüz onaylamadı: iner ama yayımlanmaz.
        #[serde(default)]
        hold: bool,
        /// Tarayıcının kendisinin bitirdiği dosya: ağdan inmez, listeye alınır.
        #[serde(default)]
        adopt: Option<Adopted>,
    },
    /// Bu adres listede var mı? Uzantı, dosyayı tarayıcıda bitirmeden önce sorar.
    Known {
        url: String,
    },
    /// Tarayıcı, `hold` ile başlayan indirmeyi onayladı (`approve`) ya da onaylamadı.
    Settle {
        id: DownloadId,
        approve: bool,
        #[serde(default)]
        filename: Option<String>,
        #[serde(default)]
        trial_size: Option<u64>,
    },
    AddBatch {
        items: Vec<BatchItem>,
        #[serde(default)]
        batch_id: Option<String>,
        #[serde(default)]
        chunk_index: Option<usize>,
        #[serde(default)]
        chunk_total: Option<usize>,
    },
    Action {
        kind: String,
        #[serde(default)]
        id: Option<DownloadId>,
    },
    ExcludeSite {
        host: String,
        add: bool,
    },
    SetBrowserPaused {
        browser: String,
        paused: bool,
    },
    UpdateSettings {
        #[serde(default)]
        use_browser_proxy: Option<bool>,
        #[serde(default)]
        hide_video_fullscreen: Option<bool>,
        #[serde(default)]
        video_button_size: Option<VideoBtnSize>,
        #[serde(default)]
        capture_inline: Option<bool>,
        #[serde(default)]
        video_site_rules: Option<Vec<String>>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchItem {
    pub url: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub referrer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl IpcResponse {
    pub fn ok(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            error: None,
            fallback: None,
            data: Some(data),
        }
    }

    pub fn err(msg: impl Into<String>, fallback: bool) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            fallback: fallback.then_some(true),
            data: None,
        }
    }
}

/// Parçalı gelen bağlantı listesi birleştiricisi (L08: 1 MB parçalar).
#[derive(Default)]
struct BatchBuffer {
    parts: HashMap<String, (usize, Vec<BatchItem>)>,
}

impl BatchBuffer {
    fn push(
        &mut self,
        batch_id: Option<String>,
        chunk_index: Option<usize>,
        chunk_total: Option<usize>,
        items: Vec<BatchItem>,
    ) -> Option<Vec<BatchItem>> {
        let total = chunk_total.unwrap_or(1).clamp(1, 64);
        let idx = chunk_index.unwrap_or(0);
        if total <= 1 || batch_id.is_none() {
            return Some(items);
        }
        let key = batch_id.unwrap();
        // Bellek koruması: en fazla 8 yarım toplu aktarım.
        if self.parts.len() >= 8 && !self.parts.contains_key(&key) {
            self.parts.clear();
        }
        let entry = self.parts.entry(key.clone()).or_insert((0, Vec::new()));
        entry.0 += 1;
        if entry.1.len() < 20_000 {
            entry.1.extend(items);
        }
        if entry.0 >= total || idx + 1 >= total {
            let (_, all) = self.parts.remove(&key)?;
            return Some(all);
        }
        None
    }
}

/// Unix soket yolu (macOS `sun_path` 104 bayt sınırına her zaman sığar).
#[cfg(unix)]
pub fn socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("AKIS_IPC_SOCKET")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    if let Some(d) = crate::crash::data_dir() {
        let direct = d.join("ipc.sock");
        if direct.as_os_str().len() <= 96 {
            return direct;
        }
        // Uzun ev / geçici klasör yollarında kısa, kullanıcıya özel bir /tmp yolu kullan.
        let uid = unsafe { libc::geteuid() };
        let h = fnv1a64(d.to_string_lossy().as_bytes());
        return PathBuf::from(format!("/tmp/akis-{uid}-{h:012x}/ipc.sock"));
    }
    let uid = unsafe { libc::geteuid() };
    PathBuf::from(format!("/tmp/akis-{uid}/ipc.sock"))
}

#[cfg(unix)]
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(windows)]
pub fn pipe_name() -> String {
    if let Ok(p) = std::env::var("AKIS_IPC_SOCKET")
        && !p.trim().is_empty()
    {
        return p;
    }
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    let clean: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    format!(r"\\.\pipe\akis-ipc-{clean}")
}

pub fn socket_display() -> String {
    #[cfg(unix)]
    {
        socket_path().to_string_lossy().into_owned()
    }
    #[cfg(windows)]
    {
        pipe_name()
    }
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "geçersiz IPC çerçeve boyutu",
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, payload: &[u8]) -> std::io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "yanıt çok büyük",
        ));
    }
    w.write_all(&(payload.len() as u32).to_le_bytes()).await?;
    w.write_all(payload).await?;
    w.flush().await
}

#[cfg(target_os = "macos")]
fn peer_same_uid(stream: &tokio::net::UnixStream) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd as _;
    let mut euid: libc::uid_t = 0;
    let mut egid: libc::gid_t = 0;
    // SAFETY: geçerli UnixStream dosya tanımlayıcısından eş kimliği okunur.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid, &mut egid) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(euid == unsafe { libc::geteuid() })
}

#[cfg(target_os = "linux")]
fn peer_same_uid(stream: &tokio::net::UnixStream) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd as _;
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: SO_PEERCRED geçerli Unix soketinden ucred yapısını doldurur.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(cred.uid == unsafe { libc::geteuid() })
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn peer_same_uid(_stream: &tokio::net::UnixStream) -> std::io::Result<bool> {
    Ok(true)
}

/// Akış başlarken güvenli IPC dinleyicisini başlatır.
pub fn spawn(app: AppHandle) {
    let batches = Arc::new(Mutex::new(BatchBuffer::default()));
    tauri::async_runtime::spawn(async move {
        #[cfg(unix)]
        if let Err(e) = serve_unix(app, batches).await {
            log::warn!(target: "akis", "IPC soketi başlatılamadı: {e}");
        }
        #[cfg(windows)]
        if let Err(e) = serve_windows(app, batches).await {
            log::warn!(target: "akis", "IPC borusu başlatılamadı: {e}");
        }
    });
}

#[cfg(unix)]
async fn serve_unix(app: AppHandle, batches: Arc<Mutex<BatchBuffer>>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let path = socket_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    if path.exists() {
        // Eski oturumdan kalma soketi yalnızca kimse dinlemiyorsa kaldır.
        if tokio::net::UnixStream::connect(&path).await.is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let listener = tokio::net::UnixListener::bind(&path)?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    loop {
        let (mut stream, _) = listener.accept().await?;
        if !peer_same_uid(&stream).unwrap_or(false) {
            log::warn!(target: "akis", "farklı UID'li IPC bağlantısı reddedildi");
            continue;
        }
        let app2 = app.clone();
        let batches2 = batches.clone();
        tokio::spawn(async move {
            while let Ok(Some(bytes)) = read_frame(&mut stream).await {
                let resp = handle_bytes(&app2, &batches2, &bytes).await;
                let Ok(out) = serde_json::to_vec(&resp) else {
                    break;
                };
                if write_frame(&mut stream, &out).await.is_err() {
                    break;
                }
            }
        });
    }
}

#[cfg(windows)]
async fn serve_windows(app: AppHandle, batches: Arc<Mutex<BatchBuffer>>) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let name = pipe_name();
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&name)?;
    loop {
        server.connect().await?;
        let mut conn = server;
        server = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&name)?;
        let app2 = app.clone();
        let batches2 = batches.clone();
        tokio::spawn(async move {
            while let Ok(Some(bytes)) = read_frame(&mut conn).await {
                let resp = handle_bytes(&app2, &batches2, &bytes).await;
                let Ok(out) = serde_json::to_vec(&resp) else {
                    break;
                };
                if write_frame(&mut conn, &out).await.is_err() {
                    break;
                }
            }
        });
    }
}

/// Teşhis için IPC sunucusuna kendimiz `ping` atarız (L12).
pub async fn self_ping() -> Result<String, String> {
    let payload = serde_json::to_vec(&serde_json::json!({ "op": "ping" })).unwrap();
    let resp = send_once(&payload).await?;
    let parsed: IpcResponse = serde_json::from_slice(&resp).map_err(|e| e.to_string())?;
    if !parsed.ok {
        return Err(parsed.error.unwrap_or_else(|| "ping başarısız".into()));
    }
    Ok(parsed
        .data
        .and_then(|d| d.get("version")?.as_str().map(String::from))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()))
}

pub async fn send_once(payload: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        let mut stream = tokio::net::UnixStream::connect(socket_path())
            .await
            .map_err(|e| e.to_string())?;
        write_frame(&mut stream, payload)
            .await
            .map_err(|e| e.to_string())?;
        read_frame(&mut stream)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "boş yanıt".into())
    }
    #[cfg(windows)]
    {
        let mut client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(pipe_name())
            .map_err(|e| e.to_string())?;
        write_frame(&mut client, payload)
            .await
            .map_err(|e| e.to_string())?;
        read_frame(&mut client)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "boş yanıt".into())
    }
}

async fn handle_bytes(app: &AppHandle, batches: &Mutex<BatchBuffer>, bytes: &[u8]) -> IpcResponse {
    let req: IpcRequest = match serde_json::from_slice(bytes) {
        Ok(r) => r,
        Err(e) => return IpcResponse::err(format!("geçersiz istek: {e}"), false),
    };
    if let IpcRequest::VideoInfo { url } = req {
        return video_info(app, &url).await;
    }
    if let IpcRequest::DownloadState {
        id,
        wait_ms: Some(ms),
    } = req
        && let Some(mgr) = app.try_state::<Mgr>().map(|m| m.inner().clone())
    {
        let until = Instant::now() + Duration::from_millis(ms).min(MAX_STATE_WAIT);
        while Instant::now() < until
            && mgr.is_active(id)
            && !(mgr.server_confirmed(id) && mgr.live_bytes(id).is_some_and(|l| l.0 > 0))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    dispatch(app, batches, req)
}

/// Uzantı menüsündeki bir kalite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Quality {
    height: u32,
    size: Option<u64>,
}

/// Dikey videoda da "1080p" kısa kenardır.
fn short_side(f: &VideoFormat) -> u32 {
    match (f.width, f.height) {
        (Some(w), Some(h)) => w.min(h),
        (_, h) => h.unwrap_or(0),
    }
}

/// Videonun kaliteleri (büyükten küçüğe) ve yalnızca sesin boyutu. Sıra arayüzdeki
/// `lib/video.ts` ile aynıdır: kare hızı, H.264, doğrudan dosya, bit hızı.
fn qualities(info: &VideoInfo, can_merge: bool) -> (Vec<Quality>, Option<u64>) {
    let audio = info
        .formats
        .iter()
        .filter(|f| f.audio_only)
        .max_by_key(|f| {
            (
                f.audio_channels.unwrap_or(2) <= 2,
                f.ext == "m4a",
                f.tbr_kbps.unwrap_or(0.0) as u64,
            )
        })
        .and_then(|f| f.filesize);
    let mut best: std::collections::BTreeMap<u32, &VideoFormat> = Default::default();
    let rank = |f: &VideoFormat| {
        (
            f.fps.unwrap_or(0.0) as u64,
            f.vcodec.as_deref().is_some_and(|v| v.starts_with("avc1")),
            !f.protocol.contains("m3u8"),
            f.tbr_kbps.unwrap_or(0.0) as u64,
        )
    };
    for f in info.formats.iter().filter(|f| !f.audio_only) {
        let h = short_side(f);
        if h < 144 || (f.video_only && !can_merge) {
            continue;
        }
        if best.get(&h).is_none_or(|b| rank(f) > rank(b)) {
            best.insert(h, f);
        }
    }
    let list = best
        .into_iter()
        .rev()
        .map(|(height, f)| Quality {
            height,
            size: f
                .filesize
                .map(|s| s + if f.video_only { audio.unwrap_or(0) } else { 0 }),
        })
        .collect();
    (list, audio)
}

fn has_tool(mgr: &Mgr, kind: ToolKind) -> bool {
    mgr.present_tools()
        .iter()
        .any(|t| t.kind == kind && t.path.is_some())
}

async fn video_info(app: &AppHandle, url: &str) -> IpcResponse {
    let Some(mgr) = app.try_state::<Mgr>().map(|m| m.inner().clone()) else {
        return IpcResponse::err("Akış henüz hazır değil", true);
    };
    let merge = has_tool(&mgr, ToolKind::Ffmpeg);
    if !has_tool(&mgr, ToolKind::YtDlp) {
        return IpcResponse::ok(serde_json::json!({ "setup": true }));
    }
    match mgr.probe_video(url, None, None, None).await {
        Ok(info) => {
            let (list, audio) = qualities(&info, merge);
            IpcResponse::ok(serde_json::json!({
                "setup": !merge,
                "title": info.title,
                "duration": info.duration_secs,
                "live": info.is_live,
                "drm": info.drm_protected,
                "qualities": list,
                "audio_size": audio,
            }))
        }
        Err(e) => IpcResponse::err(e.to_string(), false),
    }
}

/// Uzantının sesini kaydeder; yeni bağlandıysa açık olan ayar penceresi hemen görsün.
fn heard(app: &AppHandle, bstate: &BrowserState, hello: &Hello) {
    if crate::extension::saw(&hello.browser, &hello.ext_version) {
        let _ = app.emit(crate::browsers::CONFIG_EVENT, bstate.get());
    }
}

fn dispatch(app: &AppHandle, batches: &Mutex<BatchBuffer>, req: IpcRequest) -> IpcResponse {
    let Some(mgr) = app.try_state::<Mgr>() else {
        return IpcResponse::err("Akış henüz hazır değil", true);
    };
    let Some(bstate) = app.try_state::<BrowserState>() else {
        return IpcResponse::err("Tarayıcı durumu hazır değil", true);
    };
    match req {
        IpcRequest::Ping(hello) => {
            heard(app, &bstate, &hello);
            IpcResponse::ok(serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "protocol": PROTOCOL_VERSION,
                "running": true,
            }))
        }
        IpcRequest::DownloadState { id, .. } => {
            // Kayıttan önce okunur: indirme arada biterse son durum kaçmasın.
            let confirmed = mgr.server_confirmed(id);
            let live = mgr.live_bytes(id);
            match find(&mgr, id) {
                Ok(r) => IpcResponse::ok(serde_json::json!({
                    "status": r.status,
                    "downloaded": live.map_or(r.downloaded, |l| l.0.max(r.downloaded)),
                    "size": live.and_then(|l| l.1).or(r.size),
                    "error": r.error,
                    "page": page_instead_of_file(&r),
                    "confirmed": confirmed,
                })),
                Err(e) => IpcResponse::err(e, false),
            }
        }
        IpcRequest::VideoInfo { .. } => IpcResponse::err("beklenmeyen istek", false),
        IpcRequest::OpenVideo { url } => {
            deliver(app, InboxItem::Video { url });
            IpcResponse::ok(serde_json::json!({ "shown": true }))
        }
        IpcRequest::AddVideo {
            url,
            title,
            max_height,
            audio,
            referrer,
        } => {
            // Araçlar eksikse hata yerine kurulum düğmesinin olduğu pencere açılır.
            if !has_tool(&mgr, ToolKind::YtDlp) || !has_tool(&mgr, ToolKind::Ffmpeg) {
                deliver(app, InboxItem::Video { url });
                return IpcResponse::ok(serde_json::json!({ "setup": true }));
            }
            let req = VideoDownloadRequest {
                url,
                max_height,
                audio_only: audio.then_some(AudioOutputFormat::Mp3Vbr),
                embed_thumbnail: true,
                referrer,
                ..Default::default()
            };
            match mgr.add_video(&req, title.as_deref(), None) {
                Ok(r) => IpcResponse::ok(serde_json::json!({ "id": r.id, "name": r.name })),
                Err(e) => IpcResponse::err(e.to_string(), false),
            }
        }
        IpcRequest::GetConfig(hello) => {
            heard(app, &bstate, &hello);
            let cfg: BrowserConfig = bstate.get();
            IpcResponse::ok(serde_json::json!({
                "config": cfg,
                "language": mgr.preferences().language,
                "extension_version": crate::extension::version(),
            }))
        }
        IpcRequest::ListRecent { limit } => {
            let lim = limit.unwrap_or(20).clamp(1, 50);
            let panel = mgr.panel(lim, lim).unwrap_or(akis_core::Panel {
                active: Vec::new(),
                active_total: 0,
                recent: Vec::new(),
            });
            let summarize = |r: &Record| {
                serde_json::json!({
                    "id": r.id,
                    "name": r.name.clone().unwrap_or_else(|| r.url.clone()),
                    "url": r.url,
                    "status": r.status,
                    "size": r.size,
                    "downloaded": r.downloaded,
                    "exists": r.path.as_deref().is_some_and(|p| p.is_file()),
                    "private": r.settings.private,
                })
            };
            IpcResponse::ok(serde_json::json!({
                "active": panel.active.iter().map(summarize).collect::<Vec<_>>(),
                "active_total": panel.active_total,
                "recent": panel.recent.iter().map(summarize).collect::<Vec<_>>(),
            }))
        }
        IpcRequest::Known { url } => match mgr.store().find_by_url(&url) {
            Ok(l) => IpcResponse::ok(serde_json::json!({ "known": !l.is_empty() })),
            Err(e) => IpcResponse::err(e.to_string(), false),
        },
        IpcRequest::Warm { url } => {
            mgr.warm(&url);
            IpcResponse::ok(serde_json::json!({}))
        }
        IpcRequest::AddDownload {
            url,
            referrer,
            user_agent,
            cookies,
            mut headers,
            filename,
            proxy,
            incognito,
            queue,
            note,
            trial_size,
            hold,
            adopt,
        } => {
            let cfg = bstate.get();
            if let Some(ref r) = referrer
                && !r.trim().is_empty()
                && !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("referer"))
            {
                headers.push(("Referer".into(), r.trim().to_string()));
            }
            if let Some(c) = cookies
                && !c.trim().is_empty()
                && !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("cookie"))
            {
                headers.push(("Cookie".into(), c.trim().to_string()));
            }
            // D02: tarayıcının isteğindeki proxy (yalnızca ayar açıkken).
            let rule_proxy = if cfg.use_browser_proxy {
                proxy
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|p| RuleProxy::Manual { url: p.to_string() })
            } else {
                None
            };
            // C08: Manager::add site kurallarını otomatik birleştirir; B16: incognito -> private.
            let settings = DownloadSettings {
                user_agent: user_agent.filter(|s| !s.trim().is_empty()),
                headers,
                proxy: rule_proxy,
                private: incognito,
                ..Default::default()
            };
            let add_req = AddRequest {
                url,
                name: filename.filter(|s| !s.trim().is_empty()),
                settings,
                queue,
                note,
                on_duplicate: Some(DuplicatePolicy::Ask),
                hold,
                adopt: adopt.map(|a| Adopt {
                    path: a.path,
                    size: a.size,
                }),
                ..Default::default()
            };
            match add_from_browser(&mgr, add_req) {
                Ok((rec, existing)) => {
                    if let Some(size) = trial_size
                        && !existing
                    {
                        begin_trial(rec.id, size, if hold { HOLD_LIMIT } else { TRIAL });
                    }
                    IpcResponse::ok(serde_json::json!({
                        "id": rec.id,
                        "status": rec.status,
                        "name": rec.name,
                        "existing": existing,
                    }))
                }
                Err(e) => IpcResponse::err(e.to_string(), false),
            }
        }
        IpcRequest::Settle {
            id,
            approve,
            filename,
            trial_size,
        } => {
            if !approve {
                let mgr = mgr.inner().clone();
                tauri::async_runtime::spawn(async move { mgr.drop_held(id).await });
                return IpcResponse::ok(serde_json::json!({}));
            }
            if !mgr.is_held(id) {
                return IpcResponse::err("onay bekleyen indirme yok", false);
            }
            // Dosya hemen yayımlanabilir: bitiş bildirimi denemeyi görsün.
            begin_trial(id, trial_size.unwrap_or(0), TRIAL);
            if mgr.release(id, filename.as_deref()) {
                IpcResponse::ok(serde_json::json!({ "id": id }))
            } else {
                IpcResponse::err("onay bekleyen indirme yok", false)
            }
        }
        IpcRequest::AddBatch {
            items,
            batch_id,
            chunk_index,
            chunk_total,
        } => {
            let complete = batches
                .lock()
                .unwrap()
                .push(batch_id, chunk_index, chunk_total, items);
            if let Some(all) = complete {
                let count = all.len();
                let urls: Vec<String> = all.into_iter().map(|i| i.url).collect();
                deliver(app, InboxItem::Batch { urls });
                IpcResponse::ok(serde_json::json!({ "accepted": count, "complete": true }))
            } else {
                IpcResponse::ok(serde_json::json!({ "complete": false }))
            }
        }
        IpcRequest::Action { kind, id } => handle_action(app, &mgr, &kind, id),
        IpcRequest::ExcludeSite { host, add } => {
            let mut cfg = bstate.get();
            let clean = host.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                if add {
                    if !cfg.excluded_sites.contains(&clean) {
                        cfg.excluded_sites.push(clean);
                    }
                } else {
                    cfg.excluded_sites.retain(|x| x != &clean);
                }
            }
            match bstate.update(cfg) {
                Ok(saved) => IpcResponse::ok(serde_json::json!({ "config": saved })),
                Err(e) => IpcResponse::err(e, false),
            }
        }
        IpcRequest::SetBrowserPaused { browser, paused } => {
            let mut cfg = bstate.get();
            let b = browser.trim().to_ascii_lowercase();
            if !b.is_empty() {
                if paused {
                    if !cfg.paused_browsers.contains(&b) {
                        cfg.paused_browsers.push(b);
                    }
                } else {
                    cfg.paused_browsers.retain(|x| x != &b);
                }
            }
            match bstate.update(cfg) {
                Ok(saved) => IpcResponse::ok(serde_json::json!({ "config": saved })),
                Err(e) => IpcResponse::err(e, false),
            }
        }
        IpcRequest::UpdateSettings {
            use_browser_proxy,
            hide_video_fullscreen,
            video_button_size,
            capture_inline,
            video_site_rules,
        } => {
            let mut cfg = bstate.get();
            if let Some(v) = use_browser_proxy {
                cfg.use_browser_proxy = v;
            }
            if let Some(v) = hide_video_fullscreen {
                cfg.hide_video_fullscreen = v;
            }
            if let Some(v) = video_button_size {
                cfg.video_button_size = v;
            }
            if let Some(v) = capture_inline {
                cfg.capture_inline = v;
            }
            if let Some(v) = video_site_rules {
                cfg.video_site_rules = v;
            }
            match bstate.update(cfg) {
                Ok(saved) => IpcResponse::ok(serde_json::json!({ "config": saved })),
                Err(e) => IpcResponse::err(e, false),
            }
        }
    }
}

fn handle_action(app: &AppHandle, mgr: &Mgr, kind: &str, id: Option<DownloadId>) -> IpcResponse {
    let need_id = || id.ok_or_else(|| "indirme kimliği eksik".to_string());
    let res: Result<serde_json::Value, String> = (|| match kind {
        "open_main" => {
            crate::shell::show_main(app);
            Ok(serde_json::json!({ "shown": true }))
        }
        "pause_all" => Ok(serde_json::json!({ "paused": mgr.pause_all() })),
        "pause" => Ok(serde_json::json!({ "paused": mgr.pause(need_id()?) })),
        "resume" => mgr
            .resume(need_id()?)
            .map(|r| serde_json::json!({ "status": r.status }))
            .map_err(|e| e.to_string()),
        "redownload" => mgr
            .redownload(need_id()?)
            .map(|r| serde_json::json!({ "status": r.status }))
            .map_err(|e| e.to_string()),
        "open" => {
            let path = crate::files::done_path(mgr, need_id()?)?;
            crate::open_path(&path, crate::lang::is_en_pref(mgr.preferences().language))?;
            Ok(serde_json::json!({ "opened": true }))
        }
        "reveal" => {
            let path = crate::files::done_path(mgr, need_id()?)?;
            crate::reveal(&path).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({ "revealed": true }))
        }
        "remove" => mgr
            .delete(&[need_id()?], false)
            .map(|n| serde_json::json!({ "removed": n }))
            .map_err(|e| e.to_string()),
        // Tarayıcıda kalan indirmenin buradaki yanlış kopyası (ör. oturum sayfası).
        "discard" => (|| {
            let id = need_id()?;
            let rec = find(mgr, id)?;
            if !rejected_trial(&rec) && rec.status == Status::Done {
                return Err("bu indirme atılamaz".to_string());
            }
            if rec.status == Status::Done
                && let Some(p) = &rec.path
            {
                std::fs::remove_file(p).map_err(|e| e.to_string())?;
            }
            mgr.delete(&[id], rec.status != Status::Done)
                .map(|n| serde_json::json!({ "removed": n }))
                .map_err(|e| e.to_string())
        })(),
        "delete" => mgr
            .delete(&[need_id()?], true)
            .map(|n| serde_json::json!({ "deleted": n }))
            .map_err(|e| e.to_string()),
        "clear_done" => {
            let done_ids: Vec<DownloadId> = mgr
                .list()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|r| r.status == Status::Done)
                .map(|r| r.id)
                .collect();
            let n = if done_ids.is_empty() {
                0
            } else {
                mgr.delete(&done_ids, false).map_err(|e| e.to_string())?
            };
            Ok(serde_json::json!({ "cleared": n }))
        }
        other => Err(format!("bilinmeyen eylem: {other}")),
    })();
    match res {
        Ok(v) => IpcResponse::ok(v),
        Err(e) => IpcResponse::err(e, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_page_saved_as_a_file_is_recognised() {
        let dir = std::env::temp_dir().join(format!("akis-sayfa-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let check = |name: &str, body: &[u8]| {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            is_page_under_file_name(&p)
        };
        assert!(check("giris.zip", b"<!DOCTYPE html><title>Giris</title>"));
        assert!(check("rapor.PDF", b"\n  <html><body>Oturum</body></html>"));
        assert!(!check("dosya.zip", b"PK\x03\x04 <html>"));
        assert!(!check("sayfa.html", b"<!doctype html>"));
        assert!(!check("uzantisiz", b"<html></html>"));
        assert!(!check("bos.zip", b""));
        assert!(!is_page_under_file_name(&dir.join("yok.zip")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn batch_buffer_reassembles_multi_chunk_lists() {
        let mut b = BatchBuffer::default();
        let a = b.push(
            Some("b1".into()),
            Some(0),
            Some(2),
            vec![BatchItem {
                url: "https://a/1".into(),
                filename: None,
                referrer: None,
            }],
        );
        assert!(a.is_none());
        let done = b
            .push(
                Some("b1".into()),
                Some(1),
                Some(2),
                vec![BatchItem {
                    url: "https://a/2".into(),
                    filename: None,
                    referrer: None,
                }],
            )
            .unwrap();
        assert_eq!(done.len(), 2);
        assert_eq!(done[0].url, "https://a/1");
        assert_eq!(done[1].url, "https://a/2");
    }

    #[test]
    fn hello_fields_are_optional() {
        let p = |s: &str| serde_json::from_str::<IpcRequest>(s).unwrap();
        assert!(matches!(p(r#"{"op":"ping"}"#), IpcRequest::Ping(h) if h.browser.is_empty()));
        assert!(matches!(
            p(r#"{"op":"get_config","browser":"chrome","ext_version":"1"}"#),
            IpcRequest::GetConfig(h) if h.browser == "chrome"
        ));
    }

    #[test]
    fn qualities_are_grouped_with_their_sound() {
        let f = |id: &str, w: u32, h: u32, codec: &str, size: u64, audio: bool| {
            serde_json::json!({
                "format_id": id, "ext": if audio { "m4a" } else { "mp4" },
                "width": (!audio).then_some(w), "height": (!audio).then_some(h),
                "fps": 30.0, "vcodec": codec, "acodec": null, "hdr": false,
                "filesize": size, "filesize_estimated": false, "language": null,
                "tbr_kbps": 100.0, "audio_channels": 2, "protocol": "https",
                "direct_url": null, "compatible_h264_aac": false,
                "audio_only": audio, "video_only": !audio,
            })
        };
        let info: VideoInfo = serde_json::from_value(serde_json::json!({
            "id": "a", "url": "https://v/a", "title": "A", "safe_title": "A", "uploader": null,
            "duration_secs": 10.0, "thumbnail": null, "is_live": false, "drm_protected": false,
            "formats": [
                f("1", 1920, 1080, "vp9", 90, false),
                f("2", 1920, 1080, "avc1.64", 100, false),
                f("3", 720, 1280, "avc1.64", 50, false),
                f("4", 0, 0, "none", 7, true),
            ],
            "audio_languages": [], "subtitles": [], "subtitle_count_warning": false,
            "chapters": [], "used_ua": null,
        }))
        .unwrap();
        let (list, audio) = qualities(&info, true);
        let got: Vec<_> = list.iter().map(|q| (q.height, q.size)).collect();
        assert_eq!(
            got,
            [(1080, Some(107)), (720, Some(57))],
            "dikey video 720p sayılır"
        );
        assert_eq!(audio, Some(7));
        assert!(
            qualities(&info, false).0.is_empty(),
            "birleştirici yoksa ayrı izler sunulmaz"
        );
    }

    #[tokio::test]
    async fn frame_roundtrip_enforces_size_limit() {
        let mut buf = Vec::new();
        write_frame(&mut buf, br#"{"op":"ping"}"#).await.unwrap();
        let mut cursor = std::io::Cursor::new(buf);
        let got = read_frame(&mut cursor).await.unwrap().unwrap();
        assert_eq!(got, br#"{"op":"ping"}"#);

        // Sınırı aşan çerçeve reddedilir.
        let bad = ((MAX_FRAME as u32) + 1).to_le_bytes().to_vec();
        let mut c2 = std::io::Cursor::new(bad);
        assert!(read_frame(&mut c2).await.is_err());
    }
}
