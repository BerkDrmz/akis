//! BitTorrent oturum yönetimi, parça doğrulama, tracker duyurusu ve dosya güvenliği (K01–K08).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr};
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
        }
    }
}

impl TorrentSettings {
    pub fn normalize(mut self) -> Self {
        if let Some(lim) = self.global_upload_limit_kib {
            self.global_upload_limit_kib = Some(lim.max(MIN_UPLOAD_LIMIT_KIB));
        }
        self.max_open_files = self.max_open_files.clamp(8, 512);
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFileEntry {
    pub index: usize,
    /// Torrent içi göreli yol.
    pub rel_path: String,
    /// K01: Yeniden adlandırılabilen dosya adı (stem + ext ayrı düzenlenir).
    pub display_name: String,
    pub size: u64,
    pub selected: bool,
    /// K08: Bu dosyayı Akış mı oluşturdu? Yalnızca `true` olanlar silmede kaldırılır.
    pub owned_by_akis: bool,
    pub completed_bytes: u64,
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
        build_magnet_uri(&self.info_hash, &self.name, &trs)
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
        self.store.set_setting(TORRENT_SETTINGS_KEY, &norm)?;
        Ok(norm)
    }

    pub fn list_torrents(&self) -> Vec<TorrentRecord> {
        self.store
            .setting::<Vec<TorrentRecord>>(TORRENTS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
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
        let mut list = self.list_torrents();
        if let Some(existing) = list.iter().find(|t| t.info_hash == meta.info_hash) {
            return Ok(existing.clone());
        }
        let cfg = self.torrent_settings();
        let next_id = list.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let save_dir = opts.save_dir.unwrap_or_else(|| self.default_dir.clone());

        let mut trackers: Vec<TorrentTracker> = Vec::new();
        for tr in meta
            .trackers
            .iter()
            .chain(cfg.custom_trackers.iter())
            .chain(cfg.public_trackers.iter())
        {
            if is_allowed_tracker_url(tr) && !trackers.iter().any(|x| &x.url == tr) {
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

        let mut files = Vec::with_capacity(meta.files.len());
        for f in &meta.files {
            let selected = opts
                .selected_files
                .as_ref()
                .map(|s| s.contains(&f.index))
                .unwrap_or(true);
            let display_name = Path::new(&f.rel_path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.rel_path.clone());
            files.push(TorrentFileEntry {
                index: f.index,
                rel_path: f.rel_path.clone(),
                display_name,
                size: f.size,
                selected,
                owned_by_akis: false,
                completed_bytes: 0,
            });
        }

        let mut rec = TorrentRecord {
            id: next_id,
            info_hash: meta.info_hash,
            info_hash_v2: meta.info_hash_v2,
            name: meta.name,
            save_dir,
            no_outer_folder: opts.no_outer_folder,
            use_existing_files: opts.use_existing_files,
            sequential: opts.sequential,
            state: if opts.start_paused {
                TorrentState::Paused
            } else {
                TorrentState::Downloading
            },
            total_size: meta.total_size,
            downloaded_bytes: 0,
            uploaded_bytes: 0,
            seeding_secs: 0,
            piece_length: meta.piece_length,
            piece_count: meta.piece_count,
            pieces_have: vec![false; meta.piece_count],
            piece_hashes_hex: meta.piece_hashes.iter().map(hex::encode).collect(),
            files,
            trackers,
            peers: Vec::new(),
            is_multi_file: meta.is_multi_file,
            error: None,
            added_at: now_unix(),
        };

        // K08: Var olan dosyaları kullan seçilmediyse çakışan dosyanın üzerine ASLA yazma:
        // çakışan dosya adını benzersizleştir.
        if !rec.use_existing_files {
            for idx in 0..rec.files.len() {
                let p = rec.file_disk_path(&rec.files[idx]);
                if p.exists() {
                    let unique = non_colliding_name(
                        p.parent().unwrap_or(Path::new(".")),
                        &rec.files[idx].display_name,
                    );
                    rec.files[idx].display_name = unique;
                }
            }
        } else {
            // Var olan dosyaları doğrula (K01 + K08: owned_by_akis false kalır!).
            let _ = verify_torrent_on_disk(&mut rec, cfg.max_open_files);
        }

        list.insert(0, rec.clone());
        self.save_torrents(&list)?;
        Ok(rec)
    }

    /// K01: Magnet URI'den yeni torrent ekler.
    pub fn add_magnet(
        &self,
        magnet: &str,
        opts: TorrentAddOptions,
    ) -> Result<TorrentRecord, ManagerError> {
        let m = parse_magnet(magnet).map_err(ManagerError::Refused)?;
        let mut list = self.list_torrents();
        if let Some(existing) = list.iter().find(|t| t.info_hash == m.info_hash) {
            return Ok(existing.clone());
        }
        let cfg = self.torrent_settings();
        let next_id = list.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let save_dir = opts.save_dir.unwrap_or_else(|| self.default_dir.clone());
        let name = m
            .name
            .and_then(|n| crate::name::sanitize(&n))
            .unwrap_or_else(|| m.info_hash.clone());
        let mut trackers: Vec<TorrentTracker> = Vec::new();
        for tr in m
            .trackers
            .iter()
            .chain(cfg.custom_trackers.iter())
            .chain(cfg.public_trackers.iter())
        {
            if is_allowed_tracker_url(tr) && !trackers.iter().any(|x| &x.url == tr) {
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
        };
        list.insert(0, rec.clone());
        self.save_torrents(&list)?;
        Ok(rec)
    }

    /// K01: Çalışan, durmuş veya bitmiş torrentte sonradan dosya seçimini günceller.
    pub fn set_torrent_files(
        &self,
        id: u64,
        selected: &[usize],
    ) -> Result<TorrentRecord, ManagerError> {
        let mut list = self.list_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        for f in &mut rec.files {
            f.selected = selected.contains(&f.index);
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

        let mut list = self.list_torrents();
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
        let max_open = self.torrent_settings().max_open_files;
        let mut list = self.list_torrents();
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
        let mut list = self.list_torrents();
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
        let mut list = self.list_torrents();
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

    /// K03: Tüm HTTP/HTTPS tracker'lara BEP-3 yeniden duyuru yapar (SSRF + blocklist + ana sürüm UA).
    pub async fn reannounce_torrent(&self, id: u64) -> Result<TorrentRecord, ManagerError> {
        let cfg = self.torrent_settings();
        let blocklist = cfg
            .blocklist_path
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|s| IpBlocklist::parse(&s))
            .unwrap_or_default();
        let mut list = self.list_torrents();
        let Some(pos) = list.iter().position(|t| t.id == id) else {
            return Err(ManagerError::Refused("Torrent bulunamadı.".into()));
        };
        let mut rec = list[pos].clone();
        let Ok(hash_bytes) = hex::decode(&rec.info_hash) else {
            return Err(ManagerError::Refused("Geçersiz info hash.".into()));
        };
        let hash_enc: String = hash_bytes.iter().map(|b| format!("%{b:02X}")).collect();
        let peer_id = "-AK0000-000000000001";
        let client = self.network().client_with(true, &[], None)?;

        for tr in &mut rec.trackers {
            if !tr.url.starts_with("http://") && !tr.url.starts_with("https://") {
                continue;
            }
            if !is_allowed_tracker_url(&tr.url) {
                tr.status = "Engellendi (SSRF)".into();
                continue;
            }
            let sep = if tr.url.contains('?') { '&' } else { '?' };
            let left = rec.total_size.saturating_sub(rec.downloaded_bytes);
            let ann = format!(
                "{}{sep}info_hash={hash_enc}&peer_id={peer_id}&port=6881&uploaded={}&downloaded={}&left={left}&compact=1",
                tr.url, rec.uploaded_bytes, rec.downloaded_bytes
            );
            match tokio::time::timeout(
                Duration::from_secs(10),
                client
                    .get(&ann)
                    .header(reqwest::header::USER_AGENT, CLIENT_USER_AGENT)
                    .send(),
            )
            .await
            {
                Ok(Ok(resp)) if resp.status().is_success() => {
                    if let Ok(body) = resp.bytes().await
                        && let Ok(bv) = decode_bencode(&body)
                    {
                        if let Some(fail) = bv.get("failure reason").and_then(|v| v.as_str()) {
                            tr.status = "Hata".into();
                            tr.last_error = Some(fail);
                            continue;
                        }
                        tr.seeders = bv
                            .get("complete")
                            .and_then(|v| v.as_i64())
                            .map(|n| n as u32);
                        tr.leechers = bv
                            .get("incomplete")
                            .and_then(|v| v.as_i64())
                            .map(|n| n as u32);
                        let mut added_peers = 0usize;
                        if let Some(compact) = bv.get("peers").and_then(|v| v.as_bytes()) {
                            let (chunks, _) = compact.as_chunks::<6>();
                            for c in chunks {
                                let ip = IpAddr::V4(Ipv4Addr::new(c[0], c[1], c[2], c[3]));
                                let port = u16::from_be_bytes([c[4], c[5]]);
                                if port > 0
                                    && is_allowed_peer(ip, &blocklist, cfg.local_peer_discovery)
                                {
                                    added_peers += 1;
                                    let ips = ip.to_string();
                                    if !rec.peers.iter().any(|p| p.ip == ips && p.port == port) {
                                        rec.peers.push(TorrentPeer {
                                            ip: ips,
                                            port,
                                            client: "—".into(),
                                            down_bps: 0,
                                            up_bps: 0,
                                            progress: 0.0,
                                        });
                                    }
                                }
                            }
                        }
                        tr.peers = added_peers;
                        tr.status = "Çalışıyor".into();
                        tr.last_error = None;
                    }
                }
                Ok(Ok(r)) => {
                    tr.status = format!("HTTP {}", r.status().as_u16());
                }
                Ok(Err(e)) => {
                    tr.status = "Ulaşılamadı".into();
                    tr.last_error = Some(e.to_string());
                }
                Err(_) => {
                    tr.status = "Zaman aşımı".into();
                }
            }
        }
        list[pos] = rec.clone();
        self.save_torrents(&list)?;
        Ok(rec)
    }

    pub fn set_torrent_state(
        &self,
        id: u64,
        state: TorrentState,
    ) -> Result<TorrentRecord, ManagerError> {
        let mut list = self.list_torrents();
        let rec = list
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ManagerError::Refused("Torrent bulunamadı.".into()))?;
        rec.state = state;
        let out = rec.clone();
        self.save_torrents(&list)?;
        Ok(out)
    }

    /// K08: Torrent'i listeden kaldırır; `with_files` açıksa YALNIZCA Akış'ın kendi oluşturduğu
    /// (`owned_by_akis == true`) dosyaları siler, kullanıcıya ait eski dosyalara asla dokunmaz!
    pub fn delete_torrent(&self, id: u64, with_files: bool) -> Result<usize, ManagerError> {
        let mut list = self.list_torrents();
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
        let mut list = self.list_torrents();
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

/// Diskteki torrent dosyalarını `OpenFilePool` bütçesi içinde gerçek SHA-1 parça özetleriyle doğrular.
fn verify_torrent_on_disk(rec: &mut TorrentRecord, max_open_files: usize) -> Result<(), String> {
    if rec.piece_length == 0 || rec.piece_hashes_hex.is_empty() {
        return Ok(());
    }
    let mut pool = OpenFilePool::new(max_open_files);
    let mut file_ranges: Vec<(u64, u64, PathBuf)> = Vec::with_capacity(rec.files.len());
    let mut offset = 0u64;
    for f in &rec.files {
        let end = offset.saturating_add(f.size);
        file_ranges.push((offset, end, rec.file_disk_path(f)));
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
