//! İndirme yöneticisi: listeyi depoda tutar, her indirmeyi kendi tokio görevinde çalıştırır,
//! değişiklikleri tek bir yayın kanalından bildirir. Arayüz ve CLI yalnızca bunu kullanır.
//!
//! `add`, `resume`, `start_queue`, `delete` ve `refresh_link` bir tokio çalışma zamanı içinden
//! çağrılmalıdır (görev başlatırlar).

mod adding;
pub mod adopt;
pub mod api;
mod archive;
pub mod aria2;
pub mod bencode;
pub mod bt_dht;
pub mod bt_engine;
pub mod bt_extra;
pub mod bt_lpd;
pub mod bt_portmap;
pub mod bt_tracker;
pub mod bt_udp;
pub mod bt_upnp;
pub mod bt_utp;
pub mod bt_v2;
pub mod bt_wire;
pub mod cloud;
pub mod cnl;
mod diagnose;
pub mod ecosystem;
pub mod extract;
mod files;
pub mod gallery;
pub mod gallery_run;
pub mod grabber;
pub mod hold;
pub mod hosts;
pub(crate) mod http3;
pub mod importers;
pub mod integrity;
pub mod mcp;
pub mod metalink;
pub mod metered;
pub mod pac;
pub mod pipeline;
pub mod plugins;
mod preview;
pub mod priority;
pub mod protocol_cache;
pub mod protocols;
mod queues;
pub mod remote;
mod remote_cert;
mod settle;
pub(crate) mod sftp;
pub mod stats;
pub mod streams;
pub mod sync;
pub mod throttle;
pub mod tools;
pub mod torrent;
pub mod torrent_rss;
pub mod torrent_stream;
pub mod torrent_watch;
mod transfer;
mod trash;
pub mod video;
pub mod video_run;
pub mod wasm_vm;
pub mod zsync;

pub use adding::{
    AddSummary, BulkOptions, ImportedList, Inspection, Login, Recent, TargetCheck, entry_settings,
    read_list,
};
pub use diagnose::{Step, StepState, inspector};
pub use files::move_file;
pub use preview::{MIN_PREVIEW, Preview};
pub use transfer::{MAX_SETTINGS_BYTES, SETTINGS_FORMAT, SettingsFile, SettingsSummary};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};

use crate::categories::{self, Category, CategoryError};
use crate::download::{self, DownloadError, DownloadOptions, Progress, RunReport};
use crate::net::{NetError, Network, NetworkConfig};
use crate::rules::{self, DownloadSettings, RuleError, SiteRule};
use crate::schedule::{AfterQueue, ScheduleError};
use crate::state::{
    DownloadId, HostProfile, MAIN_QUEUE, NewDownload, Queue, QueueId, Record, Status, Store,
    StoreError, now_ms,
};
use crate::storage::PART_SUFFIX;

/// İlerleme veritabanına en çok bu sıklıkta yazılır (gerçek devam durumu yan dosyadadır).
const SAVE_EVERY: Duration = Duration::from_secs(1);
/// Site başına geri çekilme: 30 sn'den başlar, her retle iki katı, en çok 30 dk (§4.2).
const SITE_BACKOFF_BASE: Duration = Duration::from_secs(30);
const SITE_BACKOFF_MAX: Duration = Duration::from_secs(30 * 60);

/// Ayar tablosundaki anahtarlar.
pub const NETWORK_KEY: &str = "network";
pub const RULES_KEY: &str = "site_rules";
pub const PREFS_KEY: &str = "preferences";
pub const CATEGORIES_KEY: &str = "categories";
pub(crate) const SYNC_STAMPS_KEY: &str = "sync_stamps";

/// Aynı adres yeniden eklenince ne yapılır (A13).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DuplicatePolicy {
    /// `ManagerError::Duplicate` döner; arayüz kullanıcıya sorar.
    #[default]
    Ask,
    /// Yeni kayıt; dosya numaralı adla yayımlanır.
    Number,
    /// Eski kayıt kaldırılır, bitmiş dosyası çöpe gider, aynı adla yeniden indirilir.
    Replace,
    /// Bitmişse var olan kayıt döner (arayüz dosyayı açar), yarım kaldıysa o sürdürülür.
    Reuse,
}

#[derive(Debug, Clone, Default)]
pub struct AddRequest {
    pub url: String,
    /// Boşsa yöneticinin varsayılan klasörü.
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
    /// Bu indirmenin kendi bağlantı sayısı; yoksa site kuralı veya genel ayar.
    pub connections: Option<usize>,
    pub expected_sha256: Option<String>,
    /// UA, başlıklar, proxy, aynalar.
    pub settings: DownloadSettings,
    /// Başlatmadan sıraya ekle (IDM `/a`). `queue_id` yoksa ana kuyruğa.
    pub queue: bool,
    /// İndirmenin kuyruğu; `queue` değilse yine de o kuyruğa ait olur ama hemen başlar.
    pub queue_id: Option<QueueId>,
    /// Kategori kimliği; yoksa ad, uzantı ve siteye göre seçilir.
    pub category: Option<String>,
    pub note: Option<String>,
    /// Bu ekleme için yinelenen bağlantı kararı; yoksa genel tercih.
    pub on_duplicate: Option<DuplicatePolicy>,
    /// Hemen iner ama [`Manager::release`] gelmeden yayımlanmaz (bkz. [`hold`]).
    pub hold: bool,
    /// Ağdan inmez: tarayıcının bitirdiği bu dosya listeye alınır (bkz. [`adopt`]).
    pub adopt: Option<adopt::Adopt>,
}

/// Genel indirme tercihleri.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Varsayılan bağlantı sayısı (1–32; kilit açıksa 128).
    pub connections: usize,
    /// Bağlantı sayısı kendiliğinden ayarlanır: hız artıyorsa
    /// [`download::AUTO_MAX_CONNECTIONS`]'a kadar çıkılır. `connections` 8'den küçükse bilerek
    /// kısılmış sayılır ve artırılmaz.
    pub auto_connections: bool,
    /// 32'den fazla bağlantıya izin.
    pub allow_more_connections: bool,
    /// Devam ederken dosyanın yalnızca değişiklik tarihi farklıysa aynı dosya sayılır (C10).
    pub ignore_mtime: bool,
    /// Yinelenen bağlantı politikası (A13).
    pub duplicates: DuplicatePolicy,
    /// Kategorinin klasörü varsa oraya kaydet; kapalıysa her şey genel klasöre (F02).
    pub category_folders: bool,
    /// Bir indirmede seçilen klasör o kategorinin yeni klasörü olsun (F02, varsayılan kapalı).
    pub remember_category_folder: bool,
    /// Masaüstü: pencere kapatılınca Akış menü çubuğunda / tepside sürer (P01).
    pub close_to_tray: bool,
    /// Masaüstü bildirimleri (pencere öndeyken gösterilmez).
    pub notify_done: bool,
    pub notify_failed: bool,
    pub notify_queue: bool,
    /// Elle eklenen indirmelerin User-Agent'ı (A15). Site kuralı veya indirmenin kendi UA'sı önce gelir.
    pub user_agent: UaMode,
    /// Eklerken dosya bilgisi penceresi gösterilsin (A05); kapalıysa doğrudan başlar/kuyruğa girer.
    pub file_info: bool,
    /// Panodaki uygun bağlantıları ekleme penceresiyle öner (A08). Gizlilik: varsayılan kapalı.
    pub watch_clipboard: bool,
    /// Listede çift tıklayınca (B06); Enter bitmiş dosyayı açar, Alt+Enter özellikler.
    pub double_click: DoubleClick,
    /// Liste sütunları (B02): sıra, görünürlük, genişlik. Boşsa arayüzün varsayılanı; arayüzün
    /// tanımadığı sütun yok sayılır.
    pub columns: Vec<ColumnPref>,
    /// Masaüstü: simge durumuna küçültülen pencere Dock / görev çubuğu yerine menü çubuğuna /
    /// tepsiye gizlenir (P01). Varsayılan kapalı.
    pub minimize_to_tray: bool,
    /// macOS: pencere gizliyken Dock simgesini gizle (P01). Pencere açılınca simge döner.
    pub hide_dock: bool,
    /// Pencereyi göster/gizle genel kısayolu (P01), ör. `Alt+Shift+KeyD`. Yoksa kapalı.
    pub toggle_shortcut: Option<String>,
    /// İnen dosyaya internetten gelme işareti (F04). Varsayılan açık: macOS açarken sorar,
    /// Windows SmartScreen denetler.
    pub mark_origin: bool,
    /// Dosyanın tarihi sunucunun bildirdiği tarih olsun (F03). Varsayılan kapalı.
    pub server_time: bool,
    /// Silmeden önce sorulsun mu (P02). Sorulmasa da silme 10 sn geri alınabilir.
    pub confirm_delete: ConfirmDelete,
    /// Masaüstü: açılışta ve çalışırken günde bir güncelleme denetimi (P06). Yalnızca derlemede
    /// güncelleme adresi ve imza anahtarı varsa ağa çıkar.
    pub check_updates: bool,
    /// Arayüz dili; `system`: sistem dili Türkçeyse Türkçe, değilse İngilizce.
    pub language: Language,
    /// Şifresiz HTTP (ve şifresiz FTP) bağlantılarına izin. Gizlilik: varsayılan kapalı; açıkken
    /// aradaki herkes indirilen dosyayı görebilir ve değiştirebilir.
    pub allow_insecure_http: bool,
    /// Masaüstü: gelişmiş özellikler (torrent/RSS, otomasyon, uzaktan kontrol, WASM, kural motoru,
    /// şifreli eşitleme, istatistikler, sunucu haritası) menülerde görünsün. Varsayılan kapalı;
    /// yalnızca arayüzü sadeleştirir, açık olan özellikler çalışmayı sürdürür ve kullanılan
    /// özellik kapalıyken de görünür.
    pub show_advanced: bool,
}

