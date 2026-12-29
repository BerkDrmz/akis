//! macOS ve Windows'ta kalıcı Fjall deposu. Tek yazıcı, diğer süreçler için yerel iletişim.
//! Eski dosya bulunduğunda geçiş yapılmadan boş profil oluşturulmaz: Windows'ta kayıtlar ilk
//! açılışta taşınır ([`import`]).
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use std::io;
use std::sync::Arc;
#[cfg(test)]
mod bench;
mod engine;
#[cfg(any(windows, all(test, target_os = "macos")))]
mod import;
mod ipc;
#[cfg(any(windows, all(test, target_os = "macos")))]
#[path = "../state.rs"]
#[allow(dead_code)]
mod legacy;
mod request;
use engine::Engine;
use request::Request;
use serde::{Deserialize, Serialize};

use crate::checksum::Check;
use crate::explain::Code;
use crate::rules::DownloadSettings;
use crate::schedule::Schedule;

pub type DownloadId = i64;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("veritabanı: {0}")]
    Database(#[from] fjall::Error),
    #[error("veri biçimi: {0}")]
    Format(#[from] serde_json::Error),
    #[error("veritabanı klasörü: {0}")]
    Io(#[from] std::io::Error),
    #[error(
        "veritabanı bu sürümden yeni (şema {found}, desteklenen {supported}); Akış'ı güncelleyin"
    )]
    TooNew { found: i64, supported: i64 },
    #[error("kayıt bulunamadı: {0}")]
    NotFound(DownloadId),
    #[error("kuyruk bulunamadı: {0}")]
    NoQueue(QueueId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Running => "running",
            Status::Paused => "paused",
            Status::Done => "done",
            Status::Failed => "failed",
        }
    }
}

/// Listede görünen bir indirme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: DownloadId,
    pub url: String,
    pub dir: PathBuf,
    /// Sunucudan veya kullanıcıdan gelen, temizlenmiş ad; ilk yanıttan önce boş olabilir.
    pub name: Option<String>,
    pub status: Status,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub connections: usize,
    pub expected_sha256: Option<String>,
    pub sha256: Option<String>,
    /// Yayımlanan dosyanın son yolu (yalnızca `Done`).
    pub path: Option<PathBuf>,
    pub error: Option<String>,
    /// Hatanın kararlı kodu (`explain::explain` açıklamasını verir); bilgi iletilerinde yok.
    #[serde(default)]
    pub error_code: Option<Code>,
    /// Unix zamanı, milisaniye.
    pub created_at: i64,
    pub updated_at: i64,
    pub finished_at: Option<i64>,
    /// İndirmenin kendi bağlantı ayarları (UA, başlıklar, proxy, aynalar).
    #[serde(default)]
    pub settings: DownloadSettings,
    /// Bağlantının süresi dolmuş görünüyor; yeni adres bekleniyor (C10).
    #[serde(default)]
    pub needs_link: bool,
    /// Ait olduğu kuyruk (E01); `None` elle başlatılan.
    #[serde(default)]
    pub queue_id: Option<QueueId>,
    /// Kuyruktaki sıra (küçük önce).
    #[serde(default)]
    pub queue_pos: Option<i64>,
    /// Kategori kimliği (F01).
    #[serde(default)]
    pub category: Option<String>,
    /// Kullanıcının açıklaması.
    #[serde(default)]
    pub note: Option<String>,
    /// Tamamlanmış dosya diskte yok (taşınmış veya silinmiş). Depoda tutulmaz; listelerken bakılır.
    #[serde(default)]
    pub missing: bool,
    /// Doğrulanan özetler: sunucunun bildirdikleri ve kullanıcının yapıştırdıkları (B11).
    #[serde(default)]
    pub checks: Vec<Check>,
    /// Sürerken verilen yeni ad; bitince uygulanır (B14).
    #[serde(default)]
    pub pending_name: Option<String>,
    /// Yeniden indirmede değiştirilecek eski dosya; yenisi bitene kadar yerinde kalır.
    #[serde(default)]
    pub replaces: Option<PathBuf>,
    /// Son denemenin başladığı an (ms); hiç başlamadıysa yok.
    #[serde(default)]
    pub started_at: Option<i64>,
    /// İndirmede geçen toplam süre (ms; süren denemenin şu ana kadarki kısmı hariç).
    #[serde(default)]
    pub active_ms: i64,
}

pub type QueueId = i64;
/// Yerleşik kuyruklar; silinemez.
pub const MAIN_QUEUE: QueueId = 1;
pub const SYNC_QUEUE: QueueId = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueueKind {
    Main,
    Sync,
    User,
}

/// İndirme kuyruğu (E01, E06): aynı anda en çok `max_active` indirme, sırayla.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    pub id: QueueId,
    pub name: String,
    pub kind: QueueKind,
    pub max_active: usize,
    /// Kullanıcı başlattı ve bitmedi.
    pub running: bool,
    #[serde(default)]
    pub schedule: Schedule,
    /// Sonraki zamanlanmış başlatma ve durdurma (Unix ms; yönetici hesaplar, depolanmaz).
    #[serde(default)]
    pub next_start: Option<i64>,
    #[serde(default)]
    pub next_stop: Option<i64>,
}

/// Sunucu profili (§4.2): öğrenilen bağlantı sınırı, ilk yanıt süresi, protokol, aralık desteği,
/// site başına geri çekilme.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HostProfile {
    pub host: String,
    /// Sunucunun aynı anda kaldırdığı bağlantı sayısı (kendiliğinden öğrenildi).
    pub max_connections: Option<usize>,
    /// Sınır görülmeden tamamlanan indirmelerde aynı anda veri alan en çok bağlantı. Bu sayıya
    /// kadar kademeli açılış basamaksız yapılır (sunucu bu kadarını kaldırdı).
    #[serde(default)]
    pub proven_connections: Option<usize>,
    /// Otomatik kipte denenip en iyi bulunan bağlantı sayısı; sonraki indirme bununla başlar.
    #[serde(default)]
    pub best_connections: Option<usize>,
    pub ttfb_ms: Option<u64>,
    pub protocol: Option<String>,
    pub ranges: Option<bool>,
    /// Bu zamana (Unix ms) kadar siteye yeni indirme başlatılmaz.
    pub backoff_until: Option<i64>,
    /// Üst üste ret sayısı (üstel geri çekilme basamağı).
    pub backoff_level: u32,
    pub updated_at: i64,
    /// Son HTTP indirmesinde yanıt başlıklarından görülen CDN (C03).
    #[serde(default)]
    pub cdn: Option<String>,
}

