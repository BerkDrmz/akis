//! SQLite (WAL) durum deposu: indirme listesi, olay günlüğü, şema göçleri.
//!
//! Gerçek ilerleme kaynağı `.akis.part.json` yan dosyasıdır; buradaki `downloaded`
//! liste için yaklaşık değerdir (en çok saniyede bir yazılır). Uygulama çökse bile
//! liste tutarlı kalır: açılışta "running" kalan kayıtlar "paused" olur.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::checksum::Check;
use crate::explain::Code;
use crate::rules::DownloadSettings;
use crate::schedule::Schedule;

pub type DownloadId = i64;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("veritabanı: {0}")]
    Sql(#[from] rusqlite::Error),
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

    fn parse(s: &str) -> Status {
        match s {
            "queued" => Status::Queued,
            "running" => Status::Running,
            "paused" => Status::Paused,
            "done" => Status::Done,
            _ => Status::Failed,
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
#[derive(Debug, Clone, Default)]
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

/// Sırayla uygulanan göçler. Var olan bir maddeyi asla değiştirmeyin; yenisini ekleyin.
const MIGRATIONS: &[&str] = &[
    // 1: ilk şema
    "CREATE TABLE downloads (
        id              INTEGER PRIMARY KEY,
        url             TEXT    NOT NULL,
        dir             TEXT    NOT NULL,
        name            TEXT,
        status          TEXT    NOT NULL CHECK (status IN ('queued','running','paused','done','failed')),
        size            INTEGER,
        downloaded      INTEGER NOT NULL DEFAULT 0,
        connections     INTEGER NOT NULL,
        expected_sha256 TEXT,
        sha256          TEXT,
        path            TEXT,
        error           TEXT,
        created_at      INTEGER NOT NULL,
        updated_at      INTEGER NOT NULL,
        finished_at     INTEGER
    );
    CREATE INDEX downloads_status ON downloads(status);
    CREATE TABLE events (
        id          INTEGER PRIMARY KEY,
        download_id INTEGER NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
        at          INTEGER NOT NULL,
        kind        TEXT    NOT NULL,
        detail      TEXT
    );
    CREATE INDEX events_download ON events(download_id, at);",
    // 2: ayarlar (anahtar → JSON değer)
    "CREATE TABLE settings (
        key        TEXT PRIMARY KEY,
        value      TEXT NOT NULL,
        updated_at INTEGER NOT NULL
    );",
    // 3: indirme başına ayarlar, yeni bağlantı bekleme, sunucu profilleri
    "ALTER TABLE downloads ADD COLUMN settings TEXT;
    ALTER TABLE downloads ADD COLUMN needs_link INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE hosts (
        host            TEXT PRIMARY KEY,
        max_connections INTEGER,
        ttfb_ms         INTEGER,
        protocol        TEXT,
        ranges          INTEGER,
        backoff_until   INTEGER,
        backoff_level   INTEGER NOT NULL DEFAULT 0,
        updated_at      INTEGER NOT NULL
    );",
    // 4: kuyruklar, kategori, açıklama, geri alınabilir silme
    "CREATE TABLE queues (
        id         INTEGER PRIMARY KEY,
        name       TEXT    NOT NULL,
        kind       TEXT    NOT NULL DEFAULT 'user' CHECK (kind IN ('main','sync','user')),
        max_active INTEGER NOT NULL DEFAULT 3,
        running    INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    );
    INSERT INTO queues (id, name, kind, created_at) VALUES (1, 'Ana kuyruk', 'main', 0), (2, 'Senkronizasyon', 'sync', 0);
    ALTER TABLE downloads ADD COLUMN queue_id INTEGER REFERENCES queues(id) ON DELETE SET NULL;
    ALTER TABLE downloads ADD COLUMN queue_pos INTEGER;
    ALTER TABLE downloads ADD COLUMN category TEXT;
    ALTER TABLE downloads ADD COLUMN note TEXT;
    ALTER TABLE downloads ADD COLUMN deleting_at INTEGER;
    ALTER TABLE downloads ADD COLUMN delete_file INTEGER NOT NULL DEFAULT 0;
    UPDATE downloads SET queue_id = 1, queue_pos = id WHERE status = 'queued';
    CREATE INDEX downloads_queue ON downloads(queue_id, queue_pos);",
    // 5: kuyruk zamanlaması (JSON)
    "ALTER TABLE queues ADD COLUMN schedule TEXT;",
    // 6: özet doğrulamaları (JSON), ertelenmiş ad, güvenli yeniden indirme
    "ALTER TABLE downloads ADD COLUMN checks TEXT;
    ALTER TABLE downloads ADD COLUMN pending_name TEXT;
    ALTER TABLE downloads ADD COLUMN replaces TEXT;",
    // 7: son deneme ve indirmede geçen süre (B01). Her durum değişikliğinde tetikleyiciyle:
    // "running"e geçişte başlangıç yazılır, çıkışta geçen süre eklenir.
    "ALTER TABLE downloads ADD COLUMN started_at INTEGER;
    ALTER TABLE downloads ADD COLUMN active_ms INTEGER NOT NULL DEFAULT 0;
    CREATE TRIGGER downloads_attempt AFTER UPDATE OF status ON downloads
    WHEN NEW.status IS NOT OLD.status
    BEGIN
        UPDATE downloads SET
            active_ms = active_ms + CASE
                WHEN OLD.status = 'running' AND OLD.started_at IS NOT NULL
                THEN MAX(0, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - OLD.started_at)
                ELSE 0 END,
            started_at = CASE
                WHEN NEW.status = 'running' THEN CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
                ELSE started_at END
        WHERE id = NEW.id;
    END;
    CREATE TRIGGER downloads_attempt_new AFTER INSERT ON downloads
    WHEN NEW.status = 'running'
    BEGIN
        UPDATE downloads SET started_at = CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
        WHERE id = NEW.id;
    END;",
    // 8: hata açıklayıcının kodu (§13 madde 10); metin `error`'da kalır.
    "ALTER TABLE downloads ADD COLUMN error_code TEXT;",
    // 9: sunucunun sorunsuz kaldırdığı bağlantı sayısı.
    "ALTER TABLE hosts ADD COLUMN proven_connections INTEGER;",
    // 10: sunucunun arkasındaki CDN (C03).
    "ALTER TABLE hosts ADD COLUMN cdn TEXT;",
    // 11: otomatik kipte en iyi bulunan bağlantı sayısı.
    "ALTER TABLE hosts ADD COLUMN best_connections INTEGER;",
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const COLUMNS: &str = "id, url, dir, name, status, size, downloaded, connections, expected_sha256, sha256, path, error, created_at, updated_at, finished_at, settings, needs_link, queue_id, queue_pos, category, note, checks, pending_name, replaces, started_at, active_ms, error_code";

fn record(row: &Row<'_>) -> rusqlite::Result<Record> {
    Ok(Record {
        id: row.get(0)?,
        url: row.get(1)?,
        dir: PathBuf::from(row.get::<_, String>(2)?),
        name: row.get(3)?,
        status: Status::parse(&row.get::<_, String>(4)?),
        size: row.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        downloaded: row.get::<_, i64>(6)? as u64,
        connections: row.get::<_, i64>(7)? as usize,
        expected_sha256: row.get(8)?,
        sha256: row.get(9)?,
        path: row.get::<_, Option<String>>(10)?.map(PathBuf::from),
        error: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
        finished_at: row.get(14)?,
        settings: row
            .get::<_, Option<String>>(15)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default(),
        needs_link: row.get::<_, i64>(16)? != 0,
        queue_id: row.get(17)?,
        queue_pos: row.get(18)?,
        category: row.get(19)?,
        note: row.get(20)?,
        missing: false,
        checks: row
            .get::<_, Option<String>>(21)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default(),
        pending_name: row.get(22)?,
        replaces: row.get::<_, Option<String>>(23)?.map(PathBuf::from),
        started_at: row.get(24)?,
        active_ms: row.get::<_, Option<i64>>(25)?.unwrap_or(0),
        error_code: row.get::<_, Option<String>>(26)?.map(|c| Code::parse(&c)),
    })
}

fn checks_json(list: &[Check]) -> Option<String> {
    (!list.is_empty()).then(|| serde_json::to_string(list).unwrap_or_default())
}

fn settings_json(s: &DownloadSettings) -> Option<String> {
    (!s.is_empty()).then(|| serde_json::to_string(s).unwrap_or_default())
}

fn queue(row: &Row<'_>) -> rusqlite::Result<Queue> {
    Ok(Queue {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: match row.get::<_, String>(2)?.as_str() {
            "main" => QueueKind::Main,
            "sync" => QueueKind::Sync,
            _ => QueueKind::User,
        },
        max_active: row.get::<_, i64>(3)?.max(1) as usize,
        running: row.get::<_, i64>(4)? != 0,
        schedule: row
            .get::<_, Option<String>>(5)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default(),
        next_start: None,
        next_stop: None,
    })
}

const HOST_COLUMNS: &str = "host, max_connections, ttfb_ms, protocol, ranges, backoff_until, backoff_level, updated_at, proven_connections, cdn, best_connections";

fn host_profile(row: &Row<'_>) -> rusqlite::Result<HostProfile> {
    Ok(HostProfile {
        host: row.get(0)?,
        max_connections: row.get::<_, Option<i64>>(1)?.map(|v| v as usize),
        ttfb_ms: row.get::<_, Option<i64>>(2)?.map(|v| v as u64),
        protocol: row.get(3)?,
        ranges: row.get::<_, Option<i64>>(4)?.map(|v| v != 0),
        backoff_until: row.get(5)?,
        backoff_level: row.get::<_, i64>(6)? as u32,
        updated_at: row.get(7)?,
        proven_connections: row.get::<_, Option<i64>>(8)?.map(|v| v as usize),
        cdn: row.get(9)?,
        best_connections: row.get::<_, Option<i64>>(10)?.map(|v| v as usize),
    })
}

fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(any(windows, all(test, target_os = "macos")))]
/// Bütün kayıtlar, silinmeyi bekleyenler dâhil.
pub(super) struct Export {
    pub jobs: Vec<(Record, Option<(i64, bool)>)>,
    pub events: Vec<(DownloadId, LogEntry)>,
    pub queues: Vec<Queue>,
    pub hosts: Vec<HostProfile>,
    pub settings: std::collections::BTreeMap<String, String>,
}

