//! BitTorrent oturum yönetimi, parça doğrulama, tracker duyurusu ve dosya güvenliği (K01–K08).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use super::bencode::*;
use super::{Manager, ManagerError};

pub const TORRENTS_KEY: &str = "torrents";
pub const TORRENT_SETTINGS_KEY: &str = "torrent_settings";
/// K06: Torrent kalmayınca motorun kapanma süresi.
pub const IDLE_SHUTDOWN_SECS: u64 = 60;
/// K05: Genel gönderme sınırı en az 16 KB/s.
pub const MIN_UPLOAD_LIMIT_KIB: u64 = 16;

// ============================================================================
// Ayarlar ve çalışma durumu (K01–K08)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentSettings {
    pub seed_after_finish: bool,
    pub seed_ratio_limit: Option<f64>,
    pub seed_minutes_limit: Option<u64>,
    /// K05: Genel gönderme sınırı (KB/s, varsa en az 16).
    pub global_upload_limit_kib: Option<u64>,
    pub associate_magnet: bool,
    pub associate_torrent: bool,
    pub save_torrent_links_as_file: bool,
    // K06 güvenlik anahtarları (ayrı ayrı kapatılabilir)
    pub incoming_enabled: bool,
    pub upnp_enabled: bool,
    pub utp_enabled: bool,
    pub dht_enabled: bool,
    pub local_peer_discovery: bool,
    pub announce_local_network: bool,
    pub socks5_proxy: Option<String>,
    pub bind_interface: Option<String>,
    pub blocklist_path: Option<String>,
    pub public_trackers: Vec<String>,
    pub custom_trackers: Vec<String>,
    /// K08: Çok dosyalı torrentlerde açık dosya bütçesi.
    pub max_open_files: usize,
    /// Gelen bağlantıların dinlendiği port (doluysa sonraki 9 port, o da olmazsa rastgele).
    pub listen_port: u16,
    /// İzlenen klasör: buraya atılan `.torrent` dosyaları kendiliğinden eklenir (varsayılan kapalı).
    pub watch_dir: Option<String>,
    /// İzlenen klasörden gelenler duraklatılmış eklensin.
    pub watch_start_paused: bool,
}

impl Default for TorrentSettings {
    fn default() -> Self {
        Self {
            seed_after_finish: false,
            seed_ratio_limit: Some(1.0),
            seed_minutes_limit: None,
            global_upload_limit_kib: None,
            associate_magnet: false,
            associate_torrent: false,
            save_torrent_links_as_file: false,
            incoming_enabled: true,
            upnp_enabled: false,
            utp_enabled: true,
            dht_enabled: true,
            local_peer_discovery: false,
            announce_local_network: false,
            socks5_proxy: None,
            bind_interface: None,
            blocklist_path: None,
            public_trackers: vec![
                "udp://tracker.opentrackr.org:1337/announce".into(),
                "udp://open.stealth.si:80/announce".into(),
            ],
            custom_trackers: Vec::new(),
            max_open_files: 64,
            listen_port: 6881,
            watch_dir: None,
            watch_start_paused: false,
        }
    }
}

