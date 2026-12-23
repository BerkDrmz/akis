//! İzlenen klasör (K01): seçilen klasöre atılan `.torrent` dosyaları kendiliğinden eklenir.
//!
//! - Varsayılan kapalıdır; klasörü kullanıcı seçer. Seçildiği anda içinde duranlar eklenmez,
//!   yalnızca sonradan gelenler alınır (dolu bir İndirilenler klasörü listeye boşalmasın).
//! - Dosyalara dokunulmaz: hangisinin alındığı veritabanında (ad, boyut, zaman) tutulur. Listeden
//!   silinen torrent, dosyası klasörde kaldıkça geri gelmez.
//! - Kopyalaması süren dosya beklenir: boyutu ve zamanı iki bakış arasında aynı kalmalıdır.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::torrent::{MAX_TORRENT_BYTES, TorrentAddOptions, parse_torrent};
use super::{Manager, ManagerError};

const SEEN_KEY: &str = "torrent_watch_seen";
const INTERVAL: Duration = Duration::from_secs(3);
/// Bir bakışta en çok eklenen dosya; kalanı sonraki bakışa kalır.
const MAX_PER_SCAN: usize = 25;
const MAX_ERRORS: usize = 20;

/// Boyut ve değişme zamanı (ms).
type Stamp = (u64, i64);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    dir: String,
    files: BTreeMap<String, Stamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WatchError {
    pub file: String,
    /// İçerik torrent değil; arayüz ayrıştırıcının iletisi yerine sade bir cümle yazar.
    pub invalid: bool,
    pub message: String,
}

/// Arayüze: klasör okunabiliyor mu, bu oturumda ne eklendi, ne eklenemedi.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WatchStatus {
    pub added: u32,
    pub last_added: Option<String>,
    pub errors: Vec<WatchError>,
    /// Klasörün kendisi okunamıyor (disk takılı değil, izin yok).
    pub dir_error: Option<String>,
}

#[derive(Debug, Default)]
pub struct WatchState {
    /// Bir önceki bakıştaki yeni dosyalar; değişmemişse kopyası bitmiştir.
    pending: BTreeMap<String, Stamp>,
    status: WatchStatus,
}

/// Klasördeki `.torrent` dosyaları (alt klasörlere ve sembolik bağlara bakılmaz).
fn scan(dir: &Path) -> std::io::Result<BTreeMap<String, (PathBuf, Stamp)>> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let torrent = path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("torrent"));
        // `._ad.torrent`: macOS'un exFAT/ağ disklerinde yazdığı yan dosya.
        if !torrent || name.starts_with('.') {
            continue;
        }
        let Ok(md) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !md.is_file() {
            continue;
        }
        let at = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        out.insert(name, (path, (md.len(), at)));
    }
    Ok(out)
}

fn read_torrent(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_TORRENT_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_TORRENT_BYTES {
        return Err("Torrent dosyası 10 MB üst sınırını aşıyor.".into());
    }
    Ok(bytes)
}

impl Manager {
    pub fn torrent_watch_status(&self) -> WatchStatus {
        self.bt.watch.lock().unwrap().status.clone()
    }

    /// Yeni klasör seçildi: içindekiler "görülmüş" sayılır.
    pub(super) fn torrent_watch_begin(&self, dir: &str) -> Result<(), ManagerError> {
        let path = Path::new(dir);
        if !path.is_absolute() || !path.is_dir() {
            return Err(ManagerError::Refused("İzlenecek klasör bulunamadı.".into()));
        }
        let mut st = self.bt.watch.lock().unwrap();
        let files = scan(path)
            .map_err(|e| ManagerError::Refused(format!("İzlenecek klasör okunamadı: {e}")))?;
        *st = WatchState::default();
        self.save_seen(dir, &files)
    }

    fn save_seen(
        &self,
        dir: &str,
        files: &BTreeMap<String, (PathBuf, Stamp)>,
    ) -> Result<(), ManagerError> {
        let seen = Seen {
            dir: dir.into(),
            files: files.iter().map(|(n, (_, s))| (n.clone(), *s)).collect(),
        };
        Ok(self.store.set_setting(SEEN_KEY, &seen)?)
    }

    /// İzleme döngüsü. Veritabanının sahibi değilsek (başka Akış süreci) çalışmaz.
    pub fn run_torrent_watch(self: &Arc<Self>) {
        if !self.is_owner() || self.bt.watch_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let m = me.clone();
                let _ = tokio::task::spawn_blocking(move || m.torrent_watch_tick()).await;
                tokio::time::sleep(INTERVAL).await;
            }
        });
    }

    /// Klasöre bir bakış; eklenen torrent sayısı.
    pub fn torrent_watch_tick(&self) -> usize {
        // Kilit ayarlardan önce: klasör değişirken eski klasörün listesi yazılmasın.
        let mut st = self.bt.watch.lock().unwrap();
        let cfg = self.torrent_settings();
        let Some(dir) = cfg.watch_dir.as_deref() else {
            *st = WatchState::default();
            return 0;
        };
        let now = match scan(Path::new(dir)) {
            Ok(f) => f,
            Err(e) => {
                // Disk takılı değilken görülenler unutulmaz.
                st.pending.clear();
                st.status.dir_error = Some(e.to_string());
                return 0;
            }
        };
        st.status.dir_error = None;
        let mut seen = self
            .store
            .setting::<Seen>(SEEN_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        if seen.dir != dir {
            let _ = self.save_seen(dir, &now);
            return 0;
        }
        let before = seen.files.len();
        seen.files.retain(|n, _| now.contains_key(n));
        let mut dirty = seen.files.len() != before;
        st.status.errors.retain(|e| now.contains_key(&e.file));

        let mut pending = BTreeMap::new();
        let mut added = 0;
        for (name, (path, stamp)) in &now {
            if seen.files.get(name) == Some(stamp) {
                continue;
            }
            if st.pending.get(name) != Some(stamp) || added >= MAX_PER_SCAN {
                pending.insert(name.clone(), *stamp);
                continue;
            }
            st.status.errors.retain(|e| e.file != *name);
            let mut invalid = false;
            let res = read_torrent(path).and_then(|b| {
                parse_torrent(&b).inspect_err(|_| invalid = true)?;
                self.add_torrent_bytes(
                    &b,
                    TorrentAddOptions {
                        start_paused: cfg.watch_start_paused,
                        ..Default::default()
                    },
                )
                .map_err(|e| e.to_string())
            });
            match res {
                Ok(rec) => {
                    added += 1;
                    st.status.added += 1;
                    st.status.last_added = Some(rec.name);
                }
                Err(message) => {
                    log::warn!(target: "akis", "izlenen klasördeki torrent eklenemedi: {message}");
                    if st.status.errors.len() < MAX_ERRORS {
                        st.status.errors.push(WatchError {
                            file: name.clone(),
                            invalid,
                            message,
                        });
                    }
                }
            }
            // Bozuk dosya da görülmüş sayılır; değişirse yeniden denenir.
            seen.files.insert(name.clone(), *stamp);
            dirty = true;
        }
        st.pending = pending;
        if dirty && let Err(e) = self.store.set_setting(SEEN_KEY, &seen) {
            log::warn!(target: "akis", "izlenen klasör kaydı yazılamadı: {e}");
        }
        added
    }
}