#[cfg(all(test, any(windows, target_os = "macos")))]
impl Store {
    /// Ölçümde Fjall'ın Mac'teki kalıcılığıyla eşitlemek için: her değişiklik diske iner.
    pub(super) fn full_sync(&self) {
        self.with(|c| {
            c.pragma_update(None, "synchronous", "FULL")?;
            c.pragma_update(None, "fullfsync", "ON")
        })
        .unwrap();
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
pub(super) fn first_schema(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(MIGRATIONS[0])?;
    c.pragma_update(None, "user_version", 1)
}

pub struct Store {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Store {
    /// Dosyayı açar (yoksa oluşturur), WAL'a geçer ve göçleri uygular.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut s = Self::setup(Connection::open(path)?)?;
        s.path = Some(path.to_path_buf());
        Ok(s)
    }

    /// Dosya yolu (bellek içi depoda `None`).
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    #[cfg(any(windows, all(test, target_os = "macos")))]
    /// `old`'un tutarlı kopyasını (günlüğündekiler dâhil) `copy`'ye alıp onu açar. Şema
    /// yükseltmeleri yalnız kopyada yapılır.
    pub(super) fn open_copy(old: &Path, copy: &Path) -> Result<Self, StoreError> {
        use rusqlite::OpenFlags;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let c = Connection::open_with_flags(old, flags)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute("VACUUM INTO ?1", [path_text(copy)])?;
        Self::open(copy)
    }

    #[cfg(any(windows, all(test, target_os = "macos")))]
    pub(super) fn export(&self) -> Result<Export, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS}, deleting_at, delete_file FROM downloads ORDER BY id"
            ))?;
            let jobs = st.query_map([], |r| {
                let at: Option<i64> = r.get("deleting_at")?;
                let file: bool = r.get("delete_file")?;
                Ok((record(r)?, at.map(|at| (at, file))))
            })?;
            let jobs = jobs.collect::<rusqlite::Result<_>>()?;
            let mut st =
                c.prepare("SELECT download_id, at, kind, detail FROM events ORDER BY id")?;
            let events = st.query_map([], |r| {
                let entry = LogEntry {
                    at: r.get(1)?,
                    kind: r.get(2)?,
                    detail: r.get(3)?,
                };
                Ok((r.get(0)?, entry))
            })?;
            let events = events.collect::<rusqlite::Result<_>>()?;
            let mut st = c.prepare(
                "SELECT id, name, kind, max_active, running, schedule FROM queues ORDER BY id",
            )?;
            let queues = st.query_map([], queue)?.collect::<rusqlite::Result<_>>()?;
            let mut st = c.prepare(&format!("SELECT {HOST_COLUMNS} FROM hosts"))?;
            let hosts = (st.query_map([], host_profile)?).collect::<rusqlite::Result<_>>()?;
            let mut st = c.prepare("SELECT key, value FROM settings")?;
            let settings = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let settings = settings.collect::<rusqlite::Result<_>>()?;
            Ok(Export {
                jobs,
                events,
                queues,
                hosts,
                settings,
            })
        })
    }

    /// Testler için bellek içi depo.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL: okuyucular yazarı beklemez; CLI ve uygulama aynı dosyayı paylaşabilir.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Tek tek değişiklikler diski beklemez; bitti kaydını [`Self::settle`] kalıcılaştırır.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let found: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(StoreError::TooNew {
                found,
                supported: SCHEMA_VERSION,
            });
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
            path: None,
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(f(&conn)?)
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        self.with(|c| c.pragma_query_value(None, "user_version", |r| r.get(0)))
    }

    pub(crate) fn insert_soon(
        &self,
        d: &NewDownload,
        status: Status,
    ) -> Result<Record, StoreError> {
        self.insert(d, status)
    }

    pub(crate) fn confirm(&self) -> Result<(), StoreError> {
        Ok(())
    }

    pub(crate) fn device(&self) -> Option<u64> {
        None
    }

    pub fn insert(&self, d: &NewDownload, status: Status) -> Result<Record, StoreError> {
        let t = now_ms();
        let id = self.with(|c| {
            c.execute(
                "INSERT INTO downloads (url, dir, name, status, connections, expected_sha256, settings, created_at, updated_at, queue_id, queue_pos, category, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9,
                   CASE WHEN ?9 IS NULL THEN NULL ELSE (SELECT COALESCE(MAX(queue_pos), 0) + 1 FROM downloads WHERE queue_id = ?9) END,
                   ?10, ?11)",
                params![d.url, path_text(&d.dir), d.name, status.as_str(), d.connections as i64, d.expected_sha256, settings_json(&d.settings), t, d.queue_id, d.category, d.note],
            )?;
            Ok(c.last_insert_rowid())
        })?;
        self.log(id, "added", Some(&d.url))?;
        self.get(id)
    }

    pub fn get(&self, id: DownloadId) -> Result<Record, StoreError> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {COLUMNS} FROM downloads WHERE id = ?1"),
                [id],
                record,
            )
            .optional()
        })?
        .ok_or(StoreError::NotFound(id))
    }

    /// En yeni önce. Silinmeyi bekleyenler (geri alma süresindekiler) görünmez.
    pub fn list(&self) -> Result<Vec<Record>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS} FROM downloads WHERE deleting_at IS NULL ORDER BY created_at DESC, id DESC"
            ))?;
            st.query_map([], record)?.collect()
        })
    }

    /// `list` ile aynı sırada bir sayfa: `after` bir önceki sayfanın son kaydının
    /// `(created_at, id)` çiftidir. Büyük listeyi parça parça göndermek için (`docs/PERF.md`).
    pub fn list_page(
        &self,
        after: Option<(i64, DownloadId)>,
        limit: usize,
    ) -> Result<Vec<Record>, StoreError> {
        let limit = limit.clamp(1, 10_000) as i64;
        self.with(|c| match after {
            Some((at, id)) => {
                let mut st = c.prepare(&format!(
                    "SELECT {COLUMNS} FROM downloads WHERE deleting_at IS NULL AND (created_at, id) < (?1, ?2)
                     ORDER BY created_at DESC, id DESC LIMIT ?3"
                ))?;
                st.query_map(rusqlite::params![at, id, limit], record)?.collect()
            }
            None => {
                let mut st = c.prepare(&format!(
                    "SELECT {COLUMNS} FROM downloads WHERE deleting_at IS NULL ORDER BY created_at DESC, id DESC LIMIT ?1"
                ))?;
                st.query_map([limit], record)?.collect()
            }
        })
    }

    /// Menü çubuğu paneli (P01): sürenler önce, sonra sıradakiler (kuyruk sırasıyla); en çok
    /// `limit` kayıt ve toplam sayı. Sıra ilerledikçe değişmez, satırlar yer değiştirmez.
    pub fn active(&self, limit: usize) -> Result<(Vec<Record>, usize), StoreError> {
        let limit = limit.clamp(1, 200) as i64;
        self.with(|c| {
            let total: i64 = c.query_row(
                "SELECT COUNT(*) FROM downloads WHERE deleting_at IS NULL AND status IN ('running','queued')",
                [],
                |r| r.get(0),
            )?;
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS} FROM downloads WHERE deleting_at IS NULL AND status IN ('running','queued')
                 ORDER BY status = 'running' DESC, queue_pos IS NULL, queue_pos, id LIMIT ?1"
            ))?;
            let l = st.query_map([limit], record)?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((l, total as usize))
        })
    }

    /// Menü çubuğu paneli: en son biten, başarısız olan ya da duraklatılanlar (en yeni önce).
    pub fn settled(&self, limit: usize) -> Result<Vec<Record>, StoreError> {
        let limit = limit.clamp(1, 200) as i64;
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS} FROM downloads WHERE deleting_at IS NULL AND status IN ('done','failed','paused')
                 ORDER BY updated_at DESC, id DESC LIMIT ?1"
            ))?;
            st.query_map([limit], record)?.collect()
        })
    }

    /// Aynı adresli, silinmeyi beklemeyen kayıtlar (yinelenen bağlantı denetimi, A13).
    pub fn find_by_url(&self, url: &str) -> Result<Vec<Record>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS} FROM downloads WHERE url = ?1 AND deleting_at IS NULL ORDER BY id DESC"
            ))?;
            st.query_map([url], record)?.collect()
        })
    }

    /// Kuyruğun sıradaki (başlatılabilir) kayıtları, sırayla.
    pub fn queue_waiting(&self, q: QueueId) -> Result<Vec<Record>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS} FROM downloads
                 WHERE queue_id = ?1 AND deleting_at IS NULL AND needs_link = 0
                   AND status IN ('queued','paused')
                 ORDER BY queue_pos, id"
            ))?;
            st.query_map([q], record)?.collect()
        })
    }

    pub fn queues(&self) -> Result<Vec<Queue>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, name, kind, max_active, running, schedule FROM queues ORDER BY CASE kind WHEN 'main' THEN 0 WHEN 'sync' THEN 1 ELSE 2 END, id",
            )?;
            st.query_map([], queue)?.collect()
        })
    }

    pub fn queue(&self, id: QueueId) -> Result<Queue, StoreError> {
        self.with(|c| {
            c.query_row(
                "SELECT id, name, kind, max_active, running, schedule FROM queues WHERE id = ?1",
                [id],
                queue,
            )
            .optional()
        })?
        .ok_or(StoreError::NoQueue(id))
    }

    pub fn create_queue(&self, name: &str, max_active: usize) -> Result<Queue, StoreError> {
        let id = self.with(|c| {
            c.execute(
                "INSERT INTO queues (name, kind, max_active, created_at) VALUES (?1, 'user', ?2, ?3)",
                params![name, max_active as i64, now_ms()],
            )?;
            Ok(c.last_insert_rowid())
        })?;
        self.queue(id)
    }

    pub fn update_queue(
        &self,
        id: QueueId,
        name: &str,
        max_active: usize,
    ) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE queues SET name = ?2, max_active = ?3 WHERE id = ?1",
                params![id, name, max_active as i64],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NoQueue(id));
        }
        Ok(())
    }

    pub fn set_queue_schedule(&self, id: QueueId, s: &Schedule) -> Result<(), StoreError> {
        let json = (!s.is_empty()).then(|| serde_json::to_string(s).unwrap_or_default());
        let n = self.with(|c| {
            c.execute(
                "UPDATE queues SET schedule = ?2 WHERE id = ?1",
                params![id, json],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NoQueue(id));
        }
        Ok(())
    }

    pub fn set_queue_running(&self, id: QueueId, running: bool) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE queues SET running = ?2 WHERE id = ?1",
                params![id, running as i64],
            )
        })?;
        Ok(())
    }

    /// Kullanıcı kuyruğunu siler; içindeki indirmeler ana kuyruğun sonuna geçer.
    pub fn delete_queue(&self, id: QueueId) -> Result<(), StoreError> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "UPDATE downloads SET queue_pos = (SELECT COALESCE(MAX(queue_pos), 0) FROM downloads WHERE queue_id = ?2) + queue_pos, queue_id = ?2 WHERE queue_id = ?1",
                params![id, MAIN_QUEUE],
            )?;
            tx.execute("DELETE FROM queues WHERE id = ?1 AND kind = 'user'", [id])?;
            tx.commit()
        })?;
        Ok(())
    }

    /// İndirmeleri kuyruğa (sonuna, verilen sırayla) taşır; `None` kuyruktan çıkarır.
    pub fn assign_queue(&self, ids: &[DownloadId], q: Option<QueueId>) -> Result<(), StoreError> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            for &id in ids {
                tx.execute(
                    "UPDATE downloads SET queue_id = ?2,
                       queue_pos = CASE WHEN ?2 IS NULL THEN NULL
                         ELSE (SELECT COALESCE(MAX(queue_pos), 0) + 1 FROM downloads WHERE queue_id = ?2) END,
                       updated_at = ?3
                     WHERE id = ?1",
                    params![id, q, now_ms()],
                )?;
            }
            tx.commit()
        })?;
        Ok(())
    }

    /// Kuyruğun sırasını verir: `ids` bu sırayla başa, kalanlar eski sıralarıyla arkaya.
    pub fn reorder_queue(&self, q: QueueId, ids: &[DownloadId]) -> Result<(), StoreError> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let rest: Vec<DownloadId> = {
                let mut st = tx.prepare(
                    "SELECT id FROM downloads WHERE queue_id = ?1 ORDER BY queue_pos, id",
                )?;
                st.query_map([q], |r| r.get(0))?
                    .collect::<rusqlite::Result<Vec<DownloadId>>>()?
                    .into_iter()
                    .filter(|id| !ids.contains(id))
                    .collect()
            };
            for (pos, id) in ids.iter().chain(rest.iter()).enumerate() {
                tx.execute(
                    "UPDATE downloads SET queue_pos = ?3 WHERE id = ?1 AND queue_id = ?2",
                    params![id, q, pos as i64 + 1],
                )?;
            }
            tx.commit()
        })?;
        Ok(())
    }

    pub fn set_category(&self, id: DownloadId, category: Option<&str>) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET category = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, category, now_ms()],
            )
        })?;
        Ok(())
    }

    pub fn set_note(&self, id: DownloadId, note: Option<&str>) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET note = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, note, now_ms()],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        Ok(())
    }

    /// Geri alınabilir silme: kayıt listeden gizlenir; `finish_delete` ile kalıcılaşır.
    pub fn mark_deleting(&self, id: DownloadId, with_file: bool) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET deleting_at = ?2, delete_file = ?3 WHERE id = ?1",
                params![id, now_ms(), with_file as i64],
            )
        })?;
        Ok(())
    }

    /// Silmeyi geri alır. Kayıt hâlâ bekliyorsa `true`.
    pub fn undo_deleting(&self, id: DownloadId) -> Result<bool, StoreError> {
        Ok(self.with(|c| {
            c.execute(
                "UPDATE downloads SET deleting_at = NULL, delete_file = 0 WHERE id = ?1 AND deleting_at IS NOT NULL",
                [id],
            )
        })? > 0)
    }

    /// `before` zamanından önce silinmeye işaretlenenler: (kayıt, dosyası da silinsin mi).
    pub fn deleting_before(&self, before: i64) -> Result<Vec<(Record, bool)>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS}, delete_file FROM downloads WHERE deleting_at IS NOT NULL AND deleting_at <= ?1"
            ))?;
            st.query_map([before], |r| Ok((record(r)?, r.get::<_, i64>("delete_file")? != 0)))?
                .collect()
        })
    }

    pub fn is_deleting(&self, id: DownloadId) -> Result<bool, StoreError> {
        Ok(self
            .with(|c| {
                c.query_row(
                    "SELECT deleting_at IS NOT NULL FROM downloads WHERE id = ?1",
                    [id],
                    |r| r.get::<_, bool>(0),
                )
                .optional()
            })?
            .unwrap_or(false))
    }

    /// Durum ve (varsa) bilgi iletisi; hata kodu silinir.
    pub fn set_status(
        &self,
        id: DownloadId,
        status: Status,
        error: Option<&str>,
    ) -> Result<(), StoreError> {
        self.set_failure(id, status, error, None)
    }

    /// Durum, hata metni ve açıklayıcı kodu birlikte.
    pub fn set_failure(
        &self,
        id: DownloadId,
        status: Status,
        error: Option<&str>,
        code: Option<Code>,
    ) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET status = ?2, error = ?3, error_code = ?5, updated_at = ?4 WHERE id = ?1",
                params![id, status.as_str(), error, now_ms(), code.map(Code::as_str)],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        self.log(id, status.as_str(), error)
    }

    /// Süresi dolmuş bağlantı: duraklatılır ve yeni adres beklenir.
    pub fn mark_needs_link(&self, id: DownloadId, why: &str) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET status = 'paused', needs_link = 1, error = ?2, error_code = 'link_expired', updated_at = ?3 WHERE id = ?1",
                params![id, why, now_ms()],
            )
        })?;
        self.log(id, "needs_link", Some(why))
    }

    /// Yeni adres (aynı dosya olduğu denetlendikten sonra); bekleme işareti kalkar.
    pub fn set_url(&self, id: DownloadId, url: &str) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET url = ?2, needs_link = 0, updated_at = ?3 WHERE id = ?1",
                params![id, url, now_ms()],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        self.log(id, "link", Some(url))
    }

    /// İndirmenin kendi ayarları ve bağlantı sayısı.
    pub fn set_settings(
        &self,
        id: DownloadId,
        settings: &DownloadSettings,
        connections: usize,
    ) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET settings = ?2, connections = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, settings_json(settings), connections as i64, now_ms()],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        self.log(id, "settings", None)
    }

    pub fn host(&self, host: &str) -> Result<Option<HostProfile>, StoreError> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {HOST_COLUMNS} FROM hosts WHERE host = ?1"),
                [host.to_ascii_lowercase()],
                host_profile,
            )
            .optional()
        })
    }

    pub fn hosts(&self) -> Result<Vec<HostProfile>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!("SELECT {HOST_COLUMNS} FROM hosts ORDER BY host"))?;
            st.query_map([], host_profile)?.collect()
        })
    }

    pub fn put_host(&self, p: &HostProfile) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "INSERT INTO hosts (host, max_connections, ttfb_ms, protocol, ranges, backoff_until, backoff_level, updated_at, proven_connections, cdn, best_connections)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(host) DO UPDATE SET max_connections = excluded.max_connections,
                   proven_connections = excluded.proven_connections, best_connections = excluded.best_connections,
                   ttfb_ms = excluded.ttfb_ms, protocol = excluded.protocol, ranges = excluded.ranges,
                   backoff_until = excluded.backoff_until, backoff_level = excluded.backoff_level,
                   updated_at = excluded.updated_at, cdn = excluded.cdn",
                params![
                    p.host.to_ascii_lowercase(),
                    p.max_connections.map(|v| v as i64),
                    p.ttfb_ms.map(|v| v as i64),
                    p.protocol,
                    p.ranges.map(i64::from),
                    p.backoff_until,
                    p.backoff_level as i64,
                    now_ms(),
                    p.proven_connections.map(|v| v as i64),
                    p.cdn,
                    p.best_connections.map(|v| v as i64)
                ],
            )
        })?;
        Ok(())
    }

    /// Öğrenilenleri unutur (sunucunun sınırı kalktıysa).
    pub fn forget_host(&self, host: &str) -> Result<bool, StoreError> {
        Ok(self.with(|c| {
            c.execute(
                "DELETE FROM hosts WHERE host = ?1",
                [host.to_ascii_lowercase()],
            )
        })? > 0)
    }

    /// Yaklaşık ilerleme; olay günlüğüne yazılmaz.
    pub fn update_progress(
        &self,
        id: DownloadId,
        downloaded: u64,
        size: Option<u64>,
        name: Option<&str>,
    ) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET downloaded = ?2, size = COALESCE(?3, size), name = COALESCE(?4, name), updated_at = ?5 WHERE id = ?1",
                params![id, downloaded as i64, size.map(|v| v as i64), name, now_ms()],
            )
        })?;
        Ok(())
    }

    /// Boyut yeniden bilinmez olur: galeride önceki çalıştırmanın boyutu artık geçerli değildir.
    pub fn forget_size(&self, id: DownloadId) -> Result<(), StoreError> {
        self.with(|c| c.execute("UPDATE downloads SET size = NULL WHERE id = ?1", [id]))?;
        Ok(())
    }

    pub fn finish(
        &self,
        id: DownloadId,
        path: &Path,
        size: u64,
        sha256: &str,
        checks: &[Check],
    ) -> Result<(), StoreError> {
        let t = now_ms();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET status = 'done', path = ?2, size = ?3, downloaded = ?3, sha256 = ?4,
                 name = COALESCE(?5, name), error = NULL, error_code = NULL, updated_at = ?6, finished_at = ?6, checks = ?7 WHERE id = ?1",
                // Galerinin (klasör) tek bir özeti olmaz.
                params![id, path_text(path), size as i64, (!sha256.is_empty()).then_some(sha256), name, t, checks_json(checks)],
            )
        })?;
        self.log(id, "done", Some(&path_text(path)))?;
        for ch in checks {
            let text = format!(
                "{} {}",
                ch.algo.label(),
                if ch.ok {
                    "sunucunun bildirdiğiyle aynı"
                } else {
                    "sunucunun bildirdiğiyle uyuşmuyor"
                }
            );
            self.log(
                id,
                if ch.ok {
                    "checksum"
                } else {
                    "checksum_mismatch"
                },
                Some(&text),
            )?;
        }
        Ok(())
    }

    /// Klasör, ad ve (bitmişse) dosya yolu: taşıma ve yeniden adlandırmadan sonra.
    pub fn set_location(
        &self,
        id: DownloadId,
        dir: &Path,
        name: Option<&str>,
        path: Option<&Path>,
    ) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET dir = ?2, name = ?3, path = ?4, pending_name = NULL, updated_at = ?5 WHERE id = ?1",
                params![id, path_text(dir), name, path.map(path_text), now_ms()],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        let where_ = path
            .map(path_text)
            .unwrap_or_else(|| path_text(&dir.join(name.unwrap_or_default())));
        self.log(id, "moved", Some(&where_))
    }

    /// Sürerken verilen ad (B14); `None` bekleyeni kaldırır.
    pub fn set_pending_name(&self, id: DownloadId, name: Option<&str>) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET pending_name = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, name, now_ms()],
            )
        })?;
        if n == 0 {
            return Err(StoreError::NotFound(id));
        }
        self.log(id, "rename_pending", name)
    }

    /// Kullanıcının doğruladığı özet eklenir (aynı algoritmanın eskisi yerine).
    pub fn add_check(&self, id: DownloadId, check: &Check) -> Result<(), StoreError> {
        let mut list = self.get(id)?.checks;
        list.retain(|c| !(c.algo == check.algo && c.source == check.source));
        list.push(check.clone());
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET checks = ?2 WHERE id = ?1",
                params![id, checks_json(&list)],
            )
        })?;
        let text = format!(
            "{} {}",
            check.algo.label(),
            if check.ok {
                "verilen değerle aynı"
            } else {
                "verilen değerle uyuşmuyor"
            }
        );
        self.log(
            id,
            if check.ok {
                "checksum"
            } else {
                "checksum_mismatch"
            },
            Some(&text),
        )
    }

    /// Bitmiş indirmeyi yeniden indirmeye hazırlar: eski dosya `replaces` olarak yerinde kalır,
    /// ilerleme sıfırlanır, kayıt duraklatılmış olur (sonra sürdürülür).
    pub fn prepare_redownload(&self, id: DownloadId, old: Option<&Path>) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET status = 'paused', downloaded = 0, sha256 = NULL, path = NULL, checks = NULL,
                 finished_at = NULL, active_ms = 0, error = NULL, error_code = NULL, needs_link = 0, replaces = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, old.map(path_text), now_ms()],
            )
        })?;
        self.log(id, "redownload", old.map(path_text).as_deref())
    }

    pub fn clear_replaces(&self, id: DownloadId) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET replaces = NULL WHERE id = ?1",
                params![id],
            )
        })?;
        Ok(())
    }

    pub fn remove(&self, id: DownloadId) -> Result<(), StoreError> {
        self.with(|c| c.execute("DELETE FROM downloads WHERE id = ?1", [id]))?;
        Ok(())
    }

    /// Çökme veya zorla kapanma sonrası: çalışıyor görünenleri duraklatılmış yap.
    /// Değişen kayıt sayısını döndürür.
    pub fn recover(&self) -> Result<usize, StoreError> {
        let ids: Vec<DownloadId> = self.with(|c| {
            let mut st = c.prepare("SELECT id FROM downloads WHERE status = 'running'")?;
            st.query_map([], |r| r.get(0))?.collect()
        })?;
        for &id in &ids {
            self.set_status(
                id,
                Status::Paused,
                Some("Akış kapandığında sürüyordu; kaldığı yerden sürdürülebilir."),
            )?;
        }
        Ok(ids.len())
    }

    pub fn log(&self, id: DownloadId, kind: &str, detail: Option<&str>) -> Result<(), StoreError> {
        self.with(|c| {
            c.execute(
                "INSERT INTO events (download_id, at, kind, detail) VALUES (?1, ?2, ?3, ?4)",
                params![id, now_ms(), kind, detail],
            )
        })?;
        Ok(())
    }

    /// Ayar okur; yoksa veya çözülemiyorsa `None` (çağıran varsayılanı kullanır).
    pub fn setting<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        let raw: Option<String> = self.with(|c| {
            c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
        })?;
        Ok(raw.and_then(|v| serde_json::from_str(&v).ok()))
    }

    /// Adı `prefix` ile başlayan ayarlar; çözülemeyen atlanır.
    pub fn settings_with_prefix<T: serde::de::DeserializeOwned>(
        &self,
        prefix: &str,
    ) -> Result<Vec<T>, StoreError> {
        let raw: Vec<String> = self.with(|c| {
            let mut st =
                c.prepare("SELECT value FROM settings WHERE substr(key, 1, length(?1)) = ?1")?;
            st.query_map([prefix], |r| r.get(0))?.collect()
        })?;
        Ok(raw
            .iter()
            .filter_map(|v| serde_json::from_str(v).ok())
            .collect())
    }

    /// Şimdiye dek yazılan kayıtlar diske iner (WAL yazdırılıp aktarılır). Yavaş diskte sürer:
    /// arkadan çağrılır.
    pub(crate) fn settle(&self) {
        let _ = self.with(|c| c.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(())));
    }

    pub fn remove_setting(&self, key: &str) -> Result<(), StoreError> {
        self.with(|c| c.execute("DELETE FROM settings WHERE key = ?1", [key]))?;
        Ok(())
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<(), StoreError> {
        let json =
            serde_json::to_string(value).map_err(|e| StoreError::Io(std::io::Error::other(e)))?;
        self.with(|c| {
            c.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![key, json, now_ms()],
            )
        })?;
        Ok(())
    }

    pub fn history(&self, id: DownloadId) -> Result<Vec<LogEntry>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT at, kind, detail FROM events WHERE download_id = ?1 ORDER BY at, id",
            )?;
            st.query_map([id], |r| {
                Ok(LogEntry {
                    at: r.get(0)?,
                    kind: r.get(1)?,
                    detail: r.get(2)?,
                })
            })?
            .collect()
        })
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
        return Some(d.join("akis.db"));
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
    Some(base.join(APP_ID).join("akis.db"))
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

    fn new(url: &str) -> NewDownload {
        NewDownload {
            url: url.into(),
            dir: "/tmp/a".into(),
            connections: 8,
            ..Default::default()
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
        s.with(|c| c.execute("UPDATE downloads SET created_at = 1000 + id / 4", []))
            .unwrap();
        let deleted = s.list().unwrap()[5].id;
        s.with(|c| {
            c.execute(
                "UPDATE downloads SET deleting_at = 1 WHERE id = ?1",
                [deleted],
            )
        })
        .unwrap();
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
        s.with(|c| c.execute("UPDATE downloads SET updated_at = id", []))
            .unwrap();
        s.with(|c| c.execute("UPDATE downloads SET deleting_at = 1 WHERE id = ?1", [gone]))
            .unwrap();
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
    fn migrates_and_reopens_without_reapplying() {
        let fixture = crate::test_support::fixture("store");
        let path = fixture.path().join("veri.db");
        {
            let s = Store::open(&path).unwrap();
            assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
            s.insert(&new("https://a/x"), Status::Running).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.list().unwrap().len(), 1);
        let mode: String = s
            .with(|c| c.pragma_query_value(None, "journal_mode", |r| r.get(0)))
            .unwrap();
        assert_eq!(mode, "wal");
        drop(s);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[test]
    fn refuses_newer_schema() {
        let fixture = crate::test_support::fixture("store-new");
        let path = fixture.path().join("veri.db");
        {
            let c = Connection::open(&path).unwrap();
            c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        assert!(matches!(Store::open(&path), Err(StoreError::TooNew { .. })));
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
    fn old_schema_two_database_upgrades_in_place() {
        let fixture = crate::test_support::fixture("store-v2");
        let path = fixture.path().join("veri.db");
        {
            let mut c = Connection::open(&path).unwrap();
            for (i, sql) in MIGRATIONS.iter().take(2).enumerate() {
                let tx = c.transaction().unwrap();
                tx.execute_batch(sql).unwrap();
                tx.pragma_update(None, "user_version", i as i64 + 1)
                    .unwrap();
                tx.commit().unwrap();
            }
            c.execute(
                "INSERT INTO downloads (url, dir, status, connections, created_at, updated_at) VALUES ('https://a/x', '/tmp', 'paused', 8, 1, 1)",
                [],
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        let r = &s.list().unwrap()[0];
        assert!(r.settings.is_empty() && !r.needs_link);
        drop(s);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[test]
    fn schema_three_upgrades_queued_items_into_the_main_queue() {
        let fixture = crate::test_support::fixture("store-v3");
        let path = fixture.path().join("veri.db");
        {
            let mut c = Connection::open(&path).unwrap();
            for (i, sql) in MIGRATIONS.iter().take(3).enumerate() {
                let tx = c.transaction().unwrap();
                tx.execute_batch(sql).unwrap();
                tx.pragma_update(None, "user_version", i as i64 + 1)
                    .unwrap();
                tx.commit().unwrap();
            }
            c.execute_batch(
                "INSERT INTO downloads (url, dir, status, connections, created_at, updated_at) VALUES
                 ('https://a/1', '/tmp', 'queued', 8, 1, 1), ('https://a/2', '/tmp', 'done', 8, 2, 2);",
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        let l = s.list().unwrap();
        let q = l.iter().find(|r| r.url.ends_with('1')).unwrap();
        assert_eq!(q.queue_id, Some(MAIN_QUEUE));
        assert_eq!(
            l.iter().find(|r| r.url.ends_with('2')).unwrap().queue_id,
            None
        );
        let kinds: Vec<QueueKind> = s.queues().unwrap().iter().map(|q| q.kind).collect();
        assert_eq!(kinds, [QueueKind::Main, QueueKind::Sync]);
        drop(s);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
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
}