/// Arayüz dili. Yalnızca Türkçe ve İngilizce.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    System,
    Tr,
    En,
}

/// Silme onayı (P02).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfirmDelete {
    /// Yalnızca dosyalar da çöpe atılırken sor; listeden kaldırma "Geri al"la yetinir.
    #[default]
    Files,
    /// Her silmede sor.
    Always,
    /// Hiç sorma.
    Never,
}

/// Bir liste sütununun kullanıcı ayarı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnPref {
    pub id: String,
    pub visible: bool,
    /// Piksel; yoksa varsayılan genişlik.
    #[serde(default)]
    pub width: Option<u32>,
}

/// Çift tıklama davranışı.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DoubleClick {
    /// Bitmişse dosyayı aç, değilse özellikler.
    #[default]
    Open,
    Folder,
    Properties,
}

/// İsteklerde hangi User-Agent gönderilir.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum UaMode {
    /// Varsayılan tarayıcının güncel UA'sı (bulunamazsa güncel Chrome).
    #[default]
    Browser,
    /// `Akis/<sürüm>`
    Akis,
    Custom {
        value: String,
    },
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            connections: download::DEFAULT_CONNECTIONS,
            auto_connections: true,
            allow_more_connections: false,
            ignore_mtime: false,
            duplicates: DuplicatePolicy::Ask,
            category_folders: true,
            remember_category_folder: false,
            close_to_tray: true,
            notify_done: true,
            notify_failed: true,
            notify_queue: true,
            user_agent: UaMode::Browser,
            file_info: true,
            watch_clipboard: false,
            double_click: DoubleClick::Open,
            columns: Vec::new(),
            minimize_to_tray: false,
            hide_dock: false,
            toggle_shortcut: None,
            confirm_delete: ConfirmDelete::Files,
            check_updates: true,
            mark_origin: true,
            server_time: false,
            language: Language::System,
            allow_insecure_http: false,
            show_advanced: false,
        }
    }
}

impl Preferences {
    fn max(&self) -> usize {
        if self.allow_more_connections {
            download::MAX_CONNECTIONS_UNLOCKED
        } else {
            download::MAX_CONNECTIONS
        }
    }
}

// Olaylar seyrek ve kısa ömürlü; kaydı kutulamak arayüz kodunu karmaşıklaştırır.
#[allow(clippy::large_enum_variant)]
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
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<download::LiveDetail>,
    },
    Removed {
        id: DownloadId,
    },
    /// Kuyruk listesi veya bir kuyruğun durumu değişti.
    Queues {
        queues: Vec<Queue>,
    },
    /// Başlatılan kuyrukta yapılacak iş kalmadı (E05 "kuyruk bitince" buna bağlanır).
    QueueDone {
        id: QueueId,
        name: String,
        /// Bu çalıştırmada başlatılan indirme sayısı; 0 ise kuyrukta iş yoktu (bitince işi yapılmaz).
        launched: usize,
        when_done: AfterQueue,
    },
}

/// `Manager::panel` yanıtı.
#[derive(Debug, Clone, Serialize)]
pub struct Panel {
    pub active: Vec<Record>,
    /// Süren ve sıradakilerin toplamı (`active` kısaltılmış olabilir).
    pub active_total: usize,
    pub recent: Vec<Record>,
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
    #[error(transparent)]
    Rule(#[from] RuleError),
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error(transparent)]
    Category(#[from] CategoryError),
    #[error(transparent)]
    Schedule(#[from] ScheduleError),
    /// Bu adres zaten listede; karar verilmeli (A13).
    #[error("bu bağlantı listede zaten var")]
    Duplicate(Box<Record>),
    /// Sunucu giriş istiyor (HTTP 401); kayıtlı kullanıcı adı varsa o da gelir.
    #[error("bu site kullanıcı adı ve parola istiyor")]
    LoginRequired(Option<String>),
}

type LimiterMap = HashMap<DownloadId, (Option<QueueId>, Arc<throttle::TokenBucket>)>;

pub struct Manager {
    store: Arc<Store>,
    /// Genel indirme klasörü; masaüstü ilk açılışta değiştirebilir (`set_default_dir`).
    default_dir: RwLock<PathBuf>,
    active: Mutex<HashMap<DownloadId, Arc<AtomicBool>>>,
    /// Sürenlerin "durdur ve sakla" bayrağı (C02).
    #[allow(clippy::type_complexity)]
    keeps: Mutex<HashMap<DownloadId, (Arc<AtomicBool>, Arc<Mutex<download::RunReport>>)>>,
    /// Tarayıcının onayını bekleyen indirmeler.
    held: Mutex<HashMap<DownloadId, Arc<hold::Hold>>>,
    /// Tarayıcının bitirdiği, listeye alınacak dosyalar.
    adopts: Mutex<HashMap<DownloadId, adopt::Adopt>>,
    /// Sürenlerin son segment / bağlantı görünümü (C01 ilerleme penceresi).
    live: Mutex<HashMap<DownloadId, download::LiveDetail>>,
    /// Gizli pencereden gelen indirmelerin yalnızca bellekte tutulan çerez başlıkları (B16).
    /// Diske / SQLite'a asla yazılmaz; indirme bitince, silinince ya da kapanışta silinir.
    private_headers: Mutex<HashMap<DownloadId, Vec<(String, String)>>>,
    events: broadcast::Sender<Event>,
    /// Süren ZIP açmanın durdurma bayrağı (A06).
    zip_cancel: AtomicBool,
    /// Şifresiz HTTP'ye izin (varsayılan kapalı; ayarlardan açılır).
    pub allow_insecure_http: AtomicBool,
    /// Veritabanının sahibi olan süreç bu kilidi tutar (`<db>.lock`, özel kilit).
    _owner: Option<std::fs::File>,
    /// Yeni başlayan indirmeler bu ağ ayarını kullanır; sürenler kendi kopyasıyla devam eder.
    network: RwLock<Network>,
    rules: RwLock<Vec<SiteRule>>,
    prefs: RwLock<Preferences>,
    categories: RwLock<Vec<Category>>,
    /// Kuyruk başlatmaları üst üste binmesin (aynı anda iki pompa fazla indirme başlatmasın).
    pump_lock: Mutex<()>,
    /// Kuyruk durdurulunca duraklatılan indirmeler "sırada"ya döner.
    requeue: Mutex<HashSet<DownloadId>>,
    /// Ayarı değişen süren indirme: durunca yeni ayarla hemen yeniden başlar.
    relaunch: Mutex<HashSet<DownloadId>>,
    /// İndirilirken önizleme kopyalarının klasörü.
    preview_dir: RwLock<PathBuf>,
    /// Silme geri alma süresi ve dosyayı çöpe atan işlev (testlerde değiştirilir).
    undo_window: Mutex<Duration>,
    trash_fn: RwLock<trash::TrashFn>,
    /// Kuyrukta başarısız olup yeniden sıraya alınan indirmelerin deneme sayısı (E03).
    retried: Mutex<HashMap<DownloadId, u32>>,
    /// Kuyruk başına bu çalıştırmada başlatılan indirme sayısı.
    launched: Mutex<HashMap<QueueId, usize>>,
    /// Sunucu değişikliği denetimi süren senkronizasyon kuyrukları (E01).
    sync_checking: Mutex<HashSet<QueueId>>,
    /// Uyanık tutmak isteyen bir kuyruk sürerken dolu (E04).
    awake: Mutex<Option<crate::power::KeepAwake>>,
    scheduler: AtomicBool,
    /// Uzak PAC yükleyicisi bir kez başlar (`run_pac_keeper`).
    pac_keeper: AtomicBool,
    /// Biten indirmelerin ardından çalışan işler bir kez bağlanır (`run_finish_hooks`).
    finish_hooks: AtomicBool,
    /// Site parolaları (A01); testlerde bellekteki depo.
    secrets: RwLock<Arc<dyn crate::secrets::SecretStore>>,
    /// C11 canlı hız sınırlayıcı havuzu (anlık hız değişimi için).
    limiters: Mutex<LimiterMap>,
    /// C12 süren indirmelerin ortak kota sayacı.
    quota_meter: Arc<throttle::QuotaMeter>,
    /// BitTorrent motoru (K01–K08).
    bt: bt_engine::BtEngine,
    /// Son video çözümlemesinin sırası; sayı ilerleyince süren çözümleme durur.
    probe_turn: Arc<std::sync::atomic::AtomicU64>,
}

/// Diski bekleyen kısa iş. Çok iş parçacıklı çalışma zamanında bu iş parçacığının sırasındaki
/// görevler (az önce başlatılan indirme) beklemesin diye başka iş parçacığına geçer.
fn off_worker<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(f),
        _ => f(),
    }
}

