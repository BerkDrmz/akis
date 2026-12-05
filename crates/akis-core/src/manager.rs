//! İndirme yöneticisi: listeyi depoda tutar, her indirmeyi kendi tokio görevinde çalıştırır,
//! değişiklikleri tek bir yayın kanalından bildirir. Arayüz ve CLI yalnızca bunu kullanır.
//!
//! `add` ve `resume` bir tokio çalışma zamanı içinden çağrılmalıdır (görev başlatırlar).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{broadcast, watch};

use crate::download::{self, DownloadError, DownloadOptions, Progress};
use crate::net::{NetError, Network, NetworkConfig};
use crate::state::{DownloadId, NewDownload, Record, Status, Store, StoreError};
use crate::storage::PART_SUFFIX;

/// İlerleme veritabanına en çok bu sıklıkta yazılır (gerçek devam durumu yan dosyadadır).
const SAVE_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Default)]
pub struct AddRequest {
    pub url: String,
    /// Boşsa yöneticinin varsayılan klasörü.
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
    pub connections: Option<usize>,
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Event {
    /// Kayıt eklendi veya durumu değişti; arayüz kaydı olduğu gibi yerine koyar.
    Updated {
        record: Record,
    },
    /// Canlı ilerleme (saniyede en çok 4 kez).
    Progress {
        id: DownloadId,
        downloaded: u64,
        total: Option<u64>,
        bps: f64,
        connections: usize,
        name: Option<String>,
    },
    Removed {
        id: DownloadId,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ManagerError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{0}")]
    Refused(String),
    #[error("bu indirme zaten sürüyor")]
    Busy,
    #[error("bu indirme başka bir Akış sürecinde (uygulama veya CLI) sürüyor")]
    ElsewhereRunning,
    #[error("tamamlanmış indirme sürdürülemez")]
    Finished,
    #[error(transparent)]
    Net(#[from] NetError),
}

pub struct Manager {
    store: Arc<Store>,
    default_dir: PathBuf,
    active: Mutex<HashMap<DownloadId, Arc<AtomicBool>>>,
    events: broadcast::Sender<Event>,
    /// Şifresiz HTTP'ye izin (varsayılan kapalı; ayarlardan açılır).
    pub allow_insecure_http: AtomicBool,
    /// Veritabanının sahibi olan süreç bu kilidi tutar (`<db>.lock`, özel kilit).
    _owner: Option<std::fs::File>,
    /// Yeni başlayan indirmeler bu ağ ayarını kullanır; sürenler kendi kopyasıyla devam eder.
    network: RwLock<Network>,
}

/// Ayar tablosundaki anahtar.
pub const NETWORK_KEY: &str = "network";

impl Manager {
    /// Veritabanının sahibi olunabildiyse yarım kalmış "running" kayıtları duraklatılmışa çevirir.
    /// Aynı veritabanını kullanan başka bir Akış süreci (uygulama veya CLI) çalışıyorsa onun
    /// indirmelerine dokunulmaz.
    pub fn new(store: Arc<Store>, default_dir: PathBuf) -> Result<Arc<Self>, StoreError> {
        let owner = match store.path() {
            Some(db) => {
                let mut lock = db.as_os_str().to_owned();
                lock.push(".lock");
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(PathBuf::from(lock))?;
                f.try_lock().is_ok().then_some(f)
            }
            None => None,
        };
        if owner.is_some() || store.path().is_none() {
            store.recover()?;
        }
        let (events, _) = broadcast::channel(512);
        // Kayıtlı ayar bozuksa veya artık geçersizse varsayılanla açılır; uygulama açılmaz hale gelmez.
        let cfg: NetworkConfig = store.setting(NETWORK_KEY)?.unwrap_or_default();
        let network = Network::new(cfg).unwrap_or_default();
        Ok(Arc::new(Self {
            store,
            default_dir,
            active: Mutex::default(),
            events,
            allow_insecure_http: AtomicBool::new(false),
            _owner: owner,
            network: RwLock::new(network),
        }))
    }

    pub fn network(&self) -> Network {
        self.network.read().unwrap().clone()
    }

    /// Ağ ayarını denetler, kaydeder ve yeni indirmelere uygular.
    pub fn set_network(&self, cfg: NetworkConfig) -> Result<(), ManagerError> {
        let n = Network::new(cfg.clone())?;
        self.store.set_setting(NETWORK_KEY, &cfg)?;
        *self.network.write().unwrap() = n;
        Ok(())
    }

    /// Yalnızca bu süreç için (kaydetmeden) ağ ayarı; CLI seçenekleri için.
    pub fn override_network(&self, n: Network) {
        *self.network.write().unwrap() = n;
    }

    /// Bu süreç veritabanının sahibi mi (başka Akış süreci yok)?
    pub fn is_owner(&self) -> bool {
        self._owner.is_some() || self.store.path().is_none()
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn list(&self) -> Result<Vec<Record>, StoreError> {
        self.store.list()
    }

    pub fn is_active(&self, id: DownloadId) -> bool {
        self.active.lock().unwrap().contains_key(&id)
    }

    fn emit(&self, e: Event) {
        // Dinleyen yoksa hata döner; bu normal.
        let _ = self.events.send(e);
    }

    fn check_url(&self, raw: &str) -> Result<String, ManagerError> {
        let url = url::Url::parse(raw.trim())
            .map_err(|_| ManagerError::Refused("Geçersiz bağlantı.".into()))?;
        match url.scheme() {
            "https" => Ok(url.into()),
            "http" if self.allow_insecure_http.load(Ordering::Relaxed) => Ok(url.into()),
            "http" => Err(ManagerError::Refused(
                "Şifresiz HTTP varsayılan olarak kapalı; ayarlardan açılabilir.".into(),
            )),
            s => Err(ManagerError::Refused(format!("Desteklenmeyen şema: {s}"))),
        }
    }

    /// Kaydı oluşturur ve hemen başlatır.
    pub fn add(self: &Arc<Self>, req: AddRequest) -> Result<Record, ManagerError> {
        let url = self.check_url(&req.url)?;
        let rec = self.store.insert(
            &NewDownload {
                url,
                dir: req.dir.unwrap_or_else(|| self.default_dir.clone()),
                name: req.name.as_deref().and_then(crate::name::sanitize),
                connections: req.connections.unwrap_or(download::DEFAULT_CONNECTIONS),
                expected_sha256: req
                    .expected_sha256
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty()),
            },
            Status::Running,
        )?;
        self.emit(Event::Updated {
            record: rec.clone(),
        });
        self.launch(rec.clone());
        Ok(rec)
    }

    /// Duraklatılmış veya başarısız indirmeyi kaldığı yerden sürdürür.
    pub fn resume(self: &Arc<Self>, id: DownloadId) -> Result<Record, ManagerError> {
        if self.is_active(id) {
            return Err(ManagerError::Busy);
        }
        let rec = self.store.get(id)?;
        if rec.status == Status::Done {
            return Err(ManagerError::Finished);
        }
        // Sahip süreç açılışta yarım kalanları duraklatır; burada "running" görünüp bizde
        // olmayan kayıt başka bir süreçte çalışıyordur.
        if rec.status == Status::Running {
            return Err(ManagerError::ElsewhereRunning);
        }
        self.check_url(&rec.url)?;
        self.store.set_status(id, Status::Running, None)?;
        let rec = self.store.get(id)?;
        self.emit(Event::Updated {
            record: rec.clone(),
        });
        self.launch(rec.clone());
        Ok(rec)
    }

    /// Sürüyorsa durdurur; yan dosya kalır, sonra `resume` ile devam edilir.
    pub fn pause(&self, id: DownloadId) -> bool {
        match self.active.lock().unwrap().get(&id) {
            Some(c) => {
                c.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Listeden siler. `delete_partial` ise yarım `.akis.part` ve yan dosyası da silinir;
    /// tamamlanmış dosyaya asla dokunulmaz.
    pub fn remove(&self, id: DownloadId, delete_partial: bool) -> Result<(), ManagerError> {
        if self.is_active(id) {
            return Err(ManagerError::Busy);
        }
        let rec = self.store.get(id)?;
        if rec.status == Status::Running {
            return Err(ManagerError::ElsewhereRunning);
        }
        if delete_partial
            && rec.status != Status::Done
            && let Some(name) = &rec.name
        {
            let part = rec.dir.join(format!("{name}{PART_SUFFIX}"));
            let _ = std::fs::remove_file(part.with_extension("part.json"));
            let _ = std::fs::remove_file(part);
        }
        self.store.remove(id)?;
        self.emit(Event::Removed { id });
        Ok(())
    }

    fn launch(self: &Arc<Self>, rec: Record) {
        let id = rec.id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active.lock().unwrap().insert(id, cancel.clone());

        let mut opts = DownloadOptions::new(rec.url, rec.dir);
        opts.name = rec.name;
        opts.connections = rec.connections;
        opts.expected_sha256 = rec.expected_sha256;
        opts.allow_insecure_http = self.allow_insecure_http.load(Ordering::Relaxed);
        opts.network = self.network();

        let (tx, mut rx) = watch::channel(Progress::default());
        let me = self.clone();
        tokio::spawn(async move {
            let fwd = {
                let me = me.clone();
                tokio::spawn(async move {
                    let mut last: Option<Progress> = None;
                    let mut saved = Instant::now();
                    while rx.changed().await.is_ok() {
                        let p = rx.borrow_and_update().clone();
                        me.emit(Event::Progress {
                            id,
                            downloaded: p.downloaded,
                            total: p.total,
                            bps: p.bytes_per_sec,
                            connections: p.connections,
                            name: p.name.clone(),
                        });
                        if saved.elapsed() >= SAVE_EVERY {
                            let _ = me.store.update_progress(
                                id,
                                p.downloaded,
                                p.total,
                                p.name.as_deref(),
                            );
                            saved = Instant::now();
                        }
                        last = Some(p);
                    }
                    last
                })
            };
            let result = download::run(opts, Some(tx), cancel).await;
            // `tx` run ile düştü; son ilerleme sonuçtan önce işlenir.
            if let Ok(Some(p)) = fwd.await {
                let _ = me
                    .store
                    .update_progress(id, p.downloaded, p.total, p.name.as_deref());
            }
            let _ = match &result {
                Ok(o) => me.store.finish(id, &o.path, o.size, &o.sha256),
                Err(DownloadError::Paused) => me.store.set_status(id, Status::Paused, None),
                Err(e) => me
                    .store
                    .set_status(id, Status::Failed, Some(&e.to_string())),
            };
            me.active.lock().unwrap().remove(&id);
            if let Ok(record) = me.store.get(id) {
                me.emit(Event::Updated { record });
            }
        });
    }
}