/// Yeni kayıt için girdi.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewDownload {
    pub url: String,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub connections: usize,
    pub expected_sha256: Option<String>,
    pub settings: DownloadSettings,
    pub queue_id: Option<QueueId>,
    pub category: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    pub at: i64,
    pub kind: String,
    pub detail: Option<String>,
}

// Native format has its own version, independent of the previous database schema.
pub const SCHEMA_VERSION: i64 = 1;
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Bitişle birlikte kesinleşen bilgiler. Sunucu ve eşitleme haritaları
/// yazıcı kilidi altında yalnızca ilgili anahtar için değiştirilir.
#[derive(Serialize, Deserialize)]
pub(crate) struct FinishMetadata {
    pub stamp: crate::download::SyncStamp,
    pub host: Option<HostProfile>,
    pub protocol: Option<crate::manager::protocol_cache::HostProtocolProfile>,
    pub ledger: Option<String>,
    pub category: Option<String>,
}

/// Eski sürümün kayıtları duruyor, yeni depo henüz yok.
fn pending(path: &Path) -> io::Result<bool> {
    Ok(path.file_name().is_some_and(|n| n == "akis.fjall")
        && path.with_file_name("akis.db").try_exists()?
        && !path.join(engine::DATA).try_exists()?)
}
type Owned = (Arc<Mutex<Engine>>, ipc::Listener);
/// Kilit boşsa depoyu açar ve öbür süreçlere yanıt vermeye başlar.
fn own(path: &Path) -> Result<Option<Owned>, StoreError> {
    let Some(lock) = ipc::claim(path)? else {
        return Ok(None);
    };
    #[cfg(windows)]
    if pending(path)? {
        import::run(&path.with_file_name("akis.db"), path)?;
    }
    let engine = Engine::open(path, lock)?;
    engine.tidy();
    let db = Arc::new(Mutex::new(engine));
    let listener = ipc::Listener::start(path, db.clone())?;
    Ok(Some((db, listener)))
}
/// Windows'ta önceki sahibin ya da virüs tarayıcısının henüz bırakmadığı dosya (erişim engellendi,
/// ERROR_SHARING_VIOLATION): birazdan yeniden denenir.
fn closing(e: &StoreError) -> bool {
    cfg!(windows) && matches!(e, StoreError::Io(e) if matches!(e.raw_os_error(), Some(5 | 32)))
}