impl Manager {
    /// Veritabanının sahibi olunabildiyse yarım kalmış "running" kayıtları duraklatılmışa çevirir.
    /// Aynı veritabanını kullanan başka bir Akış süreci (uygulama veya CLI) çalışıyorsa onun
    /// indirmelerine dokunulmaz.
    /// Genel indirme klasörü (kategori klasörü ya da açık klasör verilmeyen indirmeler).
    pub fn default_dir(&self) -> PathBuf {
        self.default_dir
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Genel indirme klasörünü değiştirir; yalnızca bundan sonra eklenen indirmeleri etkiler.
    pub fn set_default_dir(&self, dir: PathBuf) {
        *self
            .default_dir
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
    }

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
            settle::check(&store);
        }
        crate::net::prewarm();
        let (events, _) = broadcast::channel(512);
        // Kayıtlı ayar bozuksa veya artık geçersizse varsayılanla açılır; uygulama açılmaz hale gelmez.
        let cfg: NetworkConfig = store.setting(NETWORK_KEY)?.unwrap_or_default();
        let network = Network::new(cfg).unwrap_or_default();
        let rules: Vec<SiteRule> = store
            .setting::<Vec<SiteRule>>(RULES_KEY)?
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.validate().is_ok())
            .collect();
        let prefs: Preferences = store.setting(PREFS_KEY)?.unwrap_or_default();
        // Tarayıcı bilgisini okumak macOS'ta birkaç süreç açar. İlk
        // indirmeyi bekletmeden yerel önbelleği hazırlayalım.
        if prefs.user_agent == UaMode::Browser {
            crate::browser::prewarm();
        }
        let cats = store
            .setting::<Vec<Category>>(CATEGORIES_KEY)?
            .and_then(|l| categories::normalize(l).ok())
            .unwrap_or_else(categories::defaults);
        let owns = owner.is_some() || store.path().is_none();
        let secret_scope =
            crate::secrets::scope_for(store.path(), std::env::var("AKIS_SECRETS").ok().as_deref());
        if owns {
            // Önceki oturumdan kalan kuyruk başlatmaları kendiliğinden sürmez; geri alma süresi
            // geçmiş silmeler tamamlanır.
            for q in store.queues()? {
                if q.running {
                    store.set_queue_running(q.id, false)?;
                }
            }
        }
        let me = Arc::new(Self {
            store,
            default_dir: RwLock::new(default_dir),
            active: Mutex::default(),
            keeps: Mutex::default(),
            held: Mutex::default(),
            adopts: Mutex::default(),
            live: Mutex::default(),
            private_headers: Mutex::default(),
            zip_cancel: AtomicBool::new(false),
            events,
            allow_insecure_http: AtomicBool::new(prefs.allow_insecure_http),
            _owner: owner,
            network: RwLock::new(network),
            rules: RwLock::new(rules),
            prefs: RwLock::new(prefs),
            categories: RwLock::new(cats),
            pump_lock: Mutex::new(()),
            requeue: Mutex::default(),
            relaunch: Mutex::default(),
            preview_dir: RwLock::new(std::env::temp_dir().join("akis-onizleme")),
            undo_window: Mutex::new(trash::UNDO_WINDOW),
            trash_fn: RwLock::new(trash::system_trash()),
            retried: Mutex::default(),
            launched: Mutex::default(),
            sync_checking: Mutex::default(),
            awake: Mutex::default(),
            scheduler: AtomicBool::new(false),
            pac_keeper: AtomicBool::new(false),
            finish_hooks: AtomicBool::new(false),
            // Sır deposu veritabanına bağlı: uygulamanın veritabanı "Akış" anahtar kaydını,
            // başka veritabanı kendi kaydını, bellekteki veritabanı (testler) belleği kullanır.
            secrets: RwLock::new(secret_scope.open()),
            limiters: Mutex::default(),
            quota_meter: Arc::default(),
            bt: bt_engine::BtEngine::default(),
            probe_turn: Arc::default(),
        });
        if owns {
            me.drop_unapproved();
            me.purge_deleted(i64::MAX);
        }
        Ok(me)
    }

    /// İndirilmesi beklenen adresin sunucusuna boş bağlantı hazırlar ([`Network::warm`]).
    pub fn warm(&self, url: &str) {
        if let Ok(url) = reqwest::Url::parse(url) {
            self.network().warm(&url);
        }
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

    pub fn site_rules(&self) -> Vec<SiteRule> {
        self.rules.read().unwrap().clone()
    }

    /// Kuralları sırasıyla kaydeder (dar kural genişin üstünde olmalı).
    pub fn set_site_rules(&self, rules: Vec<SiteRule>) -> Result<(), ManagerError> {
        for r in &rules {
            r.validate()?;
        }
        self.store.set_setting(RULES_KEY, &rules)?;
        *self.rules.write().unwrap() = rules;
        Ok(())
    }

    /// Şifresiz HTTP bu adreste kullanılabilir mi: genel ayar ya da sitenin kuralı.
    pub fn allow_http_for(&self, url: &url::Url) -> bool {
        self.allow_insecure_http.load(Ordering::Relaxed)
            || self
                .rules
                .read()
                .unwrap()
                .iter()
                .any(|r| r.allow_http && r.matches(url))
    }

    /// `allow_http_for`'un metin adresli biçimi; geçersiz adreste `false`.
    pub fn allow_http_for_str(&self, raw: &str) -> bool {
        url::Url::parse(raw.trim()).is_ok_and(|u| self.allow_http_for(&u))
    }

    /// Hata kartındaki "Bu siteye izin ver": yalnızca bu sitede şifresiz HTTP'ye izin verir
    /// (kural yoksa açar). Genel ayar değişmez; kural penceresinden geri alınır.
    pub fn allow_http_site(&self, host: &str) -> Result<(), ManagerError> {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            return Err(ManagerError::Refused("Site adı boş.".into()));
        }
        let mut list = self.site_rules();
        match list
            .iter_mut()
            .find(|r| r.site.trim().eq_ignore_ascii_case(&host))
        {
            Some(r) if r.allow_http => return Ok(()),
            Some(r) => r.allow_http = true,
            None => list.insert(
                0,
                SiteRule {
                    site: host,
                    allow_http: true,
                    ..Default::default()
                },
            ),
        }
        self.set_site_rules(list)
    }

    /// Kullanıcının onayladığı sertifikayı o sitenin kuralına ekler (yoksa kural açar).
    /// Yalnızca bu parmak izi kabul edilir; doğrulama genel olarak kapanmaz.
    pub fn trust_certificate(&self, host: &str, fingerprint: &str) -> Result<(), ManagerError> {
        let fp = rules::normalize_fingerprint(fingerprint)
            .ok_or_else(|| RuleError::BadFingerprint(fingerprint.into()))?;
        let host = host.trim().to_ascii_lowercase();
        let mut list = self.site_rules();
        match list
            .iter_mut()
            .find(|r| r.site.trim().eq_ignore_ascii_case(&host))
        {
            Some(r) if r.trusted_certs.contains(&fp) => return Ok(()),
            Some(r) => r.trusted_certs.push(fp),
            None => list.insert(
                0,
                SiteRule {
                    site: host,
                    trusted_certs: vec![fp],
                    ..Default::default()
                },
            ),
        }
        self.set_site_rules(list)
    }

    pub fn preferences(&self) -> Preferences {
        self.prefs.read().unwrap().clone()
    }

    pub fn set_preferences(&self, mut p: Preferences) -> Result<(), ManagerError> {
        p.connections = p.connections.clamp(1, p.max());
        // Sütun listesi arayüzden gelir; yinelenen ve aşırı değerler ayıklanır.
        let mut seen = HashSet::new();
        p.columns
            .retain(|c| !c.id.is_empty() && c.id.len() <= 32 && seen.insert(c.id.clone()));
        p.columns.truncate(64);
        for c in &mut p.columns {
            c.width = c.width.map(|w| w.clamp(40, 2000));
        }
        p.toggle_shortcut = p
            .toggle_shortcut
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s.len() <= 64);
        self.store.set_setting(PREFS_KEY, &p)?;
        let mut cur = self.prefs.write().unwrap();
        // İzin yalnızca tercih değişince yazılır: CLI (`--allow-http`) ve testlerin açtığı izin,
        // başka bir tercih kaydedilince ezilmez.
        if cur.allow_insecure_http != p.allow_insecure_http {
            self.allow_insecure_http
                .store(p.allow_insecure_http, Ordering::Relaxed);
        }
        *cur = p;
        Ok(())
    }

    /// Öğrenilen sunucu profilleri (bağlantı sınırları "(otomatik)", geri çekilmeler).
    pub fn hosts(&self) -> Result<Vec<HostProfile>, StoreError> {
        self.store.hosts()
    }

    pub fn forget_host(&self, host: &str) -> Result<bool, StoreError> {
        self.store.forget_host(host)
    }

    /// Bu süreç veritabanının sahibi mi (başka Akış süreci yok)?
    pub fn is_owner(&self) -> bool {
        self._owner.is_some() || self.store.path().is_none()
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// İndirmenin anlık segment ve bağlantı görünümü (C01). Sürmüyorsa yarım dosyanın
    /// kayıtlı aralıklarını döndürür.
    pub fn live_detail(&self, id: DownloadId) -> Option<download::LiveDetail> {
        if let Some(d) = self.live.lock().unwrap().get(&id) {
            return Some(d.clone());
        }
        let rec = self.store.get(id).ok()?;
        let name = rec.name.as_deref()?;
        let done_ranges = download::saved_ranges(&rec.dir, name)?;
        Some(download::LiveDetail {
            items: None,
            stage: None,
            resumable: true,
            protocol: String::new(),
            done_ranges,
            conns: Vec::new(),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Liste; tamamlanmış ama dosyası artık diskte olmayanlar `missing` işaretli.
    pub fn list(&self) -> Result<Vec<Record>, StoreError> {
        let mut l = self.store.list()?;
        mark_missing(&mut l);
        Ok(l)
    }

    /// `list`in bir sayfası (`Store::list_page`).
    pub fn list_page(
        &self,
        after: Option<(i64, DownloadId)>,
        limit: usize,
    ) -> Result<Vec<Record>, StoreError> {
        let mut l = self.store.list_page(after, limit)?;
        mark_missing(&mut l);
        Ok(l)
    }

    /// Menü çubuğu paneli (P01): süren ve sıradaki indirmeler ile son bitenler. Büyük listede
    /// tümünü okumaz; yalnızca istenen kadar kayıt gelir.
    pub fn panel(&self, active: usize, recent: usize) -> Result<Panel, StoreError> {
        let (mut active, active_total) = self.store.active(active)?;
        let mut recent = self.store.settled(recent)?;
        mark_missing(&mut active);
        mark_missing(&mut recent);
        Ok(Panel {
            active,
            active_total,
            recent,
        })
    }

    pub fn categories(&self) -> Vec<Category> {
        self.categories.read().unwrap().clone()
    }

    pub fn set_categories(&self, list: Vec<Category>) -> Result<Vec<Category>, ManagerError> {
        let list = categories::normalize(list)?;
        self.store.set_setting(CATEGORIES_KEY, &list)?;
        *self.categories.write().unwrap() = list.clone();
        Ok(list)
    }

    /// Silinmiş yerleşik kategorileri geri getirir (değiştirilenlere dokunmaz).
    pub fn restore_categories(&self) -> Result<Vec<Category>, ManagerError> {
        self.set_categories(categories::restore_builtins(self.categories()))
    }

    /// Kategoriyi elle değiştirir (dosya taşınmaz).
    pub fn set_category(
        &self,
        ids: &[DownloadId],
        category: Option<&str>,
    ) -> Result<(), ManagerError> {
        for &id in ids {
            self.store.set_category(id, category)?;
            self.emit_record(id);
        }
        Ok(())
    }

    pub fn set_note(&self, id: DownloadId, note: Option<&str>) -> Result<Record, ManagerError> {
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        self.store.set_note(id, note)?;
        self.emit_record(id);
        Ok(self.store.get(id)?)
    }

    pub fn is_active(&self, id: DownloadId) -> bool {
        self.active.lock().unwrap().contains_key(&id)
    }

    fn emit(&self, e: Event) {
        // Dinleyen yoksa hata döner; bu normal.
        let _ = self.events.send(e);
    }

    fn emit_record(&self, id: DownloadId) {
        if let Ok(mut record) = self.store.get(id) {
            record.missing =
                record.status == Status::Done && record.path.as_ref().is_some_and(|p| !p.exists());
            self.emit(Event::Updated { record });
        }
    }

    /// Sunucunun yeri (C03): ülke, gidiş-dönüş süresi (yakın / orta / uzak), yerel ağ, proxy ve
    /// CDN. Sunucuya yalnızca TCP bağlantısı açılıp kapatılır (HTTP isteği gitmez); indirmenin
    /// kendi ağ ayarı (proxy, DNS, bağdaştırıcı) kullanılır. CDN, son indirmenin yanıtından.
    pub async fn server_location(
        &self,
        id: DownloadId,
    ) -> Result<crate::geo::ServerLocation, ManagerError> {
        let rec = self.store.get(id)?;
        // Yalnızca ağ ayarı gerekir. Sınırlayıcı tablosuna dokunulmaz: süren indirmenin kovası
        // değişirse sonraki hız sınırı değişiklikleri ona ulaşmaz.
        let opts = self.options(&rec);
        let mut loc = crate::geo::locate(&opts.network, &opts.url)
            .await
            .map_err(ManagerError::Refused)?;
        let learned = url::Url::parse(&rec.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .and_then(|h| self.store.host(&h).ok().flatten())
            .and_then(|p| p.cdn);
        if loc.proxy.is_none() {
            loc.cdn = learned.or(loc.cdn);
        }
        Ok(loc)
    }

    /// Dosyanın diskte olup olmadığı yeniden denetlenip kayıt yayımlanır (ör. dışarıda
    /// taşındığı fark edilince liste de güncellensin).
    pub fn recheck(&self, id: DownloadId) {
        self.emit_record(id);
    }

    fn check_url(&self, raw: &str) -> Result<String, ManagerError> {
        let mut url = url::Url::parse(raw.trim())
            .map_err(|_| ManagerError::Refused("Geçersiz bağlantı.".into()))?;
        // WebDAV dosyası düz HTTP(S) GET'tir (#16).
        if let Some(http) = cloud::webdav_to_http(&url) {
            url = url::Url::parse(&http)
                .map_err(|_| ManagerError::Refused("Geçersiz WebDAV bağlantısı.".into()))?;
        }
        match url.scheme() {
            // S3: kova ve anahtar gerekli; profil yoksa şimdiden söylenir.
            "s3" => {
                self.presign_s3(url.as_str())?;
                Ok(url.into())
            }
            "https" => Ok(url.into()),
            "http" if self.allow_http_for(&url) => Ok(url.into()),
            "http" => Err(ManagerError::Refused(
                "Şifresiz HTTP varsayılan olarak kapalı; Ayarlar > Bağlantılar ve site kuralları'ndan açılabilir.".into(),
            )),
            // ftp:// önce şifreli oturum dener; şifresiz sürmek ayrıca izne bağlı (ftp.rs).
            s if crate::ftp::is_ftp(s) && url.host_str().is_some_and(|h| !h.is_empty()) => {
                Ok(url.into())
            }
            // SFTP sistemin OpenSSH istemcisiyle, yalnızca anahtarla ve bilinen sunucu anahtarıyla (#16).
            "sftp" => {
                protocols::parse_sftp_url(url.as_str()).map_err(ManagerError::Refused)?;
                Ok(url.into())
            }
            "scp" => Err(ManagerError::Refused(
                "scp:// yerine sftp:// adresi verin; Akış dosyayı SFTP ile indirir.".into(),
            )),
            "smb" | "cifs" => Err(ManagerError::Refused(
                "SMB paylaşımından indirme desteklenmiyor; paylaşımı Finder'da / Dosya Gezgini'nde bağlayıp dosyayı oradan kopyalayın."
                    .into(),
            )),
            // Tanınmayan şema: kurulu site çözücü eklentilerine sorulur (#29).
            s => match self.resolve_with_plugins(url.as_str())? {
                Some(resolved) => Ok(resolved),
                None => Err(ManagerError::Refused(format!("Desteklenmeyen şema: {s}"))),
            },
        }
    }

    /// Kaydı oluşturur; `queue` değilse hemen başlatır. Aynı adres listede varsa yinelenen
    /// bağlantı politikası uygulanır (A13).
    pub fn add(self: &Arc<Self>, req: AddRequest) -> Result<Record, ManagerError> {
        let url = self.check_url(&req.url)?;
        let url = self.keep_ftp_password(url)?;
        let mut settings = req.settings;
        if req.connections.is_some() {
            settings.connections = req.connections;
        }
        // Video sayfası dosya değildir: düz indirilirse elde yalnızca web sayfası kalır.
        if settings.video.is_none() && video_run::is_video_page(&url) {
            settings.video = Some(video_run::VideoSpec {
                max_height: Some(1080),
                ..Default::default()
            });
        }
        settings.validate()?;
        let prefs = self.preferences();
        // Onay kapısı yalnız düz HTTP(S) indirmesindedir. "Değiştir" eski dosyayı onaydan önce
        // çöpe atardı.
        if req.hold
            && (req.queue
                || !url.starts_with("http")
                || settings.video.is_some()
                || settings.gallery.is_some()
                || req.on_duplicate.unwrap_or(prefs.duplicates) == DuplicatePolicy::Replace)
        {
            return Err(ManagerError::Busy);
        }
        if let Some(a) = &req.adopt {
            if req.hold || req.queue || !url.starts_with("http") || settings.video.is_some() {
                return Err(ManagerError::Busy);
            }
            adopt::check(a).map_err(|_| ManagerError::Busy)?;
        }
        let mut name = req.name.as_deref().and_then(crate::name::sanitize);

        let existing = self.store.find_by_url(&url)?;
        if let Some(old) = existing.first() {
            match req.on_duplicate.unwrap_or(prefs.duplicates) {
                DuplicatePolicy::Ask => return Err(ManagerError::Duplicate(Box::new(old.clone()))),
                DuplicatePolicy::Number => {}
                DuplicatePolicy::Reuse => {
                    return match old.status {
                        Status::Done => Ok(old.clone()),
                        _ if self.is_active(old.id) || old.status == Status::Running => {
                            Ok(old.clone())
                        }
                        _ => self.resume(old.id),
                    };
                }
                DuplicatePolicy::Replace => {
                    if existing.iter().any(|r| self.is_active(r.id)) {
                        return Err(ManagerError::Busy);
                    }
                    for r in &existing {
                        // Aynı adla yeniden yayımlanabilsin diye beklemeden: dosya çöpe.
                        self.finish_delete(r, true);
                        self.emit(Event::Removed { id: r.id });
                    }
                    // İlk eklenenin adı (sonrakiler numaralı olabilir).
                    if name.is_none() {
                        name = existing.last().and_then(|r| r.name.clone());
                    }
                }
            }
        }

        let parsed = url::Url::parse(&url).ok();
        let cats = self.categories();
        let cat = match &req.category {
            Some(id) => cats.iter().find(|c| &c.id == id),
            None => categories::classify(&cats, name.as_deref(), parsed.as_ref()),
        };
        let dir = req
            .dir
            .clone()
            .or_else(|| {
                cat.filter(|_| prefs.category_folders)
                    .and_then(|c| c.dir.clone())
            })
            .unwrap_or_else(|| self.default_dir());
        // F02: "Son seçilen klasör kategorinin klasörü olsun" açıksa, kullanıcının açıkça seçtiği
        // klasörü o kategorinin yeni klasörü olarak kaydet.
        if prefs.category_folders
            && prefs.remember_category_folder
            && let (Some(chosen), Some(matched)) = (&req.dir, cat)
            && matched.dir.as_ref() != Some(chosen)
            && (chosen != &self.default_dir() || matched.dir.is_some())
        {
            let mut updated = cats.clone();
            if let Some(slot) = updated.iter_mut().find(|c| c.id == matched.id) {
                slot.dir = Some(chosen.clone());
                let _ = self.set_categories(updated);
            }
        }
        let queue_id = req.queue_id.or(req.queue.then_some(MAIN_QUEUE));
        if let Some(q) = queue_id {
            self.store.queue(q)?;
        }
        let transient_cookies = if settings.private {
            settings.strip_cookies()
        } else {
            Vec::new()
        };
        if !req.queue
            && req.adopt.is_none()
            && !settings.private
            && settings.video.is_none()
            && settings.gallery.is_none()
            && settings.mirrors.is_empty()
            && let Some(target) = parsed.as_ref()
        {
            self.network().prepare_download(target);
        }
        // Hemen başlayacak indirme kaydın diske inmesini beklemez; yanıt aşağıda `confirm` ile
        // yine kayıt kalıcı olunca döner.
        let insert = if req.queue {
            Store::insert
        } else {
            Store::insert_soon
        };
        let rec = insert(
            &self.store,
            &NewDownload {
                url,
                dir,
                name,
                connections: settings.connections.unwrap_or(prefs.connections),
                expected_sha256: req
                    .expected_sha256
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty()),
                settings,
                queue_id,
                category: cat.map(|c| c.id.clone()).or(req.category),
                note: req
                    .note
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty()),
            },
            if req.queue {
                Status::Queued
            } else {
                Status::Running
            },
        )?;
        if !transient_cookies.is_empty() {
            self.private_headers
                .lock()
                .unwrap()
                .insert(rec.id, transient_cookies);
        }
        self.emit(Event::Updated {
            record: rec.clone(),
        });
        if !req.queue {
            if req.hold
                && let Err(e) = self.hold(rec.id)
            {
                let _ = self.store.confirm();
                return Err(e.into());
            }
            if let Some(a) = req.adopt {
                self.adopts.lock().unwrap().insert(rec.id, a);
            }
            self.launch(rec.clone());
            if let Err(e) = off_worker(|| self.store.confirm()) {
                if let Some(cancel) = self.active.lock().unwrap().get(&rec.id) {
                    cancel.store(true, Ordering::Relaxed);
                }
                return Err(e.into());
            }
        } else if let Some(q) = queue_id {
            self.pump(q);
        }
        Ok(rec)
    }

    /// Duraklatılmış, sıradaki veya başarısız indirmeyi kaldığı yerden sürdürür.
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
        if rec.settings.gallery.is_some() {
            self.store.forget_size(id)?;
        }
        self.store.set_status(id, Status::Running, None)?;
        let rec = self.store.get(id)?;
        self.emit(Event::Updated {
            record: rec.clone(),
        });
        self.launch(rec.clone());
        Ok(rec)
    }

    fn stopped(&self, id: DownloadId) -> Result<Record, ManagerError> {
        if self.is_active(id) {
            return Err(ManagerError::Busy);
        }
        let rec = self.store.get(id)?;
        if rec.status == Status::Running {
            return Err(ManagerError::ElsewhereRunning);
        }
        Ok(rec)
    }

    /// Durmuş indirmenin kendi ayarları (UA, başlıklar, proxy, bağlantı sayısı, aynalar).
    /// Sürdürüldüğünde önce aynı dosya olduğu denetlenir.
    pub fn update_settings(
        &self,
        id: DownloadId,
        mut settings: DownloadSettings,
    ) -> Result<Record, ManagerError> {
        let rec = self.stopped(id)?;
        if rec.status == Status::Done {
            return Err(ManagerError::Finished);
        }
        settings.validate()?;
        if rec.settings.private {
            settings.private = true;
        }
        // Bağlantı ayarları penceresi video seçimlerini taşımaz; kaybolmasın.
        if settings.video.is_none() {
            settings.video = rec.settings.video.clone();
        }
        if settings.gallery.is_none() {
            settings.gallery = rec.settings.gallery.clone();
        }
        let transient_cookies = if settings.private {
            settings.strip_cookies()
        } else {
            Vec::new()
        };
        let conns = settings.connections.unwrap_or(rec.connections);
        self.store.set_settings(id, &settings, conns)?;
        if !transient_cookies.is_empty() {
            self.private_headers
                .lock()
                .unwrap()
                .insert(id, transient_cookies);
        }
        self.emit_record(id);
        Ok(self.store.get(id)?)
    }

    /// Süresi dolan bağlantının yerine yeni adres (C10): aynı dosya olduğu (boyut, ETag,
    /// değişiklik tarihi) yazmadan önce denetlenir, sonra kaldığı yerden sürer.
    pub async fn refresh_link(
        self: &Arc<Self>,
        id: DownloadId,
        url: &str,
    ) -> Result<Record, ManagerError> {
        let rec = self.stopped(id)?;
        if rec.status == Status::Done {
            return Err(ManagerError::Finished);
        }
        let url = self.keep_ftp_password(self.check_url(url)?)?;
        let mut opts = self.options(&Record {
            url: url.clone(),
            ..rec.clone()
        });
        opts.url = opts.url.trim().to_string();
        let size = rec.size.filter(|_| rec.downloaded > 0);
        let final_url = download::check_new_link(&opts, rec.name.as_deref(), size).await?;
        // Denetim sürerken başka biri başlatmış olabilir.
        self.stopped(id)?;
        // S3'te imzalı adres değil, kalıcı s3:// adresi saklanır.
        let keep = if url.starts_with("s3://") {
            url
        } else {
            final_url
        };
        self.store.set_url(id, &keep)?;
        self.resume(id)
    }

    /// Dosya sunucuda değiştiyse: eldeki kısmı siler ve baştan başlar.
    pub fn restart(self: &Arc<Self>, id: DownloadId) -> Result<Record, ManagerError> {
        let rec = self.stopped(id)?;
        if rec.status == Status::Done {
            return Err(ManagerError::Finished);
        }
        delete_partial(&rec);
        self.store.update_progress(id, 0, None, None)?;
        self.store.log(id, "restart", None)?;
        self.resume(id)
    }

    /// Sürüyorsa durdurur; yan dosya kalır, sonra `resume` ile devam edilir.
    /// "Durdur ve sakla" (C02): boyutu bilinmeyen (sonu olmayan) süren akışı durdurur, o ana
    /// kadar geleni bitmiş dosya olarak saklar. Boyut biliniyorsa ya da indirme sürmüyorsa
    /// `false` (eksik dosya saklanmaz; o indirmeler duraklatılır).
    pub fn stop_and_keep(&self, id: DownloadId) -> bool {
        let Some((keep, report)) = self.keeps.lock().unwrap().get(&id).cloned() else {
            return false;
        };
        let endless = report.lock().unwrap().endless;
        match (endless, self.active.lock().unwrap().get(&id)) {
            (true, Some(c)) => {
                keep.store(true, Ordering::SeqCst);
                c.store(true, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }

    /// Süren indirmede sunucu dosyanın başından sonrasını da verdi mi? (Tek kullanımlık adres
    /// ikinci isteği reddeder.) Sürmeyen ya da böyle izlenmeyen indirmede `true`.
    pub fn server_confirmed(&self, id: DownloadId) -> bool {
        let report = self.keeps.lock().unwrap().get(&id).map(|k| k.1.clone());
        report.is_none_or(|r| !r.lock().unwrap().unconfirmed)
    }

    /// Süren indirmede şu ana kadar gelen bayt ve dosyanın boyu; kayıttaki değer saniyede bir
    /// yenilenir. İlk yanıt gelmediyse ya da indirme sürmüyorsa `None`.
    pub fn live_bytes(&self, id: DownloadId) -> Option<(u64, Option<u64>)> {
        let report = self.keeps.lock().unwrap().get(&id).map(|k| k.1.clone())?;
        let live = report.lock().unwrap().live.clone();
        live.map(|(n, size)| (n.load(Ordering::Relaxed), size))
    }

    pub fn pause(&self, id: DownloadId) -> bool {
        match self.active.lock().unwrap().get(&id) {
            Some(c) => {
                c.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Bu süreçte sürenlerin hepsini duraklatır (çıkışta). Duraklatılanların sayısı.
    pub fn pause_all(&self) -> usize {
        let active = self.active.lock().unwrap();
        for c in active.values() {
            c.store(true, Ordering::SeqCst);
        }
        active.len()
    }

    /// Bu süreçte süren indirme ve senkronizasyon denetimi kalmayana kadar bekler (en çok `limit`).
    pub async fn wait_idle(&self, limit: Duration) {
        let until = Instant::now() + limit;
        while (!self.active.lock().unwrap().is_empty()
            || !self.sync_checking.lock().unwrap().is_empty())
            && Instant::now() < until
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[cfg(not(fjall))]
    pub(super) fn save_sync_stamp(&self, id: DownloadId, stamp: download::SyncStamp) {
        let mut map: HashMap<DownloadId, download::SyncStamp> = self
            .store
            .setting(SYNC_STAMPS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        map.insert(id, stamp);
        let _ = self.store.set_setting(SYNC_STAMPS_KEY, &map);
    }

    pub(super) fn sync_stamp(&self, id: DownloadId) -> Option<download::SyncStamp> {
        let map: HashMap<DownloadId, download::SyncStamp> = self
            .store
            .setting(SYNC_STAMPS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        map.get(&id).cloned()
    }

    pub(super) fn remove_sync_stamp(&self, id: DownloadId) {
        if let Ok(Some(mut map)) = self
            .store
            .setting::<HashMap<DownloadId, download::SyncStamp>>(SYNC_STAMPS_KEY)
            && map.remove(&id).is_some()
        {
            let _ = self.store.set_setting(SYNC_STAMPS_KEY, &map);
        }
    }

    /// Listeden siler. `delete_partial` ise yarım `.akis.part` ve yan dosyası da silinir;
    /// tamamlanmış dosyaya asla dokunulmaz.
    pub fn remove(&self, id: DownloadId, delete_partial: bool) -> Result<(), ManagerError> {
        let rec = self.stopped(id)?;
        if delete_partial && rec.status != Status::Done {
            self::delete_partial(&rec);
        }
        self.private_headers.lock().unwrap().remove(&id);
        self.remove_sync_stamp(id);
        self.store.remove(id)?;
        self.emit(Event::Removed { id });
        Ok(())
    }

    /// Kayıttan motor seçenekleri: indirmenin kendi ayarı → site kuralı → genel ayar.
    pub(super) fn options(&self, rec: &Record) -> DownloadOptions {
        let mut opts = self.options_for(&rec.url, rec.dir.clone(), &rec.settings);
        if let Some(priv_hdrs) = self.private_headers.lock().unwrap().get(&rec.id).cloned() {
            for (k, v) in priv_hdrs {
                opts.headers
                    .retain(|(b, _)| !b.eq_ignore_ascii_case(k.trim()));
                opts.headers.push((k, v));
            }
        }
        opts.name = rec.name.clone();
        opts.expected_sha256 = rec.expected_sha256.clone();
        opts.hold = self.held.lock().unwrap().get(&rec.id).cloned();
        opts
    }

    /// Adres, klasör ve indirme ayarından istek seçenekleri: site kuralı, UA, giriş, proxy.
    fn options_for(&self, raw: &str, dir: PathBuf, settings: &DownloadSettings) -> DownloadOptions {
        let prefs = self.preferences();
        // S3: her başlatmada yeni imzalı HTTPS adresi; kural, proxy ve UA onun sunucusuna göre.
        let s3 = raw.starts_with("s3://");
        let effective = if s3 {
            self.presign_s3(raw).unwrap_or_else(|_| raw.to_string())
        } else {
            raw.to_string()
        };
        let raw = effective.as_str();
        let mut opts = DownloadOptions::new(raw.to_string(), dir);
        opts.allow_insecure_http = self.allow_insecure_http.load(Ordering::Relaxed);
        opts.allow_more_connections = prefs.allow_more_connections;
        opts.ignore_mtime = prefs.ignore_mtime;
        opts.mark_origin = prefs.mark_origin;
        opts.server_time = prefs.server_time;
        opts.mirrors = settings.mirrors.clone();
        opts.plan.sequential = settings.sequential;
        opts.ftp_active = settings.ftp_active;
        let base = self.network();
        let Ok(url) = url::Url::parse(raw) else {
            opts.network = base;
            return opts;
        };
        let eff = rules::resolve(&self.rules.read().unwrap(), &url, settings);
        opts.headers = eff.headers;
        let has =
            |h: &[(String, String)], k: &str| h.iter().any(|(n, _)| n.eq_ignore_ascii_case(k));
        let ua = eff.user_agent.or_else(|| {
            if has(&opts.headers, "user-agent") {
                return None;
            }
            match &prefs.user_agent {
                UaMode::Browser => Some(crate::browser::default_user_agent()),
                UaMode::Custom { value } if !value.trim().is_empty() => {
                    Some(value.trim().to_string())
                }
                _ => None,
            }
        });
        if let Some(ua) = ua {
            opts.headers
                .retain(|(k, _)| !k.eq_ignore_ascii_case("user-agent"));
            opts.headers.push(("User-Agent".into(), ua));
        }
        if !s3
            && !has(&opts.headers, "authorization")
            && let Some(auth) = self.authorization(&url)
        {
            opts.headers.push(("Authorization".into(), auth));
        }
        opts.network = match eff.proxy {
            Some(p) => base.with_proxy(p.to_proxy()),
            None => base,
        };
        opts.trusted_certs = eff.trusted_certs;
        // Site kuralı bu sitede şifresiz HTTP'ye izin veriyorsa (genel ayar kapalıyken de).
        opts.allow_insecure_http |= eff.allow_http;
        let profile = url
            .host_str()
            .and_then(|h| self.store.host(h).ok().flatten());
        // Sınırı öğrenilmemiş sunucuda bağlantılar kademeli açılır: bir anda çok bağlantı açan
        // IP'yi engelleyen ya da fazla bağlantıyı yavaşlatan sunucular var. Fazla bağlantı
        // toplam hızı düşürürse geri çekilip sınır öğrenilir; öğrenildiyse o sayıyla doğrudan
        // açılır.
        let limit = profile.as_ref().and_then(|p| p.max_connections);
        opts.ramp = limit.is_none();
        let proven = profile.as_ref().and_then(|p| p.proven_connections);
        let auto = prefs.auto_connections
            && eff.connections.is_none()
            && prefs.connections >= download::DEFAULT_CONNECTIONS;
        let best = profile.as_ref().and_then(|p| p.best_connections);
        opts.best_connections = best;
        // Öğrenilen sınır bir tavan. HTTP/2'de daha azıyla başlayıp en fazla
        // bu sayıya kadar denemek mümkün. Elle seçileni motor değiştirmez.
        opts.auto_max = auto.then_some(
            limit
                .unwrap_or(download::AUTO_MAX_CONNECTIONS)
                .min(download::AUTO_MAX_CONNECTIONS),
        );
        opts.connections = match eff.connections {
            Some(n) => n,
            // Bu sunucuda en iyi sayı daha önce bulunduysa onunla başlanır.
            None if auto && limit.is_none() => best
                .unwrap_or(0)
                .min(download::AUTO_MAX_CONNECTIONS)
                .max(prefs.connections),
            // Kullanıcı sayı vermediyse sunucunun öğrenilen sınırı da gözetilir (C06).
            None => limit.map_or(prefs.connections, |l| prefs.connections.min(l.max(1))),
        };
        // Sunucu bu sayıyı daha önce sınır görmeden kaldırdıysa kademe basamaksız çıkar. İlk kez
        // görülen sunucuda 4 → 8 → 16 basamakları korunur: aradaki bir sınırda IP engeli olmasın.
        opts.ramp_jump = proven.is_some_and(|n| n >= opts.connections);
        // Küçük dosyayı paylaşan bağlantı sayısı da öğrenilerek artar: sunucunun sorunsuz
        // kaldırdığının iki katı (4, 8 …), öğrenilmiş sınırın ve kullanıcının sayısının altında.
        opts.fan = proven
            .map_or(download::FAN_UNKNOWN, |n| {
                (n * 2).next_power_of_two().max(download::FAN_UNKNOWN)
            })
            .min(limit.unwrap_or(usize::MAX))
            .min(opts.connections);
        // Sunucu aynı portta `h3` bildirdiyse önce HTTP/3 denenir (#1).
        opts.http3 = self.http3_for(&url);
        opts
    }

    /// Aynı sunucudan süren ya da sırada bekleyen başka indirme var mı.
    fn others_on(&self, id: DownloadId, host: &str) -> bool {
        self.store.active(200).is_ok_and(|(all, _)| {
            all.iter().any(|r| {
                r.id != id
                    && url::Url::parse(&r.url)
                        .is_ok_and(|u| u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(host)))
            })
        })
    }

    fn launch(self: &Arc<Self>, rec: Record) {
        let id = rec.id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active.lock().unwrap().insert(id, cancel.clone());
        let mut opts = self.options(&rec);
        opts.record_device = self.store.device();
        let cfg = self.throttle_config();
        let init_bps = throttle::effective_limit_bps(&cfg, id, rec.queue_id, cfg.window_hour());
        let bucket = Arc::new(throttle::TokenBucket::with_quota(
            init_bps,
            self.quota_meter.clone(),
            cancel.clone(),
        ));
        self.limiters
            .lock()
            .unwrap()
            .insert(id, (rec.queue_id, bucket.clone()));
        opts.limiter = Some(bucket.clone());
        self.keeps
            .lock()
            .unwrap()
            .insert(id, (opts.keep.clone(), opts.report.clone()));
        let host = url::Url::parse(&rec.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase));
        let had_progress = rec.downloaded > 0;
        opts.series = host.as_deref().is_some_and(|h| self.others_on(id, h));

        let (tx, mut rx) = watch::channel(Progress::default());
        let me = self.clone();
        // Dosya zaten diskte: site molası, kota ve proxy onu ilgilendirmez.
        let adopting = self.adopts.lock().unwrap().remove(&id);
        let local = adopting.is_some();
        tokio::spawn(async move {
            // Site istekleri geri çeviriyorsa sırası gelene kadar dinlenir (§4.2); veri kotası
            // doluysa pencere kayana kadar bekler (C12).
            let rested = match &host {
                Some(h) if !local => me.rest_site(id, h, &cancel).await,
                _ => true,
            };
            // Seçili uzak PAC henüz yüklenmediyse önce o yüklenir. Yüklenemezse bağlantı kapalı
            // kalır: indirme sunucuya hiç gitmeden, nedeniyle birlikte hata verir (D01).
            if !local && let Err(e) = me.ensure_pac_loaded().await {
                let _ = me.store.set_failure(
                    id,
                    Status::Failed,
                    Some(&format!(
                        "{e}. Proxy ayarı PAC olduğu için doğrudan bağlanılmadı."
                    )),
                    Some(crate::explain::Code::Proxy),
                );
                me.active.lock().unwrap().remove(&id);
                me.keeps.lock().unwrap().remove(&id);
                me.live.lock().unwrap().remove(&id);
                me.limiters.lock().unwrap().remove(&id);
                me.requeue.lock().unwrap().remove(&id);
                me.relaunch.lock().unwrap().remove(&id);
                me.emit_record(id);
                return;
            }
            if !rested || (!local && !me.wait_quota(id, &cancel).await) {
                let requeue = me.requeue.lock().unwrap().remove(&id);
                let status = if requeue {
                    Status::Queued
                } else {
                    Status::Paused
                };
                let _ = me.store.set_status(id, status, None);
                me.active.lock().unwrap().remove(&id);
                me.keeps.lock().unwrap().remove(&id);
                me.live.lock().unwrap().remove(&id);
                me.limiters.lock().unwrap().remove(&id);
                me.emit_record(id);
                if me.relaunch.lock().unwrap().remove(&id) {
                    let _ = me.resume(id);
                }
                return;
            }
            let fwd = {
                let me = me.clone();
                tokio::spawn(async move {
                    let mut last: Option<Progress> = None;
                    let mut saved = Instant::now();
                    while rx.changed().await.is_ok() {
                        let p = rx.borrow_and_update().clone();
                        if let Some(d) = &p.detail {
                            me.live.lock().unwrap().insert(id, d.clone());
                        }
                        me.emit(Event::Progress {
                            id,
                            downloaded: p.downloaded,
                            total: p.total,
                            bps: p.bytes_per_sec,
                            connections: p.connections,
                            name: p.name.clone(),
                            detail: p.detail.clone(),
                        });
                        if saved.elapsed() >= SAVE_EVERY
                            && !(cfg!(fjall) && p.connections == 0 && p.total == Some(p.downloaded))
                        {
                            // Süren aktarım kota defterine saniyede bir yazılır (C12).
                            me.flush_quota();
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
            let report = opts.report.clone();
            let result = match (&rec.settings.video, &rec.settings.gallery) {
                _ if local => {
                    let dir = rec.dir.clone();
                    drop(tx);
                    tokio::task::spawn_blocking(move || match adopting {
                        Some(a) => adopt::take(&a, &dir),
                        None => Err(DownloadError::Paused),
                    })
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(e).into()))
                }
                (_, Some(spec)) => {
                    let limiter = opts.limiter.clone();
                    me.run_gallery_record(&rec, spec, limiter, tx, cancel).await
                }
                (Some(spec), _) => {
                    let net = opts.network.config().clone();
                    me.run_video(&rec, spec, net, init_bps, tx, cancel).await
                }
                _ => download::run(opts, Some(tx), cancel).await,
            };
            // `tx` run ile düştü; son ilerleme sonuçtan önce işlenir.
            let mut progressed = had_progress;
            if let Ok(Some(p)) = fwd.await {
                progressed |= p.downloaded > 0;
                // Başarıda boyut, ad ve indirilen baytlar bitiş kaydında zaten var.
                if !cfg!(fjall) || result.is_err() {
                    let _ = me
                        .store
                        .update_progress(id, p.downloaded, p.total, p.name.as_deref());
                }
            }
            let report = report.lock().unwrap().clone();
            let learned = host
                .as_deref()
                .filter(|_| !local)
                .map(|h| me.learn(h, &report, &result));
            #[cfg(not(fjall))]
            drop(learned);
            me.log_report(id, &report);
            let requeue = me.requeue.lock().unwrap().remove(&id);
            // Sınırlayıcıdan geçmeyen aktarım (FTP) kotaya bitince sayılır.
            #[cfg(not(fjall))]
            if let Ok(o) = &result
                && bucket.quota_counted() == 0
                && !local
            {
                let _ = me.record_quota_bytes(o.size.saturating_sub(rec.downloaded));
            }
            if !cfg!(fjall) || result.is_err() {
                me.flush_quota();
            }
            let quota_paused =
                !requeue && bucket.quota_hit() && matches!(result, Err(DownloadError::Paused));
            let _ = match &result {
                Ok(o) => {
                    settle::mark(&me.store, id, &o.path);
                    let stamp = download::SyncStamp {
                        etag: o.etag.clone(),
                        last_modified: o.last_modified.clone(),
                        size: Some(o.size),
                    };
                    #[cfg(fjall)]
                    let r = {
                        let (host, protocol) = learned.map(|(h, p)| (Some(h), p)).unwrap_or_default();
                        let uncounted = if bucket.quota_counted() == 0 && !local {
                            o.size.saturating_sub(rec.downloaded)
                        } else {
                            0
                        };
                        let metadata = crate::state::FinishMetadata {
                            stamp,
                            host,
                            protocol,
                            ledger: None,
                            category: me.final_category(&o.path),
                        };
                        me.finish_with_quota(id, o, uncounted, metadata)
                    };
                    #[cfg(not(fjall))]
                    let r = {
                        let r = me.store.finish(id, &o.path, o.size, &o.sha256, &o.checks);
                        me.save_sync_stamp(id, stamp);
                        me.reclassify(id, &o.path);
                        r
                    };
                    if r.is_ok() {
                        // Kaynak + Referer üstverisi (#9): gizli indirmelerde (B16) diske Referer yazılmaz.
                        if me.preferences().mark_origin && !rec.settings.private {
                            let referer = rec
                                .settings
                                .headers
                                .iter()
                                .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                                .map(|(_, v)| v.as_str());
                            if referer.is_some() {
                                let _ = ecosystem::apply_origin_with_referrer(
                                    &o.path,
                                    Some(&rec.url),
                                    referer,
                                );
                            }
                        }
                        me.after_finish(id);
                        settle::settle(&me.store, id, &o.path);
                    }
                    r
                }
                Err(DownloadError::Paused) if requeue => {
                    me.store.set_status(id, Status::Queued, None)
                }
                // Kota doldu: hata değil; kayıt nedeniyle "sırada" bekler, aşağıda yeniden başlar.
                Err(DownloadError::Paused) if quota_paused => me.store.set_status(
                    id,
                    Status::Queued,
                    Some(&throttle::quota_wait_message(&me.quota_status())),
                ),
                Err(DownloadError::Paused) => me.store.set_status(id, Status::Paused, None),
                // Yarıda kalmış indirmenin adresi artık dosyayı vermiyor: süresi dolmuş
                // bağlantı. Yeni adres beklenir (C10).
                Err(e @ DownloadError::Status(401 | 403 | 404 | 410)) if progressed => {
                    me.store.mark_needs_link(
                        id,
                        &format!(
                            "Bağlantının süresi dolmuş görünüyor ({e}). Yeni bağlantıyı verin; aynı dosya olduğu doğrulanıp kaldığı yerden sürer."
                        ),
                    )
                }
                Err(e) => match me.retry_slot(id) {
                    // Kuyruk yeniden deneyecek: sonuna alınır, sırası gelince yeniden başlar.
                    Some((q, n, max)) => me
                        .store
                        .set_failure(
                            id,
                            Status::Queued,
                            Some(&format!("{e} — yeniden denenecek ({n}/{max})")),
                            Some(e.code()),
                        )
                        .and_then(|_| me.store.assign_queue(&[id], Some(q))),
                    None => me.store.set_failure(
                        id,
                        Status::Failed,
                        Some(&e.to_string()),
                        Some(e.code()),
                    ),
                },
            };
            if result.is_ok() {
                me.retried.lock().unwrap().remove(&id);
                me.private_headers.lock().unwrap().remove(&id);
            }
            me.active.lock().unwrap().remove(&id);
            me.keeps.lock().unwrap().remove(&id);
            me.live.lock().unwrap().remove(&id);
            me.limiters.lock().unwrap().remove(&id);
            // Geri alma süresindeki kayıt listede görünmez.
            if !me.store.is_deleting(id).unwrap_or(false) {
                me.emit_record(id);
            }
            if (me.relaunch.lock().unwrap().remove(&id) || quota_paused)
                && matches!(result, Err(DownloadError::Paused))
            {
                let _ = me.resume(id);
            }
            // Boşalan yer eski kuyruğa; indirme bu arada başka kuyruğa taşındıysa oraya da.
            let now_in = me.store.get(id).ok().and_then(|r| r.queue_id);
            for q in [rec.queue_id, now_in.filter(|q| Some(*q) != rec.queue_id)]
                .into_iter()
                .flatten()
            {
                me.pump(q);
            }
        });
    }

    fn final_category(&self, path: &std::path::Path) -> Option<String> {
        let name = path.file_name().map(|n| n.to_string_lossy());
        categories::classify(&self.categories(), name.as_deref(), None).map(|c| c.id.clone())
    }

    /// Ad ilk yanıtta belli olduysa ve kategori Genel kaldıysa yeniden sınıflandırır
    /// (dosya taşınmaz).
    #[cfg(not(fjall))]
    fn reclassify(&self, id: DownloadId, path: &std::path::Path) {
        let Ok(rec) = self.store.get(id) else { return };
        if rec
            .category
            .as_deref()
            .is_some_and(|c| c != categories::GENERAL)
        {
            return;
        }
        if let Some(c) = self.final_category(path)
            && rec.category.as_deref() != Some(c.as_str())
        {
            let _ = self.store.set_category(id, Some(&c));
        }
    }

    /// Site dinlendiriliyorsa bekler (kayıt "sırada" görünür). Duraklatılırsa `false`.
    async fn rest_site(&self, id: DownloadId, host: &str, cancel: &AtomicBool) -> bool {
        let until = match self.store.host(host) {
            Ok(Some(HostProfile {
                backoff_until: Some(t),
                ..
            })) if t > now_ms() => t,
            _ => return true,
        };
        let secs = (until - now_ms()) / 1000 + 1;
        let _ = self.store.set_status(
            id,
            Status::Queued,
            Some(&format!(
                "{host} istekleri geri çevirdi; site {secs} sn dinlendiriliyor, sonra kendiliğinden başlar."
            )),
        );
        self.emit_record(id);
        while now_ms() < until {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let _ = self.store.set_status(id, Status::Running, None);
        self.emit_record(id);
        true
    }

    /// Sunucu profilini günceller: bağlantı sınırı, ilk yanıt süresi, protokol, geri çekilme.
    fn learn(
        &self,
        host: &str,
        r: &RunReport,
        result: &Result<download::Outcome, DownloadError>,
    ) -> (HostProfile, Option<protocol_cache::HostProtocolProfile>) {
        let group = cfg!(fjall) && result.is_ok();
        let mut protocol = None;
        let mut p = self
            .store
            .host(host)
            .ok()
            .flatten()
            .unwrap_or_else(|| HostProfile {
                host: host.into(),
                ..Default::default()
            });
        p.ttfb_ms = r.ttfb_ms.or(p.ttfb_ms);
        p.protocol = r.protocol.clone().or(p.protocol);
        // Yoklama yapılan HTTP indirmesi CDN'i yeniden söyler (artık yoksa silinir).
        if let Some(proto_str) = r.protocol.as_deref().filter(|v| v.starts_with("HTTP")) {
            p.cdn = r.cdn.clone();
            let negotiated = match proto_str {
                "HTTP/3" => protocol_cache::HttpProtocol::Http3,
                "HTTP/2" => protocol_cache::HttpProtocol::Http2,
                _ => protocol_cache::HttpProtocol::Http1,
            };
            // HTTP/3 olmadıysa sunucu bir süre yalnızca TCP'den denenir (#1).
            if r.h3_failed {
                let _ = self.record_h3_failure(host);
            }
            if group {
                protocol = Some(self.negotiated_profile(host, negotiated, r.alt_svc.as_deref()));
            } else {
                let _ = self.record_host_protocol(host, negotiated, r.alt_svc.as_deref());
            }
        }
        p.ranges = r.ranges.or(p.ranges);
        if let Some(l) = r.limit {
            p.max_connections = Some(l);
        }
        // Sınır görülmeden biten indirme: sunucu bu kadar bağlantıyı kaldırdı.
        if result.is_ok() && r.limit.is_none() {
            p.proven_connections = p.proven_connections.max(r.peak);
        }
        if let Some(n) = r.best {
            p.best_connections = Some(n);
        }
        if r.limit.is_some() {
            p.proven_connections = None;
            p.best_connections = None;
        }
        let refused = matches!(result, Err(DownloadError::RateLimited { .. }));
        if refused {
            let step = SITE_BACKOFF_BASE.saturating_mul(1 << p.backoff_level.min(10));
            let wait = step
                .max(Duration::from_secs(r.retry_after_secs.unwrap_or(0)))
                .min(SITE_BACKOFF_MAX);
            p.backoff_until = Some(now_ms() + wait.as_millis() as i64);
            p.backoff_level = p.backoff_level.saturating_add(1);
        } else if result.is_ok() {
            p.backoff_until = None;
            p.backoff_level = 0;
        }
        if !group {
            let _ = self.store.put_host(&p);
        }
        (p, protocol)
    }

    fn log_report(&self, id: DownloadId, r: &RunReport) {
        for m in &r.mirrors {
            let text = match (&m.note, m.used) {
                (Some(n), _) => format!("{}: {n} ({} bayt)", m.url, m.bytes),
                (None, true) => format!("{}: kullanıldı, {} bayt", m.url, m.bytes),
                (None, false) => format!("{}: kullanılmadı", m.url),
            };
            let _ = self.store.log(id, "mirror", Some(&text));
        }
        if let Some(l) = r.limit {
            let _ = self.store.log(
                id,
                "server_limit",
                Some(&format!("sunucu en çok {l} bağlantı kabul ediyor")),
            );
        }
        if r.reopened > 0 {
            let _ = self.store.log(
                id,
                "reopened",
                Some(&format!(
                    "{} yavaş veya susan bağlantı yenilendi",
                    r.reopened
                )),
            );
        }
    }
}

fn delete_partial(rec: &Record) {
    if rec.settings.video.is_some() {
        let _ = std::fs::remove_dir_all(video_run::work_dir(&rec.dir, rec.id));
        return;
    }
    // Galeride inen resimler kalır (J02).
    if rec.settings.gallery.is_some() {
        return;
    }
    if let Some(name) = &rec.name {
        let part = rec.dir.join(format!("{name}{PART_SUFFIX}"));
        let _ = std::fs::remove_file(part.with_extension("part.json"));
        let _ = std::fs::remove_file(part);
    }
}

/// Bitmiş ama dosyası diskte olmayan kayıtlar.
fn mark_missing(l: &mut [Record]) {
    for r in l {
        r.missing = r.status == Status::Done && r.path.as_ref().is_some_and(|p| !p.exists());
    }
}