impl TorrentSettings {
    pub fn normalize(mut self) -> Self {
        if let Some(lim) = self.global_upload_limit_kib {
            self.global_upload_limit_kib = Some(lim.max(MIN_UPLOAD_LIMIT_KIB));
        }
        self.max_open_files = self.max_open_files.clamp(8, 512);
        if self.listen_port < 1024 {
            self.listen_port = 6881;
        }
        self.watch_dir = self
            .watch_dir
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TorrentState {
    Downloading,
    Seeding,
    Paused,
    Checking,
    Done,
    Error,
}

/// Dosyanın indirme önceliği: yüksek olanların parçaları önce, düşüklerinki en son istenir.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePriority {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFileEntry {
    pub index: usize,
    /// Torrent içi göreli yol.
    pub rel_path: String,
    /// K01: Yeniden adlandırılabilen dosya adı (stem + ext ayrı düzenlenir).
    pub display_name: String,
    pub size: u64,
    pub selected: bool,
    #[serde(default)]
    pub priority: FilePriority,
    /// K08: Bu dosyayı Akış mı oluşturdu? Yalnızca `true` olanlar silmede kaldırılır.
    pub owned_by_akis: bool,
    pub completed_bytes: u64,
    /// BEP 47 dolgu dosyası: hiç seçilmez, diske yazılmaz, listede gösterilmez.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pad: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentTracker {
    pub url: String,
    pub status: String,
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    pub peers: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentPeer {
    pub ip: String,
    pub port: u16,
    pub client: String,
    pub down_bps: u64,
    pub up_bps: u64,
    pub progress: f32,
    /// `TCP`, `uTP`, WebSeed için `HTTP`; tracker'dan gelip bağlanılmamış eşte boş.
    #[serde(default)]
    pub transport: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentRecord {
    pub id: u64,
    pub info_hash: String,
    pub info_hash_v2: Option<String>,
    pub name: String,
    pub save_dir: PathBuf,
    pub no_outer_folder: bool,
    pub use_existing_files: bool,
    pub sequential: bool,
    pub state: TorrentState,
    pub total_size: u64,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub seeding_secs: u64,
    pub piece_length: u64,
    pub piece_count: usize,
    /// K02 + K08: Bitmiş parça haritası (duraklatınca ve çıkarken kalıcı saklanır).
    pub pieces_have: Vec<bool>,
    /// Parça SHA-1 özetleri (hex; `.torrent` dosyasından eklendiyse yeniden denetleme için).
    #[serde(default)]
    pub piece_hashes_hex: Vec<String>,
    pub files: Vec<TorrentFileEntry>,
    pub trackers: Vec<TorrentTracker>,
    pub peers: Vec<TorrentPeer>,
    pub is_multi_file: bool,
    pub error: Option<String>,
    pub added_at: i64,
    /// Gizli torrent (BEP 27): DHT ve eş değişimi kullanılmaz.
    #[serde(default)]
    pub private: bool,
    /// Anlık indirme / gönderme hızı (bayt/sn; yalnızca motor çalışırken dolu).
    #[serde(default)]
    pub down_bps: u64,
    #[serde(default)]
    pub up_bps: u64,
    /// BEP 19 WebSeed adresleri (`.torrent` `url-list` ya da magnet `ws`; SSRF denetimli).
    #[serde(default)]
    pub web_seeds: Vec<String>,
    /// Saf v2 (BEP 52) parça özetleri; doluysa dosyalar parça sınırından başlar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub v2_pieces: Vec<super::bencode::V2Piece>,
}

/// Küçük pencere için özet: parça haritası ve eş listesi taşınmaz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TorrentBrief {
    pub id: u64,
    pub name: String,
    pub state: TorrentState,
    /// Yalnızca seçili dosyaların parçaları; üst veri henüz yoksa 0.
    pub total: u64,
    pub done: u64,
    pub bps: u64,
}

impl TorrentRecord {
    pub fn ratio(&self) -> f64 {
        if self.downloaded_bytes == 0 {
            0.0
        } else {
            self.uploaded_bytes as f64 / self.downloaded_bytes as f64
        }
    }

    pub fn magnet_uri(&self) -> String {
        let trs: Vec<String> = self.trackers.iter().map(|t| t.url.clone()).collect();
        build_magnet_uri_v2(
            &self.info_hash,
            self.info_hash_v2.as_deref(),
            &self.name,
            &trs,
        )
    }

    /// K01/K08: Bir dosyanın diskteki kesin yolu (`no_outer_folder` ayarına uyarak).
    pub fn file_disk_path(&self, f: &TorrentFileEntry) -> PathBuf {
        let base = if self.is_multi_file && !self.no_outer_folder {
            self.save_dir.join(&self.name)
        } else {
            self.save_dir.clone()
        };
        let rel = Path::new(&f.rel_path);
        match rel.parent() {
            Some(p) if !p.as_os_str().is_empty() => base.join(p).join(&f.display_name),
            _ => base.join(&f.display_name),
        }
    }

    /// K03: Sıralı indirme parça planlayıcısı — önce ilk ve son parça, sonra sırayla kalanlar.
    pub fn next_sequential_pieces(&self, max: usize) -> Vec<usize> {
        let n = self.pieces_have.len();
        if n == 0 || max == 0 {
            return Vec::new();
        }
        let mut order = Vec::with_capacity(max.min(n));
        if !self.pieces_have[0] {
            order.push(0);
        }
        if n > 1 && !self.pieces_have[n - 1] && order.len() < max {
            order.push(n - 1);
        }
        for (i, &have) in self
            .pieces_have
            .iter()
            .enumerate()
            .take(n.saturating_sub(1))
            .skip(1)
        {
            if order.len() >= max {
                break;
            }
            if !have {
                order.push(i);
            }
        }
        order
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TorrentAddOptions {
    pub save_dir: Option<PathBuf>,
    pub no_outer_folder: bool,
    pub use_existing_files: bool,
    pub start_paused: bool,
    pub sequential: bool,
    pub selected_files: Option<Vec<usize>>,
}

/// K08: Çok dosyalı torrentlerde açık dosya bütçesini aşmayan LRU dosya tutacağı önbelleği.
pub struct OpenFilePool {
    cap: usize,
    handles: HashMap<PathBuf, (u64, File)>,
    tick: u64,
}

impl OpenFilePool {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            handles: HashMap::new(),
            tick: 0,
        }
    }

    pub fn open_read(&mut self, path: &Path) -> std::io::Result<&mut File> {
        self.tick += 1;
        let t = self.tick;
        if !self.handles.contains_key(path) {
            if self.handles.len() >= self.cap
                && let Some(oldest) = self
                    .handles
                    .iter()
                    .min_by_key(|(_, (ts, _))| *ts)
                    .map(|(k, _)| k.clone())
            {
                self.handles.remove(&oldest);
            }
            let f = File::open(path)?;
            self.handles.insert(path.to_path_buf(), (t, f));
        }
        let entry = self.handles.get_mut(path).unwrap();
        entry.0 = t;
        Ok(&mut entry.1)
    }

    pub fn open_count(&self) -> usize {
        self.handles.len()
    }
}

impl Manager {
    pub fn torrent_settings(&self) -> TorrentSettings {
        self.store
            .setting::<TorrentSettings>(TORRENT_SETTINGS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
            .normalize()
    }

    pub fn set_torrent_settings(
        &self,
        settings: TorrentSettings,
    ) -> Result<TorrentSettings, ManagerError> {
        let norm = settings.normalize();
        if let Some(dir) = &norm.watch_dir
            && self.torrent_settings().watch_dir.as_ref() != Some(dir)
        {
            self.torrent_watch_begin(dir)?;
        }
        self.store.set_setting(TORRENT_SETTINGS_KEY, &norm)?;
        Ok(norm)
    }

    /// İnmekte olan ve yarım duraklatılmış torrentler (paylaşılanlar ve bitenler değil).
    pub fn unfinished_torrents(&self) -> Vec<TorrentBrief> {
        self.stored_torrents()
            .into_iter()
            .filter(|r| matches!(r.state, TorrentState::Downloading | TorrentState::Paused))
            .map(|r| {
                let sel = || r.files.iter().filter(|f| f.selected);
                let (done, total, bps) = self.bt.wanted_progress(r.id).unwrap_or_else(|| {
                    (
                        sel().map(|f| f.completed_bytes).sum(),
                        sel().map(|f| f.size).sum(),
                        0,
                    )
                });
                TorrentBrief {
                    id: r.id,
                    name: r.name,
                    state: r.state,
                    total,
                    done,
                    bps,
                }
            })
            .filter(|b| b.state == TorrentState::Downloading || b.total == 0 || b.done < b.total)
            .collect()
    }

    /// Torrent listesi; çalışanlarda canlı eş, hız ve parça durumuyla.
    pub fn list_torrents(&self) -> Vec<TorrentRecord> {
        let mut list = self.stored_torrents();
        for r in &mut list {
            self.bt.overlay(r);
        }
        list
    }

    /// Veritabanındaki hâli (canlı durum katılmadan).
    pub(super) fn stored_torrents(&self) -> Vec<TorrentRecord> {
        self.store
            .setting::<Vec<TorrentRecord>>(TORRENTS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Tek kaydı kilit altında günceller; kayıt yoksa `None`.
    pub(super) fn update_torrent(
        &self,
        id: u64,
        f: impl FnOnce(&mut TorrentRecord),
    ) -> Option<TorrentRecord> {
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list.iter_mut().find(|t| t.id == id)?;
        f(rec);
        let out = rec.clone();
        self.save_torrents(&list).ok()?;
        Some(out)
    }

    fn save_torrents(&self, list: &[TorrentRecord]) -> Result<(), ManagerError> {
        let vec = list.to_vec();
        self.store.set_setting(TORRENTS_KEY, &vec)?;
        Ok(())
    }

    /// K01: `.torrent` baytlarından yeni torrent ekler; K08 gereği var olan dosyaların üstüne
    /// asla izinsiz yazmaz.
    pub fn add_torrent_bytes(
        &self,
        bytes: &[u8],
        opts: TorrentAddOptions,
    ) -> Result<TorrentRecord, ManagerError> {
        let meta = parse_torrent(bytes).map_err(ManagerError::Refused)?;
        if let (Ok(info), Some(h)) = (
            extract_raw_info_slice(bytes),
            hex::decode(&meta.info_hash)
                .ok()
                .and_then(|v| <[u8; 20]>::try_from(v).ok()),
        ) {
            self.bt.remember_info(h, info.to_vec());
        }
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        if let Some(existing) = list.iter().find(|t| t.info_hash == meta.info_hash) {
            return Ok(existing.clone());
        }
        let cfg = self.torrent_settings();
        let next_id = list.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let save_dir = opts.save_dir.clone().unwrap_or_else(|| self.default_dir());
        let mut rec = TorrentRecord {
            id: next_id,
            info_hash: meta.info_hash.clone(),
            info_hash_v2: meta.info_hash_v2.clone(),
            name: String::new(),
            save_dir,
            no_outer_folder: opts.no_outer_folder,
            use_existing_files: opts.use_existing_files,
            sequential: opts.sequential,
            state: if opts.start_paused {
                TorrentState::Paused
            } else {
                TorrentState::Downloading
            },
            total_size: 0,
            downloaded_bytes: 0,
            uploaded_bytes: 0,
            seeding_secs: 0,
            piece_length: 0,
            piece_count: 0,
            pieces_have: Vec::new(),
            piece_hashes_hex: Vec::new(),
            files: Vec::new(),
            trackers: self.initial_trackers(&meta.trackers, &cfg, meta.private),
            peers: Vec::new(),
            is_multi_file: false,
            error: None,
            added_at: now_unix(),
            private: false,
            down_bps: 0,
            up_bps: 0,
            web_seeds: Vec::new(),
            v2_pieces: Vec::new(),
        };
        apply_meta(&mut rec, &meta, opts.selected_files.as_deref(), &cfg);
        rec.web_seeds = self.allowed_web_seeds(&meta.web_seeds);
        list.insert(0, rec.clone());
        self.save_torrents(&list)?;
        self.bt.changed.notify_one();
        Ok(rec)
    }

    /// Torrentin kendi tracker'ları, sonra kullanıcının ve genel listeler (SSRF denetimli).
    /// Özel torrent (BEP 27) yalnızca kendi tracker'larına duyurulur.
    fn initial_trackers(
        &self,
        own: &[String],
        cfg: &TorrentSettings,
        private: bool,
    ) -> Vec<TorrentTracker> {
        let loopback = self.bt.allow_loopback();
        let mut trackers: Vec<TorrentTracker> = Vec::new();
        for tr in own
            .iter()
            .chain(cfg.custom_trackers.iter().filter(|_| !private))
            .chain(cfg.public_trackers.iter().filter(|_| !private))
        {
            let ok = is_allowed_tracker_url(tr) || (loopback && tr.contains("://127.0.0.1:"));
            if ok && !trackers.iter().any(|x| &x.url == tr) {
                trackers.push(TorrentTracker {
                    url: tr.clone(),
                    status: "Bekliyor".into(),
                    seeders: None,
                    leechers: None,
                    peers: 0,
                    last_error: None,
                });
            }
        }
        trackers
    }

    /// Eski kayıtlarda özel torrentlere eklenmiş genel tracker'ları çıkarır. Geriye hiç tracker
    /// kalmayacaksa torrentin kendi adresi olabilir: dokunulmaz.
    pub(super) fn drop_public_trackers_from_private(&self) {
        let _g = self.bt.list_lock.lock().unwrap();
        let public = self.torrent_settings().public_trackers;
        let mut list = self.stored_torrents();
        let mut changed = false;
        for rec in list.iter_mut().filter(|r| r.private) {
            let is_public = |t: &TorrentTracker| public.contains(&t.url);
            if rec.trackers.iter().any(is_public) && !rec.trackers.iter().all(is_public) {
                rec.trackers.retain(|t| !is_public(t));
                changed = true;
            }
        }
        if changed {
            let _ = self.save_torrents(&list);
        }
    }

    /// BEP 19: Yalnızca herkese açık adresteki WebSeed'ler (test kancasıyla yerel adres de).
    fn allowed_web_seeds(&self, urls: &[String]) -> Vec<String> {
        let loopback = self.bt.allow_loopback();
        urls.iter()
            .filter(|u| {
                is_allowed_tracker_url(u)
                    || (loopback
                        && (u.starts_with("http://127.0.0.1:")
                            || u.starts_with("http://localhost:")))
            })
            .cloned()
            .collect()
    }

    /// K01: Magnet URI'den yeni torrent ekler.
    pub fn add_magnet(
        &self,
        magnet: &str,
        opts: TorrentAddOptions,
    ) -> Result<TorrentRecord, ManagerError> {
        let m = parse_magnet(magnet).map_err(ManagerError::Refused)?;
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        if let Some(existing) = list.iter().find(|t| {
            t.info_hash == m.info_hash
                || (m.info_hash_v2.is_some() && t.info_hash_v2 == m.info_hash_v2)
        }) {
            return Ok(existing.clone());
        }
        let cfg = self.torrent_settings();
        let next_id = list.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let save_dir = opts.save_dir.unwrap_or_else(|| self.default_dir());
        let name = m
            .name
            .and_then(|n| crate::name::sanitize(&n))
            .unwrap_or_else(|| m.info_hash.clone());
        let trackers = self.initial_trackers(&m.trackers, &cfg, false);
        let rec = TorrentRecord {
            id: next_id,
            info_hash: m.info_hash,
            info_hash_v2: m.info_hash_v2,
            name,
            save_dir,
            no_outer_folder: opts.no_outer_folder,
            use_existing_files: opts.use_existing_files,
            sequential: opts.sequential,
            state: if opts.start_paused {
                TorrentState::Paused
            } else {
                TorrentState::Downloading
            },
            total_size: m.exact_length.unwrap_or(0),
            downloaded_bytes: 0,
            uploaded_bytes: 0,
            seeding_secs: 0,
            piece_length: 0,
            piece_count: 0,
            pieces_have: Vec::new(),
            piece_hashes_hex: Vec::new(),
            files: Vec::new(),
            trackers,
            peers: Vec::new(),
            is_multi_file: false,
            error: None,
            added_at: now_unix(),
            private: false,
            down_bps: 0,
            up_bps: 0,
            web_seeds: self.allowed_web_seeds(&m.web_seeds),
            v2_pieces: Vec::new(),
        };
        list.insert(0, rec.clone());
        self.save_torrents(&list)?;
        self.bt.changed.notify_one();
        Ok(rec)
    }

    /// K01: Çalışan, durmuş veya bitmiş torrentte sonradan dosya seçimini günceller.
    pub fn set_torrent_files(
        &self,
        id: u64,
        selected: &[usize],
    ) -> Result<TorrentRecord, ManagerError> {
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        for f in &mut rec.files {
            f.selected = !f.pad && selected.contains(&f.index);
        }
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K01: Dosyaların indirme önceliği; çalışan torrentte bir iki saniye içinde etkili olur.
    /// Seçili olmayan dosyada da saklanır, seçilince geçerli olur.
    pub fn set_torrent_file_priority(
        &self,
        id: u64,
        files: &[usize],
        priority: FilePriority,
    ) -> Result<TorrentRecord, ManagerError> {
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        for f in &mut rec.files {
            if files.contains(&f.index) {
                f.priority = priority;
            }
        }
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K01: Dosyayı ad ve uzantı ayrı olarak güvenle yeniden adlandırır.
    pub fn rename_torrent_file(
        &self,
        id: u64,
        file_index: usize,
        stem: &str,
        ext: &str,
    ) -> Result<TorrentRecord, ManagerError> {
        let s = stem.trim();
        let e = ext.trim().trim_start_matches('.');
        if s.is_empty() {
            return Err(ManagerError::Refused("Dosya adı boş olamaz.".into()));
        }
        let raw_name = if e.is_empty() {
            s.to_string()
        } else {
            format!("{s}.{e}")
        };
        let safe_name = validate_torrent_rel_path(&[raw_name]).map_err(ManagerError::Refused)?;

        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        let old_path = {
            let f = rec
                .files
                .iter()
                .find(|x| x.index == file_index)
                .ok_or_else(|| ManagerError::Refused("Dosya bulunamadı.".into()))?;
            rec.file_disk_path(f)
        };
        if let Some(f) = rec.files.iter_mut().find(|x| x.index == file_index) {
            f.display_name = safe_name;
        }
        let new_path = {
            let f = rec.files.iter().find(|x| x.index == file_index).unwrap();
            rec.file_disk_path(f)
        };
        if old_path.exists() && old_path != new_path {
            if new_path.exists() {
                return Err(ManagerError::Refused(
                    "Hedef adda zaten bir dosya var; üzerine yazılmadı.".into(),
                ));
            }
            fs::rename(&old_path, &new_path)
                .map_err(|err| ManagerError::Refused(err.to_string()))?;
        }
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K03: Diskteki parçaları gerçek SHA-1 özetleriyle yeniden denetler.
    pub fn recheck_torrent(&self, id: u64) -> Result<TorrentRecord, ManagerError> {
        // Çalışan oturum durur; motor bir sonraki turda denetlenmiş haritayla sürdürür.
        self.bt_stop_session(id);
        let max_open = self.torrent_settings().max_open_files;
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        verify_torrent_on_disk(rec, max_open).map_err(ManagerError::Refused)?;
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K03: Sıralı indirme (ilk ve son parça önce) aç/kapa.
    pub fn set_torrent_sequential(
        &self,
        id: u64,
        sequential: bool,
    ) -> Result<TorrentRecord, ManagerError> {
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        rec.sequential = sequential;
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K03: Torrent'e yeni tracker ekler (SSRF denetimli).
    pub fn add_torrent_tracker(
        &self,
        id: u64,
        tracker_url: &str,
    ) -> Result<TorrentRecord, ManagerError> {
        if !is_allowed_tracker_url(tracker_url) {
            return Err(ManagerError::Refused(
                "Tracker adresi geçersiz veya yerel/özel ağa işaret ettiği için reddedildi.".into(),
            ));
        }
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        if !rec.trackers.iter().any(|t| t.url == tracker_url.trim()) {
            rec.trackers.push(TorrentTracker {
                url: tracker_url.trim().to_string(),
                status: "Eklendi".into(),
                seeders: None,
                leechers: None,
                peers: 0,
                last_error: None,
            });
        }
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K03: Yeniden duyuru. Torrent çalışıyorsa motor tüm tracker'lara hemen duyurur; çalışmıyorsa
    /// tek seferlik duyuru yapılır ve tracker durumu ile bulunan eşler kayda yazılır.
    pub async fn reannounce_torrent(&self, id: u64) -> Result<TorrentRecord, ManagerError> {
        if self.bt_force_announce(id) {
            tokio::time::sleep(Duration::from_millis(1500)).await;
        } else {
            self.bt_announce_once(id).await?;
        }
        self.list_torrents()
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))
    }

    pub fn set_torrent_state(
        &self,
        id: u64,
        state: TorrentState,
    ) -> Result<TorrentRecord, ManagerError> {
        if !matches!(state, TorrentState::Downloading | TorrentState::Seeding) {
            self.bt_stop_session(id);
        }
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        rec.state = state;
        let out = rec.clone();
        self.save_torrents(&list)?;
        self.bt.changed.notify_one();
        Ok(out)
    }

    /// K08: Torrent'i listeden kaldırır; `with_files` açıksa YALNIZCA Akış'ın kendi oluşturduğu
    /// (`owned_by_akis == true`) dosyaları siler, kullanıcıya ait eski dosyalara asla dokunmaz!
    pub fn delete_torrent(&self, id: u64, with_files: bool) -> Result<usize, ManagerError> {
        self.bt_stop_session(id);
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let Some(pos) = list.iter().position(|t| t.id == id) else {
            return Ok(0);
        };
        let rec = list.remove(pos);
        let mut deleted_files = 0usize;
        if with_files {
            for f in &rec.files {
                if !f.owned_by_akis {
                    continue;
                }
                let p = rec.file_disk_path(f);
                if p.is_file() && fs::remove_file(&p).is_ok() {
                    deleted_files += 1;
                }
            }
        }
        self.save_torrents(&list)?;
        Ok(deleted_files)
    }

    /// K08: Bir torrent dosyasına güvenli yazım (yalnızca kendi oluşturduğu dosyaları sahiplenir).
    pub fn write_torrent_file_safely(
        &self,
        id: u64,
        file_index: usize,
        data: &[u8],
    ) -> Result<PathBuf, ManagerError> {
        let _g = self.bt.list_lock.lock().unwrap();
        let mut list = self.stored_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        let (path, owned) = {
            let f = rec
                .files
                .iter()
                .find(|x| x.index == file_index)
                .ok_or_else(|| ManagerError::Refused("Dosya bulunamadı.".into()))?;
            (rec.file_disk_path(f), f.owned_by_akis)
        };
        if path.exists() && !owned {
            return Err(ManagerError::Refused(
                "Hedef dosya Akış'a ait değil; üzerine yazılmadı (K08).".into(),
            ));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| ManagerError::Refused(e.to_string()))?;
        }
        let mut f = File::create(&path).map_err(|e| ManagerError::Refused(e.to_string()))?;
        f.write_all(data)
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        if let Some(ent) = rec.files.iter_mut().find(|x| x.index == file_index) {
            ent.owned_by_akis = true;
            ent.completed_bytes = data.len() as u64;
        }
        self.save_torrents(&list)?;
        Ok(path)
    }
}

/// Üst veriyi (`.torrent` ya da magnet'ten gelen `info`) kayda işler: ad, dosyalar, parçalar.
/// K08: "Var olan dosyaları kullan" seçilmediyse çakışan dosyanın adı benzersizleştirilir;
/// seçildiyse diskteki parçalar doğrulanır (dosyalar kullanıcının kalır).
pub(super) fn apply_meta(
    rec: &mut TorrentRecord,
    meta: &TorrentMeta,
    selected: Option<&[usize]>,
    cfg: &TorrentSettings,
) {
    if rec.name.is_empty() || rec.name == rec.info_hash || rec.piece_count == 0 {
        rec.name = meta.name.clone();
    }
    rec.info_hash_v2 = meta.info_hash_v2.clone();
    rec.total_size = meta.total_size;
    rec.piece_length = meta.piece_length;
    rec.piece_count = meta.piece_count;
    rec.pieces_have = vec![false; meta.piece_count];
    rec.piece_hashes_hex = meta.piece_hashes.iter().map(hex::encode).collect();
    rec.v2_pieces = meta.v2_pieces.clone();
    rec.is_multi_file = meta.is_multi_file;
    rec.private = meta.private;
    rec.downloaded_bytes = 0;
    rec.files = meta
        .files
        .iter()
        .map(|f| TorrentFileEntry {
            index: f.index,
            rel_path: f.rel_path.clone(),
            display_name: Path::new(&f.rel_path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.rel_path.clone()),
            size: f.size,
            selected: !f.pad && selected.is_none_or(|s| s.contains(&f.index)),
            priority: FilePriority::Normal,
            owned_by_akis: false,
            completed_bytes: 0,
            pad: f.pad,
        })
        .collect();
    if !rec.use_existing_files {
        for idx in 0..rec.files.len() {
            let p = rec.file_disk_path(&rec.files[idx]);
            if !rec.files[idx].pad && p.exists() {
                let unique = non_colliding_name(
                    p.parent().unwrap_or(Path::new(".")),
                    &rec.files[idx].display_name,
                );
                rec.files[idx].display_name = unique;
            }
        }
    } else {
        let _ = verify_torrent_on_disk(rec, cfg.max_open_files);
        if rec.state == TorrentState::Done && cfg.seed_after_finish {
            rec.state = TorrentState::Seeding;
        }
    }
}

/// Diskteki torrent dosyalarını `OpenFilePool` bütçesi içinde gerçek SHA-1 parça özetleriyle doğrular.
fn verify_torrent_on_disk(rec: &mut TorrentRecord, max_open_files: usize) -> Result<(), String> {
    if rec.piece_length > 0 && rec.piece_hashes_hex.is_empty() && !rec.v2_pieces.is_empty() {
        return verify_v2_on_disk(rec, max_open_files);
    }
    if rec.piece_length == 0 || rec.piece_hashes_hex.is_empty() {
        return Ok(());
    }
    let mut pool = OpenFilePool::new(max_open_files);
    // Dolgu dosyaları diskte yoktur; aralıkları sıfırdır (`None`).
    let mut file_ranges: Vec<(u64, u64, Option<PathBuf>)> = Vec::with_capacity(rec.files.len());
    let mut offset = 0u64;
    for f in &rec.files {
        let end = offset.saturating_add(f.size);
        file_ranges.push((offset, end, (!f.pad).then(|| rec.file_disk_path(f))));
        offset = end;
    }

    let mut have = vec![false; rec.piece_hashes_hex.len()];
    let mut verified_bytes = 0u64;
    let mut buf = Vec::new();
    for (pidx, expected_hex) in rec.piece_hashes_hex.iter().enumerate() {
        let p_start = (pidx as u64) * rec.piece_length;
        let p_end = (p_start + rec.piece_length).min(rec.total_size);
        let p_len = (p_end - p_start) as usize;
        buf.clear();
        buf.resize(p_len, 0);
        let mut ok_read = true;
        let mut written = 0usize;
        for (f_start, f_end, path) in &file_ranges {
            if *f_end <= p_start || *f_start >= p_end {
                continue;
            }
            let r_start = p_start.max(*f_start);
            let r_end = p_end.min(*f_end);
            let want = (r_end - r_start) as usize;
            let file_off = r_start - *f_start;
            let Some(path) = path else {
                buf[written..written + want].fill(0);
                written += want;
                continue;
            };
            let Ok(file) = pool.open_read(path) else {
                ok_read = false;
                break;
            };
            if file.seek(SeekFrom::Start(file_off)).is_err()
                || file.read_exact(&mut buf[written..written + want]).is_err()
            {
                ok_read = false;
                break;
            }
            written += want;
        }
        if ok_read && written == p_len {
            let actual = hex::encode(sha1_digest(&buf));
            if actual.eq_ignore_ascii_case(expected_hex) {
                have[pidx] = true;
                verified_bytes = verified_bytes.saturating_add(p_len as u64);
            }
        }
    }

    rec.pieces_have = have;
    rec.downloaded_bytes = verified_bytes;
    if verified_bytes >= rec.total_size && rec.total_size > 0 {
        rec.state = TorrentState::Done;
        for f in &mut rec.files {
            f.completed_bytes = f.size;
        }
    }
    Ok(())
}

/// Saf v2: her dosya kendi parçalarıyla SHA-256 Merkle özetine göre doğrulanır.
fn verify_v2_on_disk(rec: &mut TorrentRecord, max_open_files: usize) -> Result<(), String> {
    use super::bt_extra::{merkle_root_bep52, piece_hash_v2};
    let pl = rec.piece_length;
    let mut pool = OpenFilePool::new(max_open_files);
    let mut have = vec![false; rec.v2_pieces.len()];
    let mut verified_bytes = 0u64;
    let mut pidx = 0usize;
    let mut buf = Vec::new();
    let files: Vec<(u64, PathBuf)> = rec
        .files
        .iter()
        .map(|f| (f.size, rec.file_disk_path(f)))
        .collect();
    for (size, path) in files {
        let mut off = 0u64;
        while off < size {
            let Some(want) = rec.v2_pieces.get(pidx) else {
                return Err("v2 parça sayısı dosyalarla uyuşmuyor.".into());
            };
            let len = (size - off).min(pl) as usize;
            buf.clear();
            buf.resize(len, 0);
            let read = pool.open_read(&path).is_ok_and(|f| {
                f.seek(SeekFrom::Start(off)).is_ok() && f.read_exact(&mut buf).is_ok()
            });
            if read {
                let got = if want.whole_file {
                    merkle_root_bep52(&buf)
                } else {
                    piece_hash_v2(&buf, pl as usize)
                };
                if hex::encode(got).eq_ignore_ascii_case(&want.hash) {
                    have[pidx] = true;
                    verified_bytes = verified_bytes.saturating_add(len as u64);
                }
            }
            off += len as u64;
            pidx += 1;
        }
    }
    rec.pieces_have = have;
    rec.downloaded_bytes = verified_bytes;
    if verified_bytes >= rec.total_size && rec.total_size > 0 {
        rec.state = TorrentState::Done;
        for f in &mut rec.files {
            f.completed_bytes = f.size;
        }
    }
    Ok(())
}

fn non_colliding_name(dir: &Path, name: &str) -> String {
    let (base, ext) = match name.rsplit_once('.') {
        Some((b, e)) if !b.is_empty() => (b, format!(".{e}")),
        _ => (name, String::new()),
    };
    for i in 2..10_000 {
        let cand = format!("{base} ({i}){ext}");
        if !dir.join(&cand).exists() {
            return cand;
        }
    }
    format!("{base}-{}{ext}", now_unix())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