pub struct Store {
    path: Option<PathBuf>,
    local: Option<Arc<Mutex<Engine>>>,
    client: Option<ipc::Client>,
    _listener: Option<ipc::Listener>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if !cfg!(windows) && pending(path)? {
            return Err(io::Error::other("Geçmiş taşınmadı. Boş profil açılmadı.").into());
        }
        if path.exists() && !path.is_dir() {
            return Err(
                io::Error::other("Existing file, a fresh native profile is required").into(),
            );
        }
        let client_only = std::env::var_os("AKIS_FJALL_CLIENT").is_some();
        if !client_only {
            let mut dir = std::fs::DirBuilder::new();
            dir.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
            dir.create(path)?;
        }
        ipc::private_dir(path)?;
        let mut tries = 0;
        let started = std::time::Instant::now();
        let mut waited = false;
        while tries < ipc::OWNER_TRIES {
            if std::mem::replace(&mut waited, true) {
                std::thread::sleep(ipc::OWNER_PAUSE);
            }
            // Sahibi eski kayıtları taşıyorsa bitmesi beklenir.
            if started.elapsed() > ipc::IMPORT_LIMIT || !pending(path)? {
                tries += 1;
            }
            // Her denemede yeniden: önceki sahip bu arada kapanmış olabilir.
            if !client_only {
                match own(path) {
                    Ok(Some((db, listener))) => {
                        return Ok(Self {
                            path: Some(path.to_owned()),
                            local: Some(db),
                            client: None,
                            _listener: Some(listener),
                        });
                    }
                    Ok(None) => {}
                    Err(e) if closing(&e) && tries < ipc::OWNER_TRIES => continue,
                    Err(e) => return Err(e),
                }
            }
            if let Some(client) = ipc::Client::connect(path)? {
                return Ok(Self {
                    path: Some(path.to_owned()),
                    local: None,
                    client: Some(client),
                    _listener: None,
                });
            }
        }
        Err(io::Error::new(io::ErrorKind::NotFound, "no owner").into())
    }

    pub fn in_memory() -> Result<Self, StoreError> {
        Ok(Self {
            path: None,
            local: Some(Arc::new(Mutex::new(Engine::memory()?))),
            client: None,
            _listener: None,
        })
    }
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
    fn engine(&self) -> Result<std::sync::MutexGuard<'_, Engine>, StoreError> {
        let e = self
            .local
            .as_ref()
            .ok_or_else(|| io::Error::other("no local owner"))?
            .lock()
            .map_err(|_| io::Error::other("storage unavailable"))?;
        e.ready()?;
        Ok(e)
    }
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SchemaVersion);
        }
        self.engine()?.schema_version()
    }
    pub fn insert(&self, d: &NewDownload, status: Status) -> Result<Record, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Insert(d.to_owned(), status));
        }
        self.engine()?.insert(d, status)
    }
    /// [`Self::insert`] gibi, ama diske inmesini beklemez: hemen ardından [`Self::confirm`]
    /// çağrılmalı. Arada başlatılan iş, diskin eşitlenmesini beklemeden yol alır.
    pub(crate) fn insert_soon(
        &self,
        d: &NewDownload,
        status: Status,
    ) -> Result<Record, StoreError> {
        if self.client.is_some() {
            return self.insert(d, status);
        }
        self.engine()?.insert_soon(d, status)
    }
    /// O ana dek yazılan bütün kayıtlar kalıcı olunca döner. Öteki okumalar beklemez.
    pub(crate) fn confirm(&self) -> Result<(), StoreError> {
        if self.client.is_some() {
            return Ok(());
        }
        let Some(db) = self.engine()?.database() else {
            return Ok(());
        };
        if let Err(e) = db.persist(fjall::PersistMode::SyncAll) {
            if let Some(Ok(mut engine)) = self.local.as_ref().map(|l| l.lock()) {
                engine.fail();
            }
            return Err(e.into());
        }
        Ok(())
    }
    /// Kayıtların durduğu aygıt: her kayıt tam eşitlemeyle biter (`F_FULLFSYNC`) ve bu, aynı
    /// aygıtta daha önce eşitlenmiş her şeyi de kalıcı yapar (fcntl(2)). Windows'ta kayıt
    /// eşitlemeyi beklemez.
    pub(crate) fn device(&self) -> Option<u64> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(std::fs::metadata(self.path.as_ref()?).ok()?.dev())
        }
        #[cfg(not(unix))]
        None
    }
    pub fn get(&self, id: DownloadId) -> Result<Record, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Get(id));
        }
        self.engine()?.get(id)
    }
    pub fn list(&self) -> Result<Vec<Record>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::List);
        }
        self.engine()?.list()
    }
    pub fn list_page(
        &self,
        after: Option<(i64, DownloadId)>,
        limit: usize,
    ) -> Result<Vec<Record>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::ListPage(after, limit));
        }
        self.engine()?.list_page(after, limit)
    }
    pub fn active(&self, limit: usize) -> Result<(Vec<Record>, usize), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Active(limit));
        }
        self.engine()?.active(limit)
    }
    pub fn settled(&self, limit: usize) -> Result<Vec<Record>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Settled(limit));
        }
        self.engine()?.settled(limit)
    }
    pub fn find_by_url(&self, url: &str) -> Result<Vec<Record>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::FindByUrl(url.to_owned()));
        }
        self.engine()?.find_by_url(url)
    }
    pub fn queue_waiting(&self, q: QueueId) -> Result<Vec<Record>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::QueueWaiting(q));
        }
        self.engine()?.queue_waiting(q)
    }
    pub fn queues(&self) -> Result<Vec<Queue>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Queues);
        }
        self.engine()?.queues()
    }
    pub fn queue(&self, id: QueueId) -> Result<Queue, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Queue(id));
        }
        self.engine()?.queue(id)
    }
    pub fn create_queue(&self, name: &str, max_active: usize) -> Result<Queue, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::CreateQueue(name.to_owned(), max_active));
        }
        self.engine()?.create_queue(name, max_active)
    }
    pub fn update_queue(
        &self,
        id: QueueId,
        name: &str,
        max_active: usize,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::UpdateQueue(id, name.to_owned(), max_active));
        }
        self.engine()?.update_queue(id, name, max_active)
    }
    pub fn set_queue_schedule(&self, id: QueueId, s: &Schedule) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetQueueSchedule(id, s.to_owned()));
        }
        self.engine()?.set_queue_schedule(id, s)
    }
    pub fn set_queue_running(&self, id: QueueId, running: bool) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetQueueRunning(id, running));
        }
        self.engine()?.set_queue_running(id, running)
    }
    pub fn delete_queue(&self, id: QueueId) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::DeleteQueue(id));
        }
        self.engine()?.delete_queue(id)
    }
    pub fn assign_queue(&self, ids: &[DownloadId], q: Option<QueueId>) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::AssignQueue(ids.to_owned(), q));
        }
        self.engine()?.assign_queue(ids, q)
    }
    pub fn reorder_queue(&self, q: QueueId, ids: &[DownloadId]) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::ReorderQueue(q, ids.to_owned()));
        }
        self.engine()?.reorder_queue(q, ids)
    }
    pub fn set_category(&self, id: DownloadId, category: Option<&str>) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetCategory(id, category.map(ToOwned::to_owned)));
        }
        self.engine()?.set_category(id, category)
    }
    pub fn set_note(&self, id: DownloadId, note: Option<&str>) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetNote(id, note.map(ToOwned::to_owned)));
        }
        self.engine()?.set_note(id, note)
    }
    pub fn mark_deleting(&self, id: DownloadId, with_file: bool) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::MarkDeleting(id, with_file));
        }
        self.engine()?.mark_deleting(id, with_file)
    }
    pub fn undo_deleting(&self, id: DownloadId) -> Result<bool, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::UndoDeleting(id));
        }
        self.engine()?.undo_deleting(id)
    }
    pub fn deleting_before(&self, before: i64) -> Result<Vec<(Record, bool)>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::DeletingBefore(before));
        }
        self.engine()?.deleting_before(before)
    }
    pub fn is_deleting(&self, id: DownloadId) -> Result<bool, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::IsDeleting(id));
        }
        self.engine()?.is_deleting(id)
    }
    pub fn set_status(
        &self,
        id: DownloadId,
        status: Status,
        error: Option<&str>,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetStatus(id, status, error.map(ToOwned::to_owned)));
        }
        self.engine()?.set_status(id, status, error)
    }
    pub fn set_failure(
        &self,
        id: DownloadId,
        status: Status,
        error: Option<&str>,
        code: Option<Code>,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetFailure(
                id,
                status,
                error.map(ToOwned::to_owned),
                code,
            ));
        }
        self.engine()?.set_failure(id, status, error, code)
    }
    pub fn mark_needs_link(&self, id: DownloadId, why: &str) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::MarkNeedsLink(id, why.to_owned()));
        }
        self.engine()?.mark_needs_link(id, why)
    }
    pub fn set_url(&self, id: DownloadId, url: &str) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetUrl(id, url.to_owned()));
        }
        self.engine()?.set_url(id, url)
    }
    pub fn set_settings(
        &self,
        id: DownloadId,
        settings: &DownloadSettings,
        connections: usize,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetSettings(id, settings.to_owned(), connections));
        }
        self.engine()?.set_settings(id, settings, connections)
    }
    pub fn host(&self, host: &str) -> Result<Option<HostProfile>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Host(host.to_owned()));
        }
        self.engine()?.host(host)
    }
    pub fn hosts(&self) -> Result<Vec<HostProfile>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Hosts);
        }
        self.engine()?.hosts()
    }
    pub fn put_host(&self, p: &HostProfile) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::PutHost(p.to_owned()));
        }
        self.engine()?.put_host(p)
    }
    pub fn forget_host(&self, host: &str) -> Result<bool, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::ForgetHost(host.to_owned()));
        }
        self.engine()?.forget_host(host)
    }
    pub fn update_progress(
        &self,
        id: DownloadId,
        downloaded: u64,
        size: Option<u64>,
        name: Option<&str>,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::UpdateProgress(
                id,
                downloaded,
                size,
                name.map(ToOwned::to_owned),
            ));
        }
        self.engine()?.update_progress(id, downloaded, size, name)
    }
    pub fn forget_size(&self, id: DownloadId) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::ForgetSize(id));
        }
        self.engine()?.forget_size(id)
    }
    pub fn finish(
        &self,
        id: DownloadId,
        path: &Path,
        size: u64,
        sha256: &str,
        checks: &[Check],
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Finish(
                id,
                path.to_owned(),
                size,
                sha256.to_owned(),
                checks.to_owned(),
            ));
        }
        self.engine()?.finish(id, path, size, sha256, checks)
    }
    pub(crate) fn finish_with_metadata(
        &self,
        id: DownloadId,
        out: &crate::download::Outcome,
        meta: FinishMetadata,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Complete(
                id,
                out.path.clone(),
                out.size,
                out.sha256.clone(),
                out.checks.clone(),
                Box::new(meta),
            ));
        }
        self.engine()?.complete(
            id,
            &out.path,
            out.size,
            &out.sha256,
            &out.checks,
            Some(meta),
        )
    }
    pub fn set_location(
        &self,
        id: DownloadId,
        dir: &Path,
        name: Option<&str>,
        path: Option<&Path>,
    ) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetLocation(
                id,
                dir.to_owned(),
                name.map(ToOwned::to_owned),
                path.map(ToOwned::to_owned),
            ));
        }
        self.engine()?.set_location(id, dir, name, path)
    }
    pub fn set_pending_name(&self, id: DownloadId, name: Option<&str>) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetPendingName(id, name.map(ToOwned::to_owned)));
        }
        self.engine()?.set_pending_name(id, name)
    }
    pub fn add_check(&self, id: DownloadId, check: &Check) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::AddCheck(id, check.to_owned()));
        }
        self.engine()?.add_check(id, check)
    }
    pub fn prepare_redownload(&self, id: DownloadId, old: Option<&Path>) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::PrepareRedownload(id, old.map(ToOwned::to_owned)));
        }
        self.engine()?.prepare_redownload(id, old)
    }
    pub fn clear_replaces(&self, id: DownloadId) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::ClearReplaces(id));
        }
        self.engine()?.clear_replaces(id)
    }
    pub fn remove(&self, id: DownloadId) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Remove(id));
        }
        self.engine()?.remove(id)
    }
    pub fn recover(&self) -> Result<usize, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Recover);
        }
        self.engine()?.recover()
    }
    pub fn log(&self, id: DownloadId, kind: &str, detail: Option<&str>) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::Log(
                id,
                kind.to_owned(),
                detail.map(ToOwned::to_owned),
            ));
        }
        self.engine()?.log(id, kind, detail)
    }
    pub fn setting<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        if let Some(client) = &self.client {
            return Ok(client
                .call::<Option<serde_json::Value>>(Request::Setting(key.to_owned()))?
                .and_then(|v| serde_json::from_value(v).ok()));
        }
        self.engine()?.setting(key)
    }
    pub fn settings_with_prefix<T: serde::de::DeserializeOwned>(
        &self,
        prefix: &str,
    ) -> Result<Vec<T>, StoreError> {
        if let Some(client) = &self.client {
            return Ok(client
                .call::<Vec<serde_json::Value>>(Request::SettingsWithPrefix(prefix.to_owned()))?
                .into_iter()
                .filter_map(|v| serde_json::from_value(v).ok())
                .collect());
        }
        self.engine()?.settings_with_prefix(prefix)
    }
    pub fn remove_setting(&self, key: &str) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::RemoveSetting(key.to_owned()));
        }
        self.engine()?.remove_setting(key)
    }
    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<(), StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::SetSetting(
                key.to_owned(),
                serde_json::to_value(value).map_err(std::io::Error::other)?,
            ));
        }
        self.engine()?.set_setting(key, value)
    }
    pub fn history(&self, id: DownloadId) -> Result<Vec<LogEntry>, StoreError> {
        if let Some(client) = &self.client {
            return client.call(Request::History(id));
        }
        self.engine()?.history(id)
    }
}

