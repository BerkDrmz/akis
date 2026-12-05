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

use crate::rules::DownloadSettings;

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
}

/// Sunucu profili (§4.2): öğrenilen bağlantı sınırı, ilk yanıt süresi, protokol, aralık desteği,
/// site başına geri çekilme.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HostProfile {
    pub host: String,
    /// Sunucunun aynı anda kaldırdığı bağlantı sayısı (kendiliğinden öğrenildi).
    pub max_connections: Option<usize>,
    pub ttfb_ms: Option<u64>,
    pub protocol: Option<String>,
    pub ranges: Option<bool>,
    /// Bu zamana (Unix ms) kadar siteye yeni indirme başlatılmaz.
    pub backoff_until: Option<i64>,
    /// Üst üste ret sayısı (üstel geri çekilme basamağı).
    pub backoff_level: u32,
    pub updated_at: i64,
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
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const COLUMNS: &str = "id, url, dir, name, status, size, downloaded, connections, expected_sha256, sha256, path, error, created_at, updated_at, finished_at, settings, needs_link";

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
    })
}

fn settings_json(s: &DownloadSettings) -> Option<String> {
    (!s.is_empty()).then(|| serde_json::to_string(s).unwrap_or_default())
}

const HOST_COLUMNS: &str =
    "host, max_connections, ttfb_ms, protocol, ranges, backoff_until, backoff_level, updated_at";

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
    })
}

fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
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

    /// Testler için bellek içi depo.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL: okuyucular yazarı beklemez; CLI ve uygulama aynı dosyayı paylaşabilir.
        conn.pragma_update(None, "journal_mode", "WAL")?;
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

    pub fn insert(&self, d: &NewDownload, status: Status) -> Result<Record, StoreError> {
        let t = now_ms();
        let id = self.with(|c| {
            c.execute(
                "INSERT INTO downloads (url, dir, name, status, connections, expected_sha256, settings, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                params![d.url, path_text(&d.dir), d.name, status.as_str(), d.connections as i64, d.expected_sha256, settings_json(&d.settings), t],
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

    /// En yeni önce.
    pub fn list(&self) -> Result<Vec<Record>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {COLUMNS} FROM downloads ORDER BY created_at DESC, id DESC"
            ))?;
            st.query_map([], record)?.collect()
        })
    }

    pub fn set_status(
        &self,
        id: DownloadId,
        status: Status,
        error: Option<&str>,
    ) -> Result<(), StoreError> {
        let n = self.with(|c| {
            c.execute(
                "UPDATE downloads SET status = ?2, error = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, status.as_str(), error, now_ms()],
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
                "UPDATE downloads SET status = 'paused', needs_link = 1, error = ?2, updated_at = ?3 WHERE id = ?1",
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
                "INSERT INTO hosts (host, max_connections, ttfb_ms, protocol, ranges, backoff_until, backoff_level, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(host) DO UPDATE SET max_connections = excluded.max_connections,
                   ttfb_ms = excluded.ttfb_ms, protocol = excluded.protocol, ranges = excluded.ranges,
                   backoff_until = excluded.backoff_until, backoff_level = excluded.backoff_level,
                   updated_at = excluded.updated_at",
                params![
                    p.host.to_ascii_lowercase(),
                    p.max_connections.map(|v| v as i64),
                    p.ttfb_ms.map(|v| v as i64),
                    p.protocol,
                    p.ranges.map(i64::from),
                    p.backoff_until,
                    p.backoff_level as i64,
                    now_ms()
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

    pub fn finish(
        &self,
        id: DownloadId,
        path: &Path,
        size: u64,
        sha256: &str,
    ) -> Result<(), StoreError> {
        let t = now_ms();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        self.with(|c| {
            c.execute(
                "UPDATE downloads SET status = 'done', path = ?2, size = ?3, downloaded = ?3, sha256 = ?4,
                 name = COALESCE(?5, name), error = NULL, updated_at = ?6, finished_at = ?6 WHERE id = ?1",
                params![id, path_text(path), size as i64, sha256, name, t],
            )
        })?;
        self.log(id, "done", Some(&path_text(path)))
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
/// `~/.local/share/<kimlik>`, Windows `%APPDATA%\<kimlik>`. `AKIS_DB` ortam değişkeni önceliklidir.
pub fn default_db_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AKIS_DB") {
        return Some(PathBuf::from(p));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn new(url: &str) -> NewDownload {
        NewDownload {
            url: url.into(),
            dir: "/tmp/a".into(),
            connections: 8,
            ..Default::default()
        }
    }

    #[test]
    fn migrates_and_reopens_without_reapplying() {
        let path = std::env::temp_dir().join(format!("akis-store-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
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
        let path = std::env::temp_dir().join(format!("akis-store-new-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let c = Connection::open(&path).unwrap();
            c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        assert!(matches!(Store::open(&path), Err(StoreError::TooNew { .. })));
        let _ = std::fs::remove_file(&path);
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
        s.finish(r.id, Path::new("/tmp/a/f (1).zip"), 1000, "ab")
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
    fn recover_pauses_interrupted_downloads_only() {
        let s = Store::in_memory().unwrap();
        let a = s.insert(&new("https://h/a"), Status::Running).unwrap();
        let b = s.insert(&new("https://h/b"), Status::Paused).unwrap();
        let c = s.insert(&new("https://h/c"), Status::Running).unwrap();
        s.finish(c.id, Path::new("/tmp/c"), 1, "x").unwrap();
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
            ..Default::default()
        })
        .unwrap();
        assert_eq!(s.host("EX.COM").unwrap().unwrap().max_connections, Some(2));
        assert_eq!(s.hosts().unwrap().len(), 1);
        assert!(s.forget_host("ex.com").unwrap());
        assert!(s.hosts().unwrap().is_empty());
    }

    #[test]
    fn old_schema_two_database_upgrades_in_place() {
        let path = std::env::temp_dir().join(format!("akis-store-v2-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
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
    fn list_is_newest_first() {
        let s = Store::in_memory().unwrap();
        let a = s.insert(&new("https://h/a"), Status::Queued).unwrap();
        let b = s.insert(&new("https://h/b"), Status::Queued).unwrap();
        let ids: Vec<_> = s.list().unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, [b.id, a.id]);
    }
}