/// Uygulama ve CLI'nin ortak veritabanı yolu (Tauri'nin `app_data_dir` kuralıyla aynı):
/// macOS `~/Library/Application Support/<kimlik>`, Linux `$XDG_DATA_HOME` veya
/// `~/.local/share/<kimlik>`, Windows `%APPDATA%\<kimlik>`. `AKIS_DB` ortam değişkeni önceliklidir;
/// programın yanında taşınabilir veri klasörü varsa veritabanı oradadır (P04).
pub fn default_db_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AKIS_DB") {
        return Some(PathBuf::from(p));
    }
    if let Some(d) = portable_dir() {
        return Some(d.join("akis.fjall"));
    }
    let base = if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    }?;
    Some(base.join(APP_ID).join("akis.fjall"))
}

/// Paket kimliği; `apps/desktop/src-tauri/tauri.conf.json` ile aynı olmalıdır.
pub const APP_ID: &str = "local.akis.downloads";

/// Taşınabilir kip (P04): programın yanında bu adda bir klasör varsa bütün veriler oradadır.
pub const PORTABLE_DIR: &str = "akis-data";

/// Çalışan programın yanındaki taşınabilir veri klasörü. `AKIS_DB` verilmişse (testler) yok sayılır.
pub fn portable_dir() -> Option<PathBuf> {
    if std::env::var_os("AKIS_DB").is_some() {
        return None;
    }
    // AppImage geçici bir bağlama noktasından çalışır; asıl dosyanın yolu `APPIMAGE`'dadır.
    #[cfg(target_os = "linux")]
    if let Some(a) = std::env::var_os("APPIMAGE") {
        return portable_dir_for(Path::new(&a));
    }
    portable_dir_for(&std::env::current_exe().ok()?)
}

/// Programın bulunduğu klasör: macOS'ta `.app` paketinin yanı, diğerlerinde çalıştırılabilir
/// dosyanın klasörü. Orada `akis-data` klasörü varsa onu döndürür.
pub fn portable_dir_for(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    // `X.app/Contents/MacOS/akis-desktop` → `X.app`'in yanı.
    let base = match (dir.file_name(), dir.parent()) {
        (Some(m), Some(contents))
            if m == "MacOS"
                && contents.file_name().is_some_and(|c| c == "Contents")
                && contents
                    .parent()
                    .and_then(Path::extension)
                    .is_some_and(|e| e == "app") =>
        {
            contents.parent()?.parent()?
        }
        _ => dir,
    };
    let d = base.join(PORTABLE_DIR);
    d.is_dir().then_some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_dir_is_found_next_to_the_program() {
        let fixture = crate::test_support::fixture("portable");
        let root = fixture.path().to_path_buf();
        let mac = root.join("Akış.app/Contents/MacOS");
        std::fs::create_dir_all(&mac).unwrap();
        assert_eq!(portable_dir_for(&mac.join("akis-desktop")), None);
        std::fs::create_dir_all(root.join(PORTABLE_DIR)).unwrap();
        assert_eq!(
            portable_dir_for(&mac.join("akis-desktop")),
            Some(root.join(PORTABLE_DIR))
        );
        // Windows / Linux: çalıştırılabilir dosyanın yanı.
        assert_eq!(
            portable_dir_for(&root.join("akis-desktop.exe")),
            Some(root.join(PORTABLE_DIR))
        );
        // Paketin içindeki klasör sayılmaz.
        assert_eq!(portable_dir_for(&root.join("baska/akis")), None);
    }

    /// Uygulama kapanırken yeniden açılırsa: kilit birazdan boşalır, iletişim noktası hiç gelmez.
    #[test]
    fn reopening_waits_for_the_closing_owner() {
        let fixture = crate::test_support::fixture("reopen");
        let dir = fixture.path().join("profil");
        let id = {
            let store = Store::open(&dir).unwrap();
            store
                .insert(&new("https://example.com/a"), Status::Paused)
                .unwrap()
                .id
        };
        let lock = ipc::claim(&dir).unwrap().unwrap();
        let closing = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(lock);
        });
        let store = Store::open(&dir).unwrap();
        closing.join().unwrap();
        assert!(store.local.is_some());
        assert_eq!(store.get(id).unwrap().url, "https://example.com/a");
    }

    /// Sahibi giden süreç depoyu devralır: yazdığı durur, sonra açılan süreç ona bağlanır.
    #[test]
    fn a_client_takes_over_when_the_owner_leaves() {
        let fixture = crate::test_support::fixture("takeover");
        let dir = fixture.path().join("profil");
        let owner = Store::open(&dir).unwrap();
        let first = (owner.insert(&new("https://h/bir"), Status::Paused).unwrap()).id;
        let client = Store::open(&dir).unwrap();
        assert!(client.local.is_none());
        drop(owner);
        let second = (client
            .insert(&new("https://h/iki"), Status::Paused)
            .unwrap())
        .id;
        client.confirm().unwrap();
        assert_eq!([first, second], [1, 2]);
        let late = Store::open(&dir).unwrap();
        assert!(late.local.is_none());
        assert_eq!(late.list().unwrap().len(), 2);
        drop((late, client));
        assert_eq!(Store::open(&dir).unwrap().list().unwrap().len(), 2);
    }

    /// Sahip kapanırken açılan ve okuyan süreç hata görmez.
    #[test]
    fn reopening_while_the_owner_closes_never_fails() {
        let fixture = crate::test_support::fixture("handover");
        let dir = fixture.path().join("profil");
        let mut store = Store::open(&dir).unwrap();
        let id = (store.insert(&new("https://h/bir"), Status::Paused).unwrap()).id;
        for i in 0..40u64 {
            let closing = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_micros(i * 50));
                drop(store);
            });
            store = Store::open(&dir).unwrap();
            for _ in 0..20 {
                assert_eq!(store.get(id).unwrap().url, "https://h/bir");
            }
            closing.join().unwrap();
        }
    }

    fn new(url: &str) -> NewDownload {
        NewDownload {
            url: url.into(),
            dir: "/tmp/a".into(),
            connections: 8,
            ..Default::default()
        }
    }

    /// Günlük büyüyünce kayıtlar tabloya iner ve günlük küçülür; hiçbir kayıt ve olay eksilmez,
    /// tablodakiyle günlükteki birleşir. Yarıda bırakılan (ansızın kapanan) depo da böyle açılır.
    #[test]
    fn a_long_journal_is_folded_without_losing_records() {
        let fixture = crate::test_support::fixture("journal");
        let dir = fixture.path().join("profil");
        let journals = |dir: &Path| {
            let all = std::fs::read_dir(dir.join(engine::DATA)).unwrap();
            all.map(|e| e.unwrap())
                .filter(|e| e.path().extension().is_some_and(|x| x == "jnl"))
                .map(|e| e.metadata().unwrap().len())
                .sum::<u64>()
        };
        let mut copy = None;
        let ids: Vec<i64> = {
            let s = Store::open(&dir).unwrap();
            let ids: Vec<i64> = (0..40)
                .map(|i| {
                    let d = NewDownload {
                        note: Some("n".repeat(9000)),
                        ..new(&format!("https://example.com/{i}"))
                    };
                    s.insert(&d, Status::Running).unwrap().id
                })
                .collect();
            for round in 0..8u64 {
                for id in &ids {
                    s.update_progress(*id, round * 1000 + *id as u64, Some(99_999), None)
                        .unwrap();
                }
                // Aktarma sürerken alınan görüntü: elektrik kesilmiş gibi.
                if round == 5 {
                    let to = fixture.path().join("kopya");
                    copy_dir(&dir, &to);
                    copy = Some(to);
                }
            }
            s.remove(ids[0]).unwrap();
            ids
        };
        for _ in 0..3 {
            let s = Store::open(&dir).unwrap();
            assert_eq!(s.list().unwrap().len(), ids.len() - 1);
            for id in &ids[1..] {
                assert_eq!(s.get(*id).unwrap().downloaded, 7000 + *id as u64);
                assert!(!s.history(*id).unwrap().is_empty());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // 320 değişiklik × 9 KB ≈ 3 MB yazıldı.
        let left = journals(&dir);
        assert!(left < 2_000_000, "günlük {left} bayt");
        let s = Store::open(&copy.unwrap()).unwrap();
        for id in &ids {
            assert_eq!(s.get(*id).unwrap().downloaded, 5000 + *id as u64);
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir(to).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(to, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let kind = e.file_type().unwrap();
            if kind.is_dir() {
                copy_dir(&e.path(), &to.join(e.file_name()));
            } else if kind.is_file() {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    #[test]
    fn pages_follow_the_full_list_order() {
        let fixture = crate::test_support::fixture("pages");
        let path = fixture.path().join("veri.db");
        let s = Store::open(&path).unwrap();
        for i in 0..23 {
            s.insert(&new(&format!("https://a/{i}")), Status::Done)
                .unwrap();
        }
        // Aynı zaman damgalı kayıtlar: sıra kimlikle bozulmamalı.
        s.engine().unwrap().fixture_times();
        let deleted = s.list().unwrap()[5].id;
        s.mark_deleting(deleted, false).unwrap();
        let full: Vec<_> = s.list().unwrap().into_iter().map(|r| r.id).collect();
        let mut paged = Vec::new();
        let mut after = None;
        loop {
            let page = s.list_page(after, 5).unwrap();
            paged.extend(page.iter().map(|r| r.id));
            let Some(last) = page.last() else { break };
            if page.len() < 5 {
                break;
            }
            after = Some((last.created_at, last.id));
        }
        assert_eq!(full.len(), 22);
        assert_eq!(paged, full);
    }

    #[test]
    fn panel_lists_running_first_and_latest_settled() {
        let fixture = crate::test_support::fixture("panel");
        let path = fixture.path().join("veri.db");
        let s = Store::open(&path).unwrap();
        let q = s.insert(&new("https://a/q"), Status::Queued).unwrap().id;
        let r = s.insert(&new("https://a/r"), Status::Running).unwrap().id;
        let q2 = s.insert(&new("https://a/q2"), Status::Queued).unwrap().id;
        let d1 = s.insert(&new("https://a/d1"), Status::Done).unwrap().id;
        let f = s.insert(&new("https://a/f"), Status::Failed).unwrap().id;
        let d2 = s.insert(&new("https://a/d2"), Status::Done).unwrap().id;
        let gone = s
            .insert(&new("https://a/gone"), Status::Running)
            .unwrap()
            .id;
        s.engine().unwrap().fixture_times();
        s.mark_deleting(gone, false).unwrap();
        let (active, total) = s.active(2).unwrap();
        assert_eq!(total, 3);
        assert_eq!(active.iter().map(|r| r.id).collect::<Vec<_>>(), [r, q]);
        let (active, _) = s.active(10).unwrap();
        assert_eq!(active.iter().map(|r| r.id).collect::<Vec<_>>(), [r, q, q2]);
        let settled: Vec<_> = s.settled(2).unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(settled, [d2, f]);
        assert!(!settled.contains(&d1));
    }

    #[test]
    fn lifecycle_and_history() {
        let s = Store::in_memory().unwrap();
        let r = s.insert(&new("https://h/f.zip"), Status::Running).unwrap();
        assert_eq!(r.status, Status::Running);
        s.update_progress(r.id, 500, Some(1000), Some("f.zip"))
            .unwrap();
        s.update_progress(r.id, 700, None, None).unwrap();
        let mid = s.get(r.id).unwrap();
        assert_eq!(
            (mid.downloaded, mid.size, mid.name.as_deref()),
            (700, Some(1000), Some("f.zip"))
        );
        s.finish(r.id, Path::new("/tmp/a/f (1).zip"), 1000, "ab", &[])
            .unwrap();
        let done = s.get(r.id).unwrap();
        assert_eq!(done.status, Status::Done);
        assert_eq!(done.name.as_deref(), Some("f (1).zip"));
        assert!(done.finished_at.is_some());
        let kinds: Vec<String> = s
            .history(r.id)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds, ["added", "done"]);
        s.remove(r.id).unwrap();
        assert!(matches!(s.get(r.id), Err(StoreError::NotFound(_))));
        assert!(
            s.history(r.id).unwrap().is_empty(),
            "olaylar kayıtla silinmeli"
        );
    }

    #[test]
    fn attempts_and_active_time_follow_status_changes() {
        let s = Store::in_memory().unwrap();
        let q = s.insert(&new("https://h/q"), Status::Queued).unwrap();
        assert_eq!((q.started_at, q.active_ms), (None, 0));
        let r = s.insert(&new("https://h/r"), Status::Running).unwrap();
        let first = r.started_at.expect("çalışarak eklenen başlamış sayılır");
        std::thread::sleep(std::time::Duration::from_millis(40));
        s.set_status(r.id, Status::Paused, None).unwrap();
        let p = s.get(r.id).unwrap();
        assert!(p.active_ms >= 35, "{}", p.active_ms);
        assert_eq!(p.started_at, Some(first));
        // Durum değişmeyen güncelleme süreyi bozmaz.
        s.set_status(r.id, Status::Paused, Some("x")).unwrap();
        assert_eq!(s.get(r.id).unwrap().active_ms, p.active_ms);
        std::thread::sleep(std::time::Duration::from_millis(15));
        s.set_status(r.id, Status::Running, None).unwrap();
        let again = s.get(r.id).unwrap();
        assert!(again.started_at.unwrap() > first);
        std::thread::sleep(std::time::Duration::from_millis(40));
        s.finish(r.id, Path::new("/tmp/r"), 1, "x", &[]).unwrap();
        let done = s.get(r.id).unwrap();
        // Duraklatılmış aralık sayılmaz.
        assert!(done.active_ms >= p.active_ms + 35, "{}", done.active_ms);
        assert!(done.active_ms < p.active_ms + 1000);
    }

    #[test]
    fn recover_pauses_interrupted_downloads_only() {
        let s = Store::in_memory().unwrap();
        let a = s.insert(&new("https://h/a"), Status::Running).unwrap();
        let b = s.insert(&new("https://h/b"), Status::Paused).unwrap();
        let c = s.insert(&new("https://h/c"), Status::Running).unwrap();
        s.finish(c.id, Path::new("/tmp/c"), 1, "x", &[]).unwrap();
        assert_eq!(s.recover().unwrap(), 1);
        assert_eq!(s.get(a.id).unwrap().status, Status::Paused);
        assert!(s.get(a.id).unwrap().error.is_some());
        assert_eq!(s.get(b.id).unwrap().status, Status::Paused);
        assert_eq!(s.get(c.id).unwrap().status, Status::Done);
        assert_eq!(s.recover().unwrap(), 0);
    }

    #[test]
    fn settings_round_trip_and_overwrite() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.setting::<Vec<u32>>("x").unwrap(), None);
        s.set_setting("x", &vec![1u32, 2]).unwrap();
        s.set_setting("x", &vec![3u32]).unwrap();
        assert_eq!(s.setting::<Vec<u32>>("x").unwrap(), Some(vec![3]));
        // Biçimi değişmiş eski değer hata değil, yok sayılır.
        assert_eq!(s.setting::<String>("x").unwrap(), None);
    }

    #[test]
    fn settings_links_and_host_profiles() {
        let s = Store::in_memory().unwrap();
        let mut d = new("https://h/a");
        d.settings.mirrors = vec!["https://m/a".into()];
        let r = s.insert(&d, Status::Running).unwrap();
        assert_eq!(r.settings.mirrors, ["https://m/a"]);
        s.mark_needs_link(r.id, "süresi doldu").unwrap();
        let w = s.get(r.id).unwrap();
        assert!(w.needs_link && w.status == Status::Paused);
        s.set_url(r.id, "https://h/b").unwrap();
        let w = s.get(r.id).unwrap();
        assert!(!w.needs_link);
        assert_eq!(w.url, "https://h/b");
        s.set_settings(r.id, &Default::default(), 3).unwrap();
        let w = s.get(r.id).unwrap();
        assert!(w.settings.is_empty());
        assert_eq!(w.connections, 3);

        assert_eq!(s.host("ex.com").unwrap(), None);
        s.put_host(&HostProfile {
            host: "Ex.com".into(),
            max_connections: Some(2),
            proven_connections: Some(16),
            best_connections: Some(12),
            ..Default::default()
        })
        .unwrap();
        let h = s.host("EX.COM").unwrap().unwrap();
        assert_eq!(h.max_connections, Some(2));
        assert_eq!(h.proven_connections, Some(16));
        assert_eq!(h.best_connections, Some(12));
        assert_eq!(s.hosts().unwrap().len(), 1);
        assert!(s.forget_host("ex.com").unwrap());
        assert!(s.hosts().unwrap().is_empty());
    }

    #[test]
    fn queue_order_assignment_and_deletion() {
        let s = Store::in_memory().unwrap();
        let mut d = new("https://h/a");
        d.queue_id = Some(MAIN_QUEUE);
        let a = s.insert(&d, Status::Queued).unwrap();
        d.url = "https://h/b".into();
        let b = s.insert(&d, Status::Queued).unwrap();
        let c = s.insert(&new("https://h/c"), Status::Paused).unwrap();
        assert_eq!(
            (a.queue_pos, b.queue_pos, c.queue_pos),
            (Some(1), Some(2), None)
        );
        let u = s.create_queue("Gece", 2).unwrap();
        s.assign_queue(&[c.id, a.id], Some(u.id)).unwrap();
        let order = |q| -> Vec<DownloadId> {
            s.queue_waiting(q)
                .unwrap()
                .into_iter()
                .map(|r| r.id)
                .collect()
        };
        assert_eq!(order(u.id), [c.id, a.id]);
        s.reorder_queue(u.id, &[a.id]).unwrap();
        assert_eq!(order(u.id), [a.id, c.id]);
        s.delete_queue(u.id).unwrap();
        assert_eq!(order(MAIN_QUEUE), [b.id, a.id, c.id], "ana kuyruğun sonuna");
        s.delete_queue(MAIN_QUEUE).unwrap();
        assert!(s.queue(MAIN_QUEUE).is_ok(), "yerleşik silinmez");

        s.mark_deleting(b.id, true).unwrap();
        assert!(s.list().unwrap().iter().all(|r| r.id != b.id));
        assert!(s.find_by_url("https://h/b").unwrap().is_empty());
        assert!(s.deleting_before(i64::MAX).unwrap()[0].1);
        assert!(s.undo_deleting(b.id).unwrap());
        assert!(!s.undo_deleting(b.id).unwrap());
    }

    #[test]
    fn list_is_newest_first() {
        let s = Store::in_memory().unwrap();
        let a = s.insert(&new("https://h/a"), Status::Queued).unwrap();
        let b = s.insert(&new("https://h/b"), Status::Queued).unwrap();
        let ids: Vec<_> = s.list().unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, [b.id, a.id]);
    }

    #[test]
    fn native_reopen_all_keys() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("p");
        let a = Store::open(&path).unwrap();
        let q = a.create_queue("Q", 5).unwrap();
        let mut spec = new("https://a/a");
        spec.queue_id = Some(q.id);
        let r = a.insert(&spec, Status::Running).unwrap();
        a.update_progress(r.id, 115, Some(300), None).unwrap();
        a.put_host(&HostProfile {
            host: "test".into(),
            ..Default::default()
        })
        .unwrap();
        a.set_setting("k", &vec![1, 2, 3]).unwrap();
        a.mark_deleting(r.id, true).unwrap();
        drop(a);
        let b = Store::open(&path).unwrap();
        assert!(b.list().unwrap().is_empty());
        assert!(b.undo_deleting(r.id).unwrap());
        assert_eq!(b.hosts().unwrap().len(), 1);
        assert_eq!(b.setting::<Vec<i32>>("k").unwrap().unwrap(), vec![1, 2, 3]);
        assert_eq!(b.recover().unwrap(), 1);
        assert_eq!(b.get(r.id).unwrap().downloaded, 115);
        assert_eq!(b.history(r.id).unwrap().len(), 2);
        assert_eq!(b.queue_waiting(q.id).unwrap()[0].id, r.id);
        b.remove(r.id).unwrap();
        drop(b);
        let c = Store::open(&path).unwrap();
        assert!(c.history(r.id).unwrap().is_empty());
        assert!(c.list().unwrap().is_empty());
    }
    #[test]
    fn native_never_converts_an_existing_file() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("akis.db");
        std::fs::write(&path, b"existing").unwrap();
        assert!(Store::open(&path).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"existing");
    }
    #[test]
    fn secondary_writes_seen_by_primary_on_long_paths() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a".repeat(140));
        let a = Store::open(&path).unwrap();
        let b = Store::open(&path).unwrap();
        assert!(b.client.is_some());
        let r = b.insert(&new("https://a/1"), Status::Running).unwrap();
        assert_eq!(a.get(r.id).unwrap(), r);
        a.set_note(r.id, Some("ok")).unwrap();
        assert_eq!(b.get(r.id).unwrap().note.as_deref(), Some("ok"));
    }
    #[test]
    fn failed_queue_change_does_not_mutate_the_first_item() {
        let a = Store::in_memory().unwrap();
        let r = a.insert(&new("https://a/1"), Status::Paused).unwrap();
        assert!(a.assign_queue(&[r.id, 994], Some(MAIN_QUEUE)).is_err());
        assert_eq!(a.get(r.id).unwrap().queue_id, None);
    }

    #[test]
    fn existing_sqlite_cannot_silently_be_replaced_with_an_empty_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("akis.db");
        std::fs::write(&legacy, b"test fixture").unwrap();
        let path = tmp.path().join("akis.fjall");
        assert!(Store::open(&path).is_err());
        assert!(!path.join(engine::DATA).exists());
        assert_eq!(std::fs::read(legacy).unwrap(), b"test fixture");
    }

    #[test]
    fn completion_is_one_durable_change_for_owner_and_client()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::manager::protocol_cache::{
            HOST_PROTOCOLS_KEY, HostProtocolProfile, HttpProtocol,
        };
        use crate::manager::{SYNC_STAMPS_KEY, throttle::QUOTA_LEDGER_KEY};
        use std::collections::HashMap;
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("akis.fjall");
        let owner = Store::open(&dir)?;
        let client = Store::open(&dir)?;
        for (i, s) in [&owner, &client].into_iter().enumerate() {
            let host = format!("files-{i}.invalid");
            let job = s.insert(&new(&format!("https://{host}/test.zip")), Status::Running)?;
            if i == 0 {
                s.set_category(job.id, Some("manual"))?;
            }
            let outcome = crate::download::Outcome {
                path: tmp.path().join("test.zip"),
                size: 400,
                received: 400,
                sha256: "0".repeat(64),
                checks: vec![],
                etag: Some(format!("tag{i}")),
                last_modified: None,
            };
            let meta = |ledger: &str| FinishMetadata {
                stamp: crate::download::SyncStamp {
                    etag: outcome.etag.clone(),
                    size: Some(400),
                    last_modified: None,
                },
                host: Some(HostProfile {
                    host: host.clone(),
                    ttfb_ms: Some(40),
                    ..Default::default()
                }),
                protocol: Some(HostProtocolProfile {
                    host: host.clone(),
                    negotiated: HttpProtocol::Http2,
                    preferred: HttpProtocol::Http2,
                    alt_svc: vec![],
                    h3_failures: 0,
                    updated_at: 42,
                    h3_failed_at: None,
                }),
                ledger: Some(ledger.into()),
                category: Some("archive".into()),
            };
            assert!(
                s.finish_with_metadata(job.id, &outcome, meta("invalid"))
                    .is_err()
            );
            assert_eq!(owner.get(job.id)?.status, Status::Running);
            assert_eq!(owner.history(job.id)?.len(), 1);
            assert!(owner.host(&host)?.is_none());
            s.finish_with_metadata(
                job.id,
                &outcome,
                meta(&format!("[{{\"at_ms\":42,\"bytes\":{}}}]", (i + 1) * 400)),
            )?;
        }
        drop(client);
        drop(owner);
        let check = Store::open(&dir)?;
        let stamps = check
            .setting::<HashMap<i64, crate::download::SyncStamp>>(SYNC_STAMPS_KEY)?
            .unwrap();
        let profiles = check
            .setting::<HashMap<String, HostProtocolProfile>>(HOST_PROTOCOLS_KEY)?
            .unwrap();
        let ledger = check
            .setting::<serde_json::Value>(QUOTA_LEDGER_KEY)?
            .unwrap();
        assert_eq!(ledger[0]["bytes"], 800);
        for i in 0..2 {
            let id = i + 1;
            let host = format!("files-{i}.invalid");
            assert_eq!(stamps[&id].etag, Some(format!("tag{i}")));
            assert_eq!(profiles[&host].negotiated, HttpProtocol::Http2);
            assert_eq!(check.host(&host)?.unwrap().ttfb_ms, Some(40));
            let record = check.get(id)?;
            assert_eq!(record.status, Status::Done);
            assert_eq!(record.downloaded, 400);
            assert_eq!(
                record.category.as_deref(),
                Some(if i == 0 { "manual" } else { "archive" })
            );
            assert_eq!(
                check
                    .history(id)?
                    .iter()
                    .map(|r| r.kind.clone())
                    .collect::<Vec<_>>(),
                ["added", "done"]
            );
        }
        Ok(())
    }

    /// Beklemeden eklenen kayıt hemen görünür, sonrakilerle sırası bozulmaz ve `confirm`
    /// dönünce yeniden açılışta yerindedir. İkinci süreçte de aynı.
    #[test]
    fn a_record_added_without_waiting_is_kept_once_confirmed() -> Result<(), StoreError> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("akis.db");
        let owner = Store::open(&dir)?;
        // Windows'ta kayıt eşitlemeyi beklemez, aygıtına güvenilmez.
        assert_eq!(owner.device().is_some(), cfg!(unix));
        let first = owner.insert_soon(&new("https://h/bir"), Status::Running)?;
        assert_eq!(owner.get(first.id)?.url, "https://h/bir");
        owner.set_status(first.id, Status::Paused, None)?;
        let second = owner.insert_soon(&new("https://h/iki"), Status::Running)?;
        owner.confirm()?;
        let client = Store {
            path: Some(dir.clone()),
            local: None,
            client: ipc::Client::connect(&dir)?,
            _listener: None,
        };
        let third = client.insert_soon(&new("https://h/uc"), Status::Queued)?;
        client.confirm()?;
        assert_eq!([first.id, second.id, third.id], [1, 2, 3]);
        drop(client);
        drop(owner);
        let again = Store::open(&dir)?;
        for (id, status) in [
            (1, Status::Paused),
            (2, Status::Running),
            (3, Status::Queued),
        ] {
            assert_eq!(again.get(id)?.status, status);
            assert_eq!(again.history(id)?[0].kind, "added");
        }
        let memory = Store::in_memory()?;
        memory.insert_soon(&new("https://h/x"), Status::Running)?;
        memory.confirm()?;
        assert_eq!(memory.device(), None);
        Ok(())
    }
}
