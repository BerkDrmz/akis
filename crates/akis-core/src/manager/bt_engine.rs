//! BitTorrent indirme / paylaşma motoru (K01–K08).
//!
//! - Eş protokolü (BEP 3), uzantılar (BEP 10), magnet üst verisi (BEP 9), eş değişimi (BEP 11).
//! - HTTP(S) ve UDP tracker (BEP 3 / 15), DHT (BEP 5).
//! - Blok düzeyinde parça seçici: en nadir parça önce (sıralı kipte ilk ve son parça önce),
//!   bitiş kipi (endgame), parça başına SHA-1 doğrulama; bozuk veri gönderen eş engellenir.
//! - Yalnızca seçili dosyalar diske yazılır; Akış'ın oluşturmadığı dosyanın üzerine yazılmaz (K08).
//! - Motor yalnızca etkin torrent varken dinler; son torrent bitince 60 sn sonra kapanır (K06).
//! - Proxy (torrent SOCKS5 ayarı ya da genel SOCKS proxy) varsa eşlere yalnızca proxy'den
//!   bağlanılır; gelen bağlantı, DHT ve UDP tracker kapatılır (gerçek adres sızmasın).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpSocket;
use tokio::sync::{Notify, broadcast, mpsc};
use tokio::task::{AbortHandle, JoinHandle};

use super::Manager;
use super::bencode::{
    IpBlocklist, MAX_WEB_SEEDS, is_allowed_peer, is_allowed_tracker_url, parse_torrent, sha1_digest,
};
use super::bt_dht::{DEFAULT_BOOTSTRAP, Dht, DhtConfig};
use super::bt_extra::{PortProto, merkle_root_bep52, piece_hash_v2, resolve_webseed_urls};
use super::bt_lpd;
use super::bt_portmap::{
    MAP_LIFETIME_SECS, Mapping, PORTMAP_SERVER_PORT, PortMapStatus, default_gateway, map_port,
    unmap_port,
};
use super::bt_tracker::{AnnounceEvent, AnnounceRequest, AnnounceResponse, announce_http};
use super::bt_udp::{UdpAnnounceOptions, announce_udp};
use super::bt_utp::UtpSocket;
use super::bt_v2::{Answer, Hash, HashReq, LayerFetch, LayerTree};
use super::bt_wire::{
    BLOCK_LEN, EXT_HANDSHAKE, ExtHandshake, Handshake, MAX_REQUEST_LEN, METADATA_PIECE, Message,
    MetadataMsg, OUR_UT_METADATA, OUR_UT_PEX, bitfield_from_bools, bitfield_get, bitfield_valid,
    client_from_peer_id, encode_pex, parse_pex, read_message,
};
use super::throttle::TokenBucket;
use super::torrent::{
    FilePriority, IDLE_SHUTDOWN_SECS, MAX_TORRENT_BYTES, TorrentPeer, TorrentRecord,
    TorrentSettings, TorrentState, TorrentTracker,
};
use crate::net::{Network, Proxy, RedirectGuard};

/// Torrent başına en çok bağlı eş.
const MAX_PEERS: usize = 40;
/// Aynı anda kurulmaya çalışılan bağlantı.
const MAX_HALF_OPEN: usize = 24;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// İstek bekleyen eş bu sürede hiç blok göndermezse bırakılır.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Hiç ileti gelmezse.
const PEER_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
/// Özet isteğini reddeden ya da yanıtsız bırakan eşe yeniden sorma aralığı.
const HASHES_RETRY: Duration = Duration::from_secs(30);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(60);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Aynı anda gönderim yapılan (choke'u kaldırılan) eş sayısı.
const UPLOAD_SLOTS: usize = 8;
/// Bellekte birikmekte olan parçaların toplam üst sınırı.
const MAX_ACTIVE_BYTES: u64 = 128 * 1024 * 1024;
const MIN_PIPELINE: usize = 16;
const MAX_PIPELINE: usize = 256;
/// İlk saniye dolmadan, yalnızca zamanında gelen isteklerle pencereyi büyüt.
/// Yavaş eş ve küçük reqq bildiren istemci gereğinden çok blok tutmasın.
fn startup_pipeline(depth: usize, downloaded: u64, elapsed: Duration, reqq: usize) -> usize {
    let blocks = downloaded / u64::from(BLOCK_LEN);
    let early = elapsed < Duration::from_secs(1)
        && blocks >= (depth / 2) as u64
        && downloaded as f64 >= (depth as f64 * f64::from(BLOCK_LEN)) * elapsed.as_secs_f64();
    if early {
        (depth * 2).min(128).min(reqq).max(depth)
    } else {
        depth
    }
}
const MAX_UPLOAD_QUEUE: usize = 256;
const PERSIST_EVERY: Duration = Duration::from_secs(3);
/// Bilinen eş adresi üst sınırı (kötü niyetli PEX / tracker belleği şişirmesin).
const MAX_KNOWN_PEERS: usize = 2000;
const MAX_OPEN_FILES_DEFAULT: usize = 64;
const DHT_NODES_KEY: &str = "bt_dht_nodes";

const DONE: u8 = u8::MAX;

/// Testlerin motoru yerel adreslerle çalıştırması için kancalar (gerçek kullanımda varsayılan).
#[derive(Debug, Clone, Default)]
pub struct BtHooks {
    /// 127.0.0.1 eş ve tracker'lara izin ver.
    pub allow_loopback: bool,
    /// Gelen bağlantı dinleme adresi (ör. `127.0.0.1:0`).
    pub listen: Option<SocketAddr>,
    /// DHT soket adresi ve önyükleme düğümleri.
    pub dht_bind: Option<SocketAddr>,
    pub dht_bootstrap: Option<Vec<String>>,
    /// NAT-PMP / PCP sunucusu (verilirse sistemin ağ geçidi aranmaz).
    pub nat_gateway: Option<SocketAddr>,
    /// UPnP SSDP araması için hedef (verilirse çok noktaya yayın yerine buraya).
    pub ssdp_target: Option<SocketAddr>,
    /// Test: TCP hiç kullanılmaz (dinleme de bağlanma da); eşler yalnızca uTP ile konuşur.
    pub tcp_disabled: bool,
    /// Test: LPD soketi çok noktaya yayın grubu yerine buraya bağlanır...
    pub lpd_bind: Option<SocketAddr>,
    /// ...ve duyurular grup yerine buraya gönderilir.
    pub lpd_target: Option<SocketAddr>,
}

/// Eş bağlantısının taşıması: TCP ya da uTP; oturum ikisini aynı biçimde kullanır.
trait PeerIo: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> PeerIo for T {}
type PeerStream = Box<dyn PeerIo>;

/// Eş listesinde gösterilen taşıma adı.
const TCP: &str = "TCP";
const UTP: &str = "uTP";

/// Port açma (NAT-PMP / PCP) görevi ve durumu.
#[derive(Default)]
struct NatSlot {
    port: u16,
    task: Option<AbortHandle>,
    status: PortMapStatus,
    mappings: Vec<Mapping>,
}

#[derive(Default)]
pub struct BtEngine {
    /// Torrent eklendi ya da başlatıldı: motor saniyelik turunu beklemeden bakar.
    pub(super) changed: Notify,
    /// Torrent listesinin oku-değiştir-yaz kilidi (motor ve kullanıcı komutları çakışmasın).
    pub(super) list_lock: Mutex<()>,
    running: AtomicBool,
    pub(super) watch_running: AtomicBool,
    pub(super) watch: Mutex<super::torrent_watch::WatchState>,
    sessions: Mutex<HashMap<u64, Arc<Session>>>,
    hooks: RwLock<BtHooks>,
    listener: Mutex<Option<(SocketAddr, AbortHandle)>>,
    /// uTP soketi (dinleme portunun UDP'si; DHT de bunu paylaşır) ve gelen kabul görevi.
    utp: Mutex<Option<(UtpSocket, Option<AbortHandle>)>>,
    dht: tokio::sync::Mutex<Option<Arc<Dht>>>,
    /// Dinleyici, uTP ve DHT soketlerinin bağlı olduğu bağdaştırıcı (değişirse yeniden kurulur).
    iface: Mutex<Option<String>>,
    /// Yerel eş keşfi (BEP 14) döngüsü.
    lpd: Mutex<Option<AbortHandle>>,
    /// `.torrent` ile eklenenlerin ham `info` sözlüğü (başkalarına üst veri vermek için).
    info_cache: Mutex<HashMap<[u8; 20], Arc<Vec<u8>>>>,
    /// Oturum başka özetle yeniden kurulurken (melez torrent) taşınan eşler.
    carry_peers: Mutex<HashMap<u64, Vec<SocketAddr>>>,
    idle_since: Mutex<Option<Instant>>,
    nat: Arc<Mutex<NatSlot>>,
    /// Yönlendiricinin verdiği dış port (0: eşleme yok, dinleme portu duyurulur).
    ext_port: Arc<AtomicU16>,
}

impl BtEngine {
    pub(super) fn hooks(&self) -> BtHooks {
        self.hooks.read().unwrap().clone()
    }

    pub(super) fn allow_loopback(&self) -> bool {
        self.hooks.read().unwrap().allow_loopback
    }

    pub(super) fn remember_info(&self, info_hash: [u8; 20], info: Vec<u8>) {
        let mut c = self.info_cache.lock().unwrap();
        if c.len() > 256 {
            c.clear();
        }
        c.insert(info_hash, Arc::new(info));
    }

    fn session(&self, id: u64) -> Option<Arc<Session>> {
        self.sessions.lock().unwrap().get(&id).cloned()
    }

    fn session_by_hash(&self, h: &[u8; 20]) -> Option<Arc<Session>> {
        self.sessions
            .lock()
            .unwrap()
            .values()
            .find(|s| &s.info_hash == h)
            .cloned()
    }

    /// Bellekteki canlı durumu (eşler, hız, parçalar) kayda işler.
    pub(super) fn overlay(&self, rec: &mut TorrentRecord) {
        if let Some(s) = self.session(rec.id) {
            s.overlay(rec);
        }
    }

    /// Çalışan torrentin seçili parçaları: (inen, toplam, hız).
    pub(super) fn wanted_progress(&self, id: u64) -> Option<(u64, u64, u64)> {
        let s = self.session(id)?;
        let st = s.st.lock().unwrap();
        let meta = st.meta.as_ref()?;
        let (mut done, mut total) = (0, 0);
        for i in (0..meta.count()).filter(|&i| st.wanted.get(i) == Some(&true)) {
            let n = u64::from(meta.piece_size(i));
            total += n;
            if st.have[i] {
                done += n;
            }
        }
        Some((done, total, st.down_bps))
    }

    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.listener.lock().unwrap().as_ref().map(|(a, _)| *a)
    }

    pub fn port_mapping(&self) -> PortMapStatus {
        self.nat.lock().unwrap().status.clone()
    }
}

// ============================================================================
// Parça seçici ve oturum durumu
// ============================================================================

#[derive(Debug)]
struct Meta {
    piece_len: u64,
    /// Parça adres alanının sonu (v2'de dosyalar parça sınırından başladığı için boşluklu).
    total: u64,
    /// Gerçek veri boyutu.
    bytes: u64,
    hashes: Vec<[u8; 20]>,
    /// Saf v2: parça başına (SHA-256, tüm dosyanın kökü mü) ve parça boyutu.
    v2: Vec<([u8; 32], bool)>,
    sizes: Vec<u32>,
}

impl Meta {
    fn count(&self) -> usize {
        if self.v2.is_empty() {
            self.hashes.len()
        } else {
            self.v2.len()
        }
    }

    fn piece_size(&self, i: usize) -> u32 {
        if let Some(s) = self.sizes.get(i) {
            return *s;
        }
        let start = i as u64 * self.piece_len;
        (self.total.saturating_sub(start)).min(self.piece_len) as u32
    }

    fn is_v2(&self) -> bool {
        !self.v2.is_empty()
    }

    /// Kayıttan parça bilgisi (v1 SHA-1 ya da saf v2 SHA-256).
    fn from_record(rec: &TorrentRecord) -> Result<Self, String> {
        if rec.piece_length == 0 {
            return Err("Torrentin parça boyutu yok.".into());
        }
        if rec.piece_hashes_hex.len() == rec.piece_count {
            let hashes: Option<Vec<[u8; 20]>> = rec
                .piece_hashes_hex
                .iter()
                .map(|h| hash_from_hex(h))
                .collect();
            return Ok(Self {
                piece_len: rec.piece_length,
                total: rec.total_size,
                bytes: rec.total_size,
                hashes: hashes.ok_or("Parça özetleri bozuk.")?,
                v2: Vec::new(),
                sizes: Vec::new(),
            });
        }
        if rec.v2_pieces.len() != rec.piece_count || rec.piece_count == 0 {
            return Err(if rec.info_hash_v2.is_some() {
                "Bu .torrent dosyasında v2 parça katmanları eksik. Magnet bağlantısıyla ekleyin; \
                 eksikler eşlerden alınır."
                    .into()
            } else {
                "Bu torrentin parça özetleri yok.".into()
            });
        }
        let mut v2 = Vec::with_capacity(rec.v2_pieces.len());
        for p in &rec.v2_pieces {
            let h: [u8; 32] = hex::decode(&p.hash)
                .ok()
                .and_then(|v| v.try_into().ok())
                .ok_or("v2 parça özeti bozuk.")?;
            v2.push((h, p.whole_file));
        }
        let pl = rec.piece_length;
        let mut sizes = Vec::with_capacity(v2.len());
        for f in &rec.files {
            let mut left = f.size;
            while left > 0 {
                let n = left.min(pl);
                sizes.push(n as u32);
                left -= n;
            }
        }
        if sizes.len() != v2.len() {
            return Err("v2 parça sayısı dosyalarla uyuşmuyor.".into());
        }
        let total = (sizes.len() as u64).saturating_sub(1) * pl
            + u64::from(sizes.last().copied().unwrap_or(0));
        Ok(Self {
            piece_len: pl,
            total,
            bytes: rec.total_size,
            hashes: Vec::new(),
            v2,
            sizes,
        })
    }
}

/// Dosyaların parça adres alanındaki başlangıçları (saf v2'de parça sınırına hizalı).
/// Dosyaların torrent bayt alanındaki başlangıçları (saf v2'de parça sınırına hizalı).
pub(super) fn file_starts(rec: &TorrentRecord) -> Vec<u64> {
    let aligned = !rec.v2_pieces.is_empty() && rec.piece_length > 0;
    let mut off = 0u64;
    rec.files
        .iter()
        .map(|f| {
            let start = off;
            off += if aligned {
                f.size.div_ceil(rec.piece_length) * rec.piece_length
            } else {
                f.size
            };
            start
        })
        .collect()
}

struct Active {
    blocks: Vec<u8>,
    data: Vec<u8>,
    left: usize,
    /// Blok başına gönderen eş (akıllı engelleme için).
    senders: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Downloading,
    Seeding(Instant),
    Finished,
}

#[derive(Debug, Clone, Default)]
struct PeerView {
    addr: Option<SocketAddr>,
    client: String,
    down_bps: u64,
    up_bps: u64,
    have: usize,
    /// WebSeed görünümü: sunucu adı ve indirilen bayt (hız örneği bakım döngüsünde).
    web: Option<String>,
    web_total: u64,
    web_sample: u64,
    /// `TCP` ya da `uTP` (WebSeed'de boş).
    transport: &'static str,
}

struct State {
    meta: Option<Arc<Meta>>,
    have: Vec<bool>,
    have_count: usize,
    wanted: Vec<bool>,
    /// Parça önceliği (üstüne düşen seçili dosyaların en yükseği); boşsa hepsi eşit.
    prio: Vec<FilePriority>,
    avail: Vec<u32>,
    active: HashMap<u32, Active>,
    verifying: HashSet<u32>,
    sequential: bool,
    /// Akış sunucusunda oynatıcının okuduğu parça: sıralı indirme buradan sürer, sonra baştan.
    focus: Option<usize>,
    rr: u64,
    unchoked: usize,
    peers: HashMap<u64, PeerView>,
    verified_bytes: u64,
    dirty: bool,
    urgent: bool,
    phase: Phase,
    error: Option<String>,
    private: bool,
    complete_pending: bool,
    down_bps: u64,
    up_bps: u64,
    sample: (Instant, u64, u64),
}

enum BlockResult {
    Ignored,
    Stored,
    /// Parça verisi ve blok başına gönderen.
    Complete(Vec<u8>, Vec<u64>),
}

const NO_SENDER: u64 = u64::MAX;
/// Bozuk parçadaki bir blok: (blok sırası, gönderen, blok özeti).
type SuspectBlock = (u32, SocketAddr, [u8; 20]);
/// Doğrulama sonucu: yazıldıysa oluşturulan dosyalar ve blok özetleri.
type Checked = (Option<Vec<usize>>, Vec<[u8; 20]>);
/// Akıllı engelleme için hatırlanan bozuk parça sayısı üst sınırı.
const MAX_SUSPECT_PIECES: usize = 256;

impl State {
    fn new() -> Self {
        Self {
            meta: None,
            have: Vec::new(),
            have_count: 0,
            wanted: Vec::new(),
            prio: Vec::new(),
            avail: Vec::new(),
            active: HashMap::new(),
            verifying: HashSet::new(),
            sequential: false,
            focus: None,
            rr: 0,
            unchoked: 0,
            peers: HashMap::new(),
            verified_bytes: 0,
            dirty: false,
            urgent: false,
            phase: Phase::Downloading,
            error: None,
            private: false,
            complete_pending: false,
            down_bps: 0,
            up_bps: 0,
            sample: (Instant::now(), 0, 0),
        }
    }

    fn install(&mut self, meta: Arc<Meta>, have: Vec<bool>, wanted: Vec<bool>) {
        let n = meta.count();
        self.have = if have.len() == n {
            have
        } else {
            vec![false; n]
        };
        self.have_count = self.have.iter().filter(|h| **h).count();
        self.verified_bytes = self
            .have
            .iter()
            .enumerate()
            .filter(|(_, h)| **h)
            .map(|(i, _)| u64::from(meta.piece_size(i)))
            .sum();
        self.wanted = wanted;
        self.avail = vec![0; n];
        self.active.clear();
        self.verifying.clear();
        self.meta = Some(meta);
    }

    fn max_active(&self) -> usize {
        let pl = self.meta.as_ref().map_or(1, |m| m.piece_len.max(1));
        ((MAX_ACTIVE_BYTES / pl) as usize).max(4)
    }

    fn missing_wanted(&self) -> bool {
        self.wanted.iter().zip(&self.have).any(|(w, h)| *w && !*h)
    }

    fn wants(&self, i: usize) -> bool {
        self.wanted.get(i).copied().unwrap_or(false) && !self.have.get(i).copied().unwrap_or(true)
    }

    fn peer_has_wanted(&self, bits: &[u8]) -> bool {
        (0..self.have.len()).any(|i| self.wants(i) && bitfield_get(bits, i))
    }

    fn block_len(meta: &Meta, piece: usize, block: usize) -> u32 {
        let size = meta.piece_size(piece);
        let begin = block as u32 * BLOCK_LEN;
        (size - begin).min(BLOCK_LEN)
    }

    fn prio_of(&self, i: usize) -> FilePriority {
        self.prio.get(i).copied().unwrap_or_default()
    }

    /// `free` parçalar içindeki en yüksek öncelik. Oynatıcı bir yeri beklerken ya da dosyalar
    /// eşitken `None`: öncelik seçimi etkilemez.
    fn top_prio(&self, free: impl Fn(&Self, usize) -> bool) -> Option<FilePriority> {
        if self.prio.is_empty() || self.focus.is_some() {
            return None;
        }
        (0..self.have.len())
            .filter(|&i| free(self, i))
            .map(|i| self.prio_of(i))
            .max()
    }

    fn choose_new(&mut self, bits: &[u8]) -> Option<u32> {
        let n = self.have.len();
        let free = |s: &Self, i: usize| {
            s.wants(i)
                && bitfield_get(bits, i)
                && !s.active.contains_key(&(i as u32))
                && !s.verifying.contains(&(i as u32))
        };
        // Önce yüksek öncelikli dosyalar; sıralı ve en nadir kuralları aynı öncelik içinde işler.
        let top = self.top_prio(free);
        let ok = |s: &Self, i: usize| free(s, i) && top.is_none_or(|t| s.prio_of(i) == t);
        if self.sequential {
            // Oynatma noktası varsa oradan sona, sonra baştan; yoksa ilk ve son parça önce
            // (kapsayıcı başlıkları), sonra sırayla.
            let found = match self.focus.filter(|f| *f < n) {
                Some(f) => (f..n).chain(0..f).find(|&i| ok(self, i)),
                None => std::iter::once(0)
                    .chain((n > 1).then_some(n - 1))
                    .chain(1..n.saturating_sub(1))
                    .find(|&i| ok(self, i)),
            };
            return found.map(|i| i as u32);
        }
        // En nadir parça; eşitlikte sözde rastgele (aynı parçaya herkes yüklenmesin).
        self.rr = self.rr.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let salt = self.rr;
        let mut best: Option<(u32, u64, usize)> = None;
        for i in 0..n {
            if !ok(self, i) {
                continue;
            }
            let a = self.avail[i];
            let tie = (i as u64).wrapping_mul(0x2545_F491_4F6C_DD1D) ^ salt;
            if best.is_none_or(|(ba, bt, _)| a < ba || (a == ba && tie < bt)) {
                best = Some((a, tie, i));
            }
        }
        best.map(|(_, _, i)| i as u32)
    }

    /// Yarım parçalar: oynatma noktasından sona, sonra baştan.
    fn active_order(&self) -> Vec<u32> {
        let from = self.focus.unwrap_or(0) as u32;
        let mut idxs: Vec<u32> = self.active.keys().copied().collect();
        idxs.sort_unstable_by_key(|&i| (i < from, i));
        idxs
    }

    /// Eşe istenecek blokları seçer.
    fn pick(
        &mut self,
        bits: &[u8],
        n: usize,
        outstanding: &HashMap<(u32, u32), Instant>,
    ) -> Vec<(u32, u32, u32)> {
        let Some(meta) = self.meta.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // 1) Yarım kalmış parçaların boş blokları (bellekte az parça birikir).
        let idxs = self.active_order();
        for idx in &idxs {
            if out.len() >= n {
                return out;
            }
            if !bitfield_get(bits, *idx as usize) {
                continue;
            }
            let a = self.active.get_mut(idx).unwrap();
            for b in 0..a.blocks.len() {
                if out.len() >= n {
                    break;
                }
                if a.blocks[b] == 0 {
                    a.blocks[b] = 1;
                    out.push((
                        *idx,
                        b as u32 * BLOCK_LEN,
                        Self::block_len(&meta, *idx as usize, b),
                    ));
                }
            }
        }
        // 2) Yeni parça.
        while out.len() < n && self.active.len() < self.max_active() {
            let Some(idx) = self.choose_new(bits) else {
                break;
            };
            let size = meta.piece_size(idx as usize) as usize;
            let blocks = size.div_ceil(BLOCK_LEN as usize);
            let mut a = Active {
                blocks: vec![0; blocks],
                data: vec![0; size],
                left: blocks,
                senders: vec![NO_SENDER; blocks],
            };
            for (b, slot) in a.blocks.iter_mut().enumerate() {
                if out.len() >= n {
                    break;
                }
                *slot = 1;
                out.push((
                    idx,
                    b as u32 * BLOCK_LEN,
                    Self::block_len(&meta, idx as usize, b),
                ));
            }
            self.active.insert(idx, a);
        }
        // 3) Bitiş kipi: başlanmamış parça kalmadıysa başkasına istenmiş blokları da iste.
        if out.len() < n && self.choose_any_unstarted().is_none() {
            for idx in &idxs {
                if out.len() >= n {
                    break;
                }
                if !bitfield_get(bits, *idx as usize) {
                    continue;
                }
                let Some(a) = self.active.get_mut(idx) else {
                    continue;
                };
                for b in 0..a.blocks.len() {
                    if out.len() >= n {
                        break;
                    }
                    let begin = b as u32 * BLOCK_LEN;
                    if a.blocks[b] != DONE
                        && a.blocks[b] < 3
                        && !outstanding.contains_key(&(*idx, begin))
                        // Aynı çağrıda ilk adımda seçilmiş olabilir. Henüz eşin
                        // bekleyen isteklerine girmedi, ikinci kez istenmemeli.
                        && !out.iter().any(|&(i, off, _)| i == *idx && off == begin)
                    {
                        a.blocks[b] += 1;
                        out.push((*idx, begin, Self::block_len(&meta, *idx as usize, b)));
                    }
                }
            }
        }
        out
    }

    /// WebSeed için: ilk boştaki parçadan başlayarak ardışık parçalar (tek HTTP isteğinde
    /// `max_bytes`a kadar; gidiş-dönüş başına daha çok veri).
    fn pick_run(&mut self, max_bytes: u64) -> Vec<(u32, u32, u32)> {
        let Some(meta) = self.meta.clone() else {
            return Vec::new();
        };
        let n = self.have.len();
        let free = |s: &Self, i: usize| {
            s.wants(i) && !s.active.contains_key(&(i as u32)) && !s.verifying.contains(&(i as u32))
        };
        let top = self.top_prio(free);
        let free = |s: &Self, i: usize| free(s, i) && top.is_none_or(|t| s.prio_of(i) == t);
        let from = self.focus.filter(|f| *f < n).unwrap_or(0);
        let Some(mut i) = (from..n).chain(0..from).find(|&i| free(self, i)) else {
            return Vec::new();
        };
        let max_bytes = if self.sequential {
            max_bytes.min(WEBSEED_STREAM_RUN)
        } else {
            max_bytes
        };
        let mut out = Vec::new();
        let mut bytes = 0u64;
        while i < n && free(self, i) && self.active.len() < self.max_active() {
            let size = meta.piece_size(i) as usize;
            if bytes > 0 && bytes + size as u64 > max_bytes {
                break;
            }
            let blocks = size.div_ceil(BLOCK_LEN as usize);
            for b in 0..blocks {
                out.push((i as u32, b as u32 * BLOCK_LEN, Self::block_len(&meta, i, b)));
            }
            self.active.insert(
                i as u32,
                Active {
                    blocks: vec![1; blocks],
                    data: vec![0; size],
                    left: blocks,
                    senders: vec![NO_SENDER; blocks],
                },
            );
            bytes += size as u64;
            i += 1;
        }
        out
    }

    /// WebSeed'in sıradaki işi. Önce ardışık yeni parçalar, kalmadıysa bırakılmış bloklar
    /// (en çok `free_blocks`). Oynatıcı izlerken tersi: takılan bir sunucunun bıraktığı parça
    /// sona kalırsa film orada durur.
    fn pick_web(&mut self, max_run: u64, free_blocks: usize) -> Vec<(u32, u32, u32)> {
        if self.sequential {
            let left = self.pick_free(free_blocks);
            if !left.is_empty() {
                return left;
            }
        }
        let run = self.pick_run(max_run);
        if run.is_empty() {
            self.pick_free(free_blocks)
        } else {
            run
        }
    }

    /// Yarım parçalarda kimsenin istemediği bloklar (bitiş kipi kopyası yok).
    fn pick_free(&mut self, n: usize) -> Vec<(u32, u32, u32)> {
        let Some(meta) = self.meta.clone() else {
            return Vec::new();
        };
        let idxs = self.active_order();
        let mut out = Vec::new();
        for idx in idxs {
            let a = self.active.get_mut(&idx).unwrap();
            for (b, slot) in a.blocks.iter_mut().enumerate() {
                if out.len() >= n {
                    return out;
                }
                if *slot == 0 {
                    *slot = 1;
                    out.push((
                        idx,
                        b as u32 * BLOCK_LEN,
                        Self::block_len(&meta, idx as usize, b),
                    ));
                }
            }
        }
        out
    }

    fn choose_any_unstarted(&self) -> Option<usize> {
        (0..self.have.len()).find(|&i| {
            self.wants(i)
                && !self.active.contains_key(&(i as u32))
                && !self.verifying.contains(&(i as u32))
        })
    }

    fn release(&mut self, idx: u32, begin: u32) {
        if let Some(a) = self.active.get_mut(&idx) {
            let b = (begin / BLOCK_LEN) as usize;
            if let Some(s) = a.blocks.get_mut(b)
                && *s != DONE
                && *s > 0
            {
                *s -= 1;
            }
        }
    }

    fn on_block(&mut self, idx: u32, begin: u32, data: &[u8], peer: u64) -> BlockResult {
        let Some(meta) = self.meta.clone() else {
            return BlockResult::Ignored;
        };
        let Some(a) = self.active.get_mut(&idx) else {
            return BlockResult::Ignored;
        };
        if !begin.is_multiple_of(BLOCK_LEN) {
            return BlockResult::Ignored;
        }
        let b = (begin / BLOCK_LEN) as usize;
        if b >= a.blocks.len() || a.blocks[b] == DONE {
            return BlockResult::Ignored;
        }
        if data.len() != Self::block_len(&meta, idx as usize, b) as usize {
            return BlockResult::Ignored;
        }
        let start = begin as usize;
        a.data[start..start + data.len()].copy_from_slice(data);
        a.blocks[b] = DONE;
        a.left -= 1;
        a.senders[b] = peer;
        if a.left > 0 {
            return BlockResult::Stored;
        }
        let a = self.active.remove(&idx).unwrap();
        self.verifying.insert(idx);
        BlockResult::Complete(a.data, a.senders)
    }

    fn on_verified(&mut self, idx: u32, ok: bool) {
        self.verifying.remove(&idx);
        if ok && !self.have[idx as usize] {
            self.have[idx as usize] = true;
            self.have_count += 1;
            if let Some(m) = &self.meta {
                self.verified_bytes += u64::from(m.piece_size(idx as usize));
            }
            self.dirty = true;
        }
    }

    fn add_avail(&mut self, bits: &[u8], delta: i32) {
        for i in 0..self.avail.len() {
            if bitfield_get(bits, i) {
                self.avail[i] = self.avail[i].saturating_add_signed(delta);
            }
        }
    }
}

// ============================================================================
// Disk: seçili dosyalara parça yazma ve gönderim için okuma
// ============================================================================

#[derive(Debug, Clone)]
struct Span {
    index: usize,
    offset: u64,
    len: u64,
    path: PathBuf,
    selected: bool,
    prio: FilePriority,
    owned: bool,
    /// BEP 47 dolgu: okunurken sıfır, hiç yazılmaz.
    pad: bool,
}

struct Files {
    spans: Vec<Span>,
    handles: HashMap<usize, (u64, File)>,
    tick: u64,
    cap: usize,
    use_existing: bool,
}

impl Files {
    fn new(spans: Vec<Span>, cap: usize, use_existing: bool) -> Self {
        Self {
            spans,
            handles: HashMap::new(),
            tick: 0,
            cap: cap.max(4),
            use_existing,
        }
    }

    fn handle(&mut self, si: usize, write: bool) -> io::Result<(&mut File, bool)> {
        self.tick += 1;
        let t = self.tick;
        let mut created = false;
        if !self.handles.contains_key(&si) {
            if self.handles.len() >= self.cap
                && let Some(old) = self
                    .handles
                    .iter()
                    .min_by_key(|(_, (ts, _))| *ts)
                    .map(|(k, _)| *k)
            {
                self.handles.remove(&old);
            }
            let span = &self.spans[si];
            let exists = span.path.exists();
            let f = if write {
                if exists && !span.owned && !self.use_existing {
                    return Err(io::Error::other(format!(
                        "{} Akış'a ait değil; üzerine yazılmadı",
                        span.path.display()
                    )));
                }
                if let Some(parent) = span.path.parent() {
                    fs::create_dir_all(parent)?;
                }
                created = !exists;
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&span.path)?
            } else {
                File::open(&span.path)?
            };
            self.handles.insert(si, (t, f));
        }
        let e = self.handles.get_mut(&si).unwrap();
        e.0 = t;
        Ok((&mut e.1, created))
    }

    /// Doğrulanmış parçayı seçili dosyalara yazar; yeni oluşturulan dosyaların sırasını döndürür.
    fn write(&mut self, offset: u64, data: &[u8]) -> io::Result<Vec<usize>> {
        let end = offset + data.len() as u64;
        let mut created = Vec::new();
        for si in 0..self.spans.len() {
            let (s_off, s_len, sel) = (
                self.spans[si].offset,
                self.spans[si].len,
                self.spans[si].selected,
            );
            let s_end = s_off + s_len;
            if !sel || s_len == 0 || s_end <= offset || s_off >= end {
                continue;
            }
            let a = offset.max(s_off);
            let b = end.min(s_end);
            let (f, new) = self.handle(si, true)?;
            f.seek(SeekFrom::Start(a - s_off))?;
            f.write_all(&data[(a - offset) as usize..(b - offset) as usize])?;
            if new {
                self.spans[si].owned = true;
                created.push(self.spans[si].index);
            }
        }
        Ok(created)
    }

    fn read(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = offset + buf.len() as u64;
        let mut filled = 0u64;
        for si in 0..self.spans.len() {
            let (s_off, s_len, sel) = (
                self.spans[si].offset,
                self.spans[si].len,
                self.spans[si].selected,
            );
            let s_end = s_off + s_len;
            if s_len == 0 || s_end <= offset || s_off >= end {
                continue;
            }
            let a = offset.max(s_off);
            let b = end.min(s_end);
            if self.spans[si].pad {
                buf[(a - offset) as usize..(b - offset) as usize].fill(0);
                filled += b - a;
                continue;
            }
            if !sel {
                return Err(io::Error::other("seçilmemiş dosya"));
            }
            // Yazma tutacağı da okuyabilir; yoksa salt okunur aç.
            let (f, _) = match self.handles.contains_key(&si) {
                true => self.handle(si, true)?,
                false => self.handle(si, false)?,
            };
            f.seek(SeekFrom::Start(a - s_off))?;
            f.read_exact(&mut buf[(a - offset) as usize..(b - offset) as usize])?;
            filled += b - a;
        }
        if filled == buf.len() as u64 {
            Ok(())
        } else {
            Err(io::Error::other("parça diskte eksik"))
        }
    }

    fn flush(&mut self) {
        for (_, f) in self.handles.values_mut() {
            let _ = f.flush();
        }
    }
}

fn spans_from(rec: &TorrentRecord) -> Vec<Span> {
    rec.files
        .iter()
        .zip(file_starts(rec))
        .map(|(f, offset)| Span {
            index: f.index,
            offset,
            len: f.size,
            path: rec.file_disk_path(f),
            selected: f.selected,
            prio: f.priority,
            owned: f.owned_by_akis,
            pad: f.pad,
        })
        .collect()
}

/// Parça öncelikleri; seçili dosyaların hepsi aynıysa boş (seçici ek iş yapmaz).
fn prio_from(meta: &Meta, spans: &[Span]) -> Vec<FilePriority> {
    let mut sel = spans.iter().filter(|s| s.selected && s.len > 0);
    let Some(first) = sel.next().map(|s| s.prio) else {
        return Vec::new();
    };
    if sel.all(|s| s.prio == first) {
        return Vec::new();
    }
    let mut out = vec![FilePriority::Low; meta.count()];
    for s in spans.iter().filter(|s| s.selected && s.len > 0) {
        let a = (s.offset / meta.piece_len) as usize;
        let b = ((s.offset + s.len - 1) / meta.piece_len) as usize;
        for p in out.iter_mut().take(b + 1).skip(a) {
            *p = (*p).max(s.prio);
        }
    }
    out
}

fn wanted_from(meta: &Meta, spans: &[Span]) -> Vec<bool> {
    (0..meta.count())
        .map(|i| {
            let a = i as u64 * meta.piece_len;
            let b = a + u64::from(meta.piece_size(i));
            spans
                .iter()
                .any(|s| s.selected && s.len > 0 && s.offset < b && s.offset + s.len > a)
        })
        .collect()
}

// ============================================================================
// Eş defteri
// ============================================================================

#[derive(Debug, Clone)]
struct Known {
    fails: u32,
    next_try: Instant,
    banned: bool,
    strikes: u32,
}

#[derive(Default)]
struct PeerBook {
    queue: VecDeque<SocketAddr>,
    known: HashMap<SocketAddr, Known>,
    connected: HashSet<SocketAddr>,
    connecting: usize,
    tasks: HashMap<u64, AbortHandle>,
    next_key: u64,
}

impl PeerBook {
    fn add(&mut self, a: SocketAddr) -> bool {
        if self.known.contains_key(&a) {
            return false;
        }
        if self.known.len() >= MAX_KNOWN_PEERS {
            return false;
        }
        self.known.insert(
            a,
            Known {
                fails: 0,
                next_try: Instant::now(),
                banned: false,
                strikes: 0,
            },
        );
        self.queue.push_back(a);
        true
    }

    fn take(&mut self, n: usize) -> Vec<SocketAddr> {
        let now = Instant::now();
        let mut out = Vec::new();
        let mut rest = VecDeque::new();
        while let Some(a) = self.queue.pop_front() {
            let Some(k) = self.known.get(&a) else {
                continue;
            };
            if k.banned || self.connected.contains(&a) {
                continue;
            }
            if out.len() < n && k.next_try <= now {
                out.push(a);
            } else {
                rest.push_back(a);
            }
        }
        self.queue = rest;
        out
    }

    fn failed(&mut self, a: SocketAddr) {
        if let Some(k) = self.known.get_mut(&a) {
            k.fails += 1;
            if k.fails >= 5 {
                k.banned = true;
                return;
            }
            k.next_try = Instant::now() + Duration::from_secs(30 << k.fails.min(5));
            self.queue.push_back(a);
        }
    }

    fn closed(&mut self, a: SocketAddr) {
        self.connected.remove(&a);
        if let Some(k) = self.known.get_mut(&a)
            && !k.banned
        {
            k.next_try = Instant::now() + Duration::from_secs(60);
            self.queue.push_back(a);
        }
    }

    fn ban(&mut self, a: SocketAddr) {
        self.known
            .entry(a)
            .or_insert(Known {
                fails: 0,
                next_try: Instant::now(),
                banned: true,
                strikes: 0,
            })
            .banned = true;
    }

    fn is_banned(&self, a: &SocketAddr) -> bool {
        self.known.get(a).is_some_and(|k| k.banned)
    }
}

// ============================================================================
// Tracker yuvaları
// ============================================================================

struct TrackerSlot {
    view: TorrentTracker,
    next_at: Instant,
    retry_low: Option<Instant>,
    fails: u32,
    in_flight: bool,
    started_sent: bool,
    /// Yeniden duyuru istendi: istek yoldayken gelirse yanıttan sonra hemen yeniden duyurulur.
    force: bool,
}

/// Magnet üst verisi toplama (BEP 9).
struct MetaFetch {
    size: usize,
    pieces: Vec<Option<Vec<u8>>>,
    asked: HashMap<usize, Instant>,
}

// ============================================================================
// Oturum (torrent başına)
// ============================================================================

pub(super) struct Session {
    id: u64,
    info_hash: [u8; 20],
    peer_id: [u8; 20],
    stop: AtomicBool,
    stop_notify: Notify,
    peers_ready: Notify,
    download_complete: Notify,
    st: Mutex<State>,
    files: Mutex<Files>,
    book: Mutex<PeerBook>,
    /// Birden çok eşten gelip doğrulanamayan parçaların blokları: (blok, eş, blok özeti).
    /// Parça sonra doğrulanınca farklı veri göndermiş eş engellenir (dürüst eş cezalanmaz).
    suspect: Mutex<HashMap<u32, Vec<SuspectBlock>>>,
    fetch: Mutex<Option<MetaFetch>>,
    /// Magnet `btmh`: üst verinin SHA-256 özeti (BEP 52).
    hash_v2: Option<Hash>,
    /// v2 ağındayız: eşler torrenti SHA-256'nın ilk 20 baytıyla tanır.
    v2_swarm: bool,
    /// Üst veri geldi, parça katmanları eşlerden toplanıyor.
    layers: Mutex<Option<LayerFetch>>,
    /// Paylaşılan v2 dosyalarının özet ağaçları (ilk istekte kurulur).
    trees: OnceLock<HashMap<Hash, LayerTree>>,
    info_bytes: RwLock<Option<Arc<Vec<u8>>>>,
    have_tx: broadcast::Sender<u32>,
    trackers: Mutex<Vec<TrackerSlot>>,
    down_total: AtomicU64,
    up_total: AtomicU64,
    cfg: RwLock<TorrentSettings>,
    hooks: BtHooks,
    net: Network,
    proxied: bool,
    port: u16,
    /// Giden uTP bağlantıları (kapalıysa, proxy varsa ya da bağlanamadıysa yok).
    utp: Option<UtpSocket>,
    upload: TokenBucket,
    download: TokenBucket,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    base_uploaded: u64,
    base_seeding: u64,
    blocklist: IpBlocklist,
    key: u32,
    /// Kalıcı hata veren WebSeed'ler (anahtar); bu oturumda yeniden denenmez.
    web_off: Mutex<HashSet<u64>>,
    ext_port: Arc<AtomicU16>,
}

impl Session {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Duyurulan port: yönlendirici başka dış port verdiyse o, yoksa dinleme portu.
    fn public_port(&self) -> u16 {
        match self.ext_port.load(Ordering::Relaxed) {
            0 => self.port,
            p => p,
        }
    }

    fn meta(&self) -> Option<Arc<Meta>> {
        self.st.lock().unwrap().meta.clone()
    }

    fn allowed(&self, a: &SocketAddr) -> bool {
        if a.port() == 0 {
            return false;
        }
        if self.hooks.allow_loopback && a.ip().is_loopback() {
            return !self.blocklist.is_blocked(a.ip());
        }
        let local = self.cfg.read().unwrap().local_peer_discovery;
        is_allowed_peer(a.ip(), &self.blocklist, local)
    }

    fn add_peers(&self, addrs: impl IntoIterator<Item = SocketAddr>) -> usize {
        let mut book = self.book.lock().unwrap();
        let mut n = 0;
        for a in addrs {
            if self.allowed(&a) && book.add(a) {
                n += 1;
            }
        }
        if n > 0 {
            self.peers_ready.notify_one();
        }
        n
    }

    fn fail(&self, msg: String) {
        let mut st = self.st.lock().unwrap();
        if st.error.is_none() {
            log::warn!("torrent #{}: {msg}", self.id);
            st.error = Some(msg);
            st.urgent = true;
        }
    }

    fn overlay(&self, rec: &mut TorrentRecord) {
        let st = self.st.lock().unwrap();
        if st.meta.is_some() && rec.pieces_have.len() == st.have.len() {
            rec.pieces_have = st.have.clone();
            rec.downloaded_bytes = st.verified_bytes;
        }
        rec.uploaded_bytes = self.base_uploaded + self.up_total.load(Ordering::Relaxed);
        rec.down_bps = st.down_bps;
        rec.up_bps = st.up_bps;
        rec.peers = peer_list(&st);
        drop(st);
        rec.trackers = self
            .trackers
            .lock()
            .unwrap()
            .iter()
            .map(|t| t.view.clone())
            .collect();
    }

    /// Eşin istediği parça katmanı özetleri (yalnızca saf v2'de; yoksa `None`).
    fn answer_hashes(&self, r: &HashReq) -> Option<Vec<Hash>> {
        let meta = self.meta().filter(|m| m.is_v2())?;
        let trees = self.trees.get_or_init(|| {
            let files = self.files.lock().unwrap();
            files
                .spans
                .iter()
                .filter(|f| f.len > meta.piece_len)
                .filter_map(|f| {
                    let a = (f.offset / meta.piece_len) as usize;
                    let b = a + f.len.div_ceil(meta.piece_len) as usize;
                    let layer: Vec<Hash> = meta.v2.get(a..b)?.iter().map(|p| p.0).collect();
                    let t = LayerTree::new(&layer, meta.piece_len);
                    Some((t.root(), t))
                })
                .collect()
        });
        trees.get(&r.root)?.answer(r)
    }

    fn piece_bits(&self) -> Option<Vec<u8>> {
        let st = self.st.lock().unwrap();
        (st.meta.is_some() && st.have_count > 0).then(|| bitfield_from_bools(&st.have))
    }
}

fn peer_list(st: &State) -> Vec<TorrentPeer> {
    let n = st.have.len().max(1);
    let mut v: Vec<TorrentPeer> = st
        .peers
        .values()
        .filter_map(|p| {
            if let Some(host) = &p.web {
                return Some(TorrentPeer {
                    ip: host.clone(),
                    port: 0,
                    client: p.client.clone(),
                    down_bps: p.down_bps,
                    up_bps: 0,
                    progress: 1.0,
                    transport: "HTTP".into(),
                });
            }
            let a = p.addr?;
            Some(TorrentPeer {
                ip: a.ip().to_string(),
                port: a.port(),
                client: if p.client.is_empty() {
                    "—".into()
                } else {
                    p.client.clone()
                },
                down_bps: p.down_bps,
                up_bps: p.up_bps,
                progress: (p.have as f32 / n as f32).min(1.0),
                transport: p.transport.into(),
            })
        })
        .collect();
    v.sort_by(|a, b| b.down_bps.cmp(&a.down_bps).then(b.up_bps.cmp(&a.up_bps)));
    v.truncate(100);
    v
}

fn random_bytes<const N: usize>() -> [u8; N] {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut b = [0u8; N];
    let _ = SystemRandom::new().fill(&mut b);
    b
}

fn new_peer_id() -> [u8; 20] {
    let mut id = [0u8; 20];
    id[..8].copy_from_slice(b"-AK0001-");
    const ALNUM: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    for (i, r) in random_bytes::<12>().iter().enumerate() {
        id[8 + i] = ALNUM[*r as usize % ALNUM.len()];
    }
    id
}

fn hash_from_hex(h: &str) -> Option<[u8; 20]> {
    let v = hex::decode(h).ok()?;
    v.try_into().ok()
}

/// Eşlere bağlanırken kullanılacak ağ: torrent SOCKS5 ayarı, yoksa genel SOCKS proxy, yoksa doğrudan.
/// Torrent trafiğinin çıkacağı bağdaştırıcı: torrent ayarı, yoksa genel ağ ayarı.
fn torrent_iface(net: &Network, cfg: &TorrentSettings) -> Option<String> {
    cfg.bind_interface
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| net.config().interface.clone())
}

fn peer_network(net: &Network, cfg: &TorrentSettings) -> (Network, bool) {
    let (n, proxied) = peer_network_proxy(net, cfg);
    (n.with_interface(torrent_iface(net, cfg)), proxied)
}

fn peer_network_proxy(net: &Network, cfg: &TorrentSettings) -> (Network, bool) {
    if let Some(p) = cfg
        .socks5_proxy
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let url = if p.contains("://") {
            p.to_string()
        } else {
            format!("socks5://{p}")
        };
        return (net.with_proxy(Proxy::Manual { url }), true);
    }
    if let Proxy::Manual { url } = &net.config().proxy
        && url.to_ascii_lowercase().starts_with("socks")
    {
        return (net.clone(), true);
    }
    (net.with_proxy(Proxy::None), false)
}

// ============================================================================
// Motor: Manager tarafı
// ============================================================================

impl Manager {
    /// Testlerde yerel adreslerle çalışmak için.
    #[doc(hidden)]
    pub fn set_bt_hooks(&self, hooks: BtHooks) {
        *self.bt.hooks.write().unwrap() = hooks;
    }

    /// Gelen bağlantıları dinlediği adres (motor çalışıyorsa).
    /// Yönlendiricide port açma (NAT-PMP / PCP) durumu.
    pub fn torrent_port_mapping(&self) -> PortMapStatus {
        self.bt.port_mapping()
    }

    pub fn torrent_listen_addr(&self) -> Option<SocketAddr> {
        self.bt.listen_addr()
    }

    /// uTP'nin (ve onu paylaşan DHT'nin) dinlediği UDP adresi.
    pub fn torrent_utp_addr(&self) -> Option<SocketAddr> {
        self.bt
            .utp
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(u, _)| u.local_addr().ok())
    }

    /// Akış sunucusu (#31): oynatıcının okuduğu parçadan başlayarak sıralı indirir. Torrent
    /// çalışmıyorsa etkisizdir.
    pub fn set_torrent_stream_focus(&self, id: u64, piece: usize) {
        if let Some(s) = self.bt.session(id) {
            let mut st = s.st.lock().unwrap();
            st.sequential = true;
            st.focus = Some(piece);
        }
    }

    /// Parça doğrulanıp diske yazıldı mı? Çalışmayan torrentte kayıttaki haritaya bakılır;
    /// torrent ya da parça yoksa `None`.
    pub fn torrent_piece_ready(&self, id: u64, piece: usize) -> Option<bool> {
        if let Some(s) = self.bt.session(id) {
            let st = s.st.lock().unwrap();
            if st.meta.is_some() {
                return st.have.get(piece).copied();
            }
        }
        self.stored_torrents()
            .into_iter()
            .find(|t| t.id == id)
            .and_then(|t| t.pieces_have.get(piece).copied())
    }

    /// Eşi elle ekler (ör. "Eş ekle"); yerel / engelli adresler reddedilir.
    pub fn add_torrent_peer(&self, id: u64, addr: SocketAddr) -> Result<(), super::ManagerError> {
        let Some(s) = self.bt.session(id) else {
            return Err(super::ManagerError::Refused(
                "Torrent şu an çalışmıyor; önce başlatın.".into(),
            ));
        };
        if s.add_peers([addr]) == 0 && !s.book.lock().unwrap().known.contains_key(&addr) {
            return Err(super::ManagerError::Refused(
                "Bu eş adresine izin verilmiyor (yerel ağ ya da engel listesi).".into(),
            ));
        }
        Ok(())
    }

    /// Torrent motorunu başlatır: her saniye kayıtlara bakar, çalışması gerekenleri başlatır,
    /// duraklatılanları durdurur. Veritabanının sahibi değilsek (başka Akış süreci) çalışmaz.
    pub fn run_torrent_engine(self: &Arc<Self>) {
        if !self.is_owner() || self.bt.running.swap(true, Ordering::SeqCst) {
            return;
        }
        self.drop_public_trackers_from_private();
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                me.bt_tick().await;
                tokio::select! {
                    _ = me.bt.changed.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
        });
    }

    /// Çalışan torrentte tüm tracker'lara hemen duyuru ister.
    pub(super) fn bt_force_announce(&self, id: u64) -> bool {
        let Some(s) = self.bt.session(id) else {
            return false;
        };
        for t in s.trackers.lock().unwrap().iter_mut() {
            t.next_at = Instant::now();
            t.force = true;
        }
        true
    }

    /// Çalışmayan torrent için tek seferlik duyuru; tracker durumu ve eşler kayda yazılır.
    pub(super) async fn bt_announce_once(&self, id: u64) -> Result<(), super::ManagerError> {
        let rec = self
            .stored_torrents()
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| super::ManagerError::Refused("Torrent bulunamadı.".into()))?;
        let info_hash = hash_from_hex(&rec.info_hash)
            .ok_or_else(|| super::ManagerError::Refused("Geçersiz info hash.".into()))?;
        let cfg = self.torrent_settings();
        let hooks = self.bt.hooks();
        let (peer_net, proxied) = peer_network(&self.network(), &cfg);
        let blocklist = load_blocklist(&cfg);
        let req = AnnounceRequest {
            info_hash,
            peer_id: new_peer_id(),
            port: cfg.listen_port,
            uploaded: rec.uploaded_bytes,
            downloaded: rec.downloaded_bytes,
            left: rec.total_size.saturating_sub(rec.downloaded_bytes).max(1),
            event: AnnounceEvent::None,
            numwant: 50,
            key: u32::from_be_bytes(random_bytes::<4>()),
        };
        // Proxy varsa tracker'a da yalnızca proxy'den gidilir.
        let net = if proxied { peer_net } else { self.network() };
        let jobs = rec.trackers.iter().map(|t| {
            let (net, req, hooks, url) = (net.clone(), req.clone(), hooks.clone(), t.url.clone());
            async move { announce_one(&net, &hooks, proxied, &url, &req).await }
        });
        let results = futures_util::future::join_all(jobs).await;
        let allow = |a: &SocketAddr| {
            a.port() != 0
                && if hooks.allow_loopback && a.ip().is_loopback() {
                    true
                } else {
                    is_allowed_peer(a.ip(), &blocklist, cfg.local_peer_discovery)
                }
        };
        self.update_torrent(id, |r| {
            for (t, res) in r.trackers.iter_mut().zip(results) {
                match res {
                    Ok(resp) => {
                        t.status = "Çalışıyor".into();
                        t.seeders = resp.seeders;
                        t.leechers = resp.leechers;
                        t.last_error = resp.warning.clone();
                        let good: Vec<SocketAddr> =
                            resp.peers.iter().copied().filter(|a| allow(a)).collect();
                        t.peers = good.len();
                        for a in good {
                            let ip = a.ip().to_string();
                            if r.peers.len() < 200
                                && !r.peers.iter().any(|p| p.ip == ip && p.port == a.port())
                            {
                                r.peers.push(TorrentPeer {
                                    ip,
                                    port: a.port(),
                                    client: "—".into(),
                                    down_bps: 0,
                                    up_bps: 0,
                                    progress: 0.0,
                                    transport: String::new(),
                                });
                            }
                        }
                    }
                    Err(e) => {
                        t.status = "Hata".into();
                        t.last_error = Some(e);
                    }
                }
            }
        });
        Ok(())
    }

    /// Bir torrent oturumunu hemen durdurur (duraklatma, silme, yeniden denetleme öncesi).
    pub(super) fn bt_stop_session(&self, id: u64) {
        let s = self.bt.sessions.lock().unwrap().remove(&id);
        if let Some(s) = s {
            self.stop_session(&s);
        }
    }

    /// Bir tur: kayıtlarla çalışan oturumları eşitler.
    pub async fn bt_tick(self: &Arc<Self>) {
        let list = self.stored_torrents();
        let cfg = self.torrent_settings();
        let want: HashMap<u64, &TorrentRecord> = list
            .iter()
            .filter(|r| matches!(r.state, TorrentState::Downloading | TorrentState::Seeding))
            .map(|r| (r.id, r))
            .collect();
        let stale: Vec<Arc<Session>> = {
            let mut ss = self.bt.sessions.lock().unwrap();
            let ids: Vec<u64> = ss
                .keys()
                .copied()
                .filter(|id| !want.contains_key(id))
                .collect();
            ids.into_iter().filter_map(|id| ss.remove(&id)).collect()
        };
        for s in stale {
            self.stop_session(&s);
        }
        // Bağdaştırıcı değişti: bütün soketler ve oturumlar yenisiyle yeniden kurulur.
        let iface = torrent_iface(&self.network(), &cfg);
        if *self.bt.iface.lock().unwrap() != iface {
            let all: Vec<Arc<Session>> = self
                .bt
                .sessions
                .lock()
                .unwrap()
                .drain()
                .map(|(_, s)| s)
                .collect();
            for s in all {
                self.stop_session(&s);
            }
            self.bt_shutdown_network().await;
            *self.bt.iface.lock().unwrap() = iface;
        }
        let throttle = self.throttle_config();
        let down_bps = if throttle.enabled {
            throttle.global_bps
        } else {
            0
        };
        let up_bps = cfg.global_upload_limit_kib.map_or(0, |k| k * 1024);
        for s in self.bt.sessions.lock().unwrap().values() {
            *s.cfg.write().unwrap() = cfg.clone();
            s.upload.set_rate_bps(up_bps);
            s.download.set_rate_bps(down_bps);
        }
        let mut started_any = false;
        for (id, rec) in &want {
            if self.bt.session(*id).is_some() {
                continue;
            }
            match self.start_session(rec, &cfg, down_bps, up_bps).await {
                Ok(()) => started_any = true,
                Err(e) => {
                    let msg = e.clone();
                    self.update_torrent(*id, |r| {
                        r.state = TorrentState::Error;
                        r.error = Some(msg);
                    });
                }
            }
        }
        // Yerel eş keşfi: açıkken (proxy yokken) tek döngü bütün torrentlere hizmet eder.
        let lpd_wanted = cfg.local_peer_discovery && !peer_network(&self.network(), &cfg).1;
        {
            let mut g = self.bt.lpd.lock().unwrap();
            match (lpd_wanted, g.as_ref()) {
                (true, None) if !self.bt.sessions.lock().unwrap().is_empty() => {
                    *g = Some(tokio::spawn(lpd_loop(self.clone())).abort_handle());
                }
                (false, Some(h)) => {
                    h.abort();
                    *g = None;
                }
                _ => {}
            }
        }
        let active = !self.bt.sessions.lock().unwrap().is_empty();
        if active || started_any {
            *self.bt.idle_since.lock().unwrap() = None;
        } else {
            let since = *self
                .bt
                .idle_since
                .lock()
                .unwrap()
                .get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(IDLE_SHUTDOWN_SECS) {
                self.bt_shutdown_network().await;
            }
        }
        self.bt_nat_sync(&cfg).await;
    }

    /// Port açma görevini ayara ve dinleyiciye göre başlatır, yeniden başlatır ya da durdurur.
    async fn bt_nat_sync(self: &Arc<Self>, cfg: &TorrentSettings) {
        let listen = self.bt.listen_addr();
        let proxied = peer_network(&self.network(), cfg).1;
        let want = cfg.upnp_enabled && cfg.incoming_enabled && !proxied && listen.is_some();
        let port = listen.map_or(0, |a| a.port());
        let (cur, running) = {
            let n = self.bt.nat.lock().unwrap();
            (n.port, n.task.is_some())
        };
        if want == running && (!want || cur == port) {
            return;
        }
        self.bt_nat_stop().await;
        if !want {
            return;
        }
        let (gw, ssdp) = {
            let h = self.bt.hooks();
            (h.nat_gateway, h.ssdp_target)
        };
        let (nat, ext) = (self.bt.nat.clone(), self.bt.ext_port.clone());
        let h = tokio::spawn(nat_loop(nat, ext, gw, ssdp, port));
        let mut n = self.bt.nat.lock().unwrap();
        n.port = port;
        n.task = Some(h.abort_handle());
        n.status = PortMapStatus {
            enabled: true,
            internal_port: port,
            ..Default::default()
        };
    }

    /// Port açmayı durdurur ve yönlendiricideki eşlemeleri siler.
    async fn bt_nat_stop(&self) {
        let maps = {
            let mut n = self.bt.nat.lock().unwrap();
            if let Some(h) = n.task.take() {
                h.abort();
            }
            n.port = 0;
            n.status = PortMapStatus::default();
            std::mem::take(&mut n.mappings)
        };
        self.bt.ext_port.store(0, Ordering::Relaxed);
        for m in &maps {
            unmap_port(m).await;
        }
    }

    async fn bt_shutdown_network(&self) {
        self.bt_nat_stop().await;
        if let Some((_, h)) = self.bt.listener.lock().unwrap().take() {
            h.abort();
        }
        if let Some(h) = self.bt.lpd.lock().unwrap().take() {
            h.abort();
        }
        if let Some(d) = self.bt.dht.lock().await.take() {
            let nodes: Vec<String> = d.good_nodes().iter().map(ToString::to_string).collect();
            if !nodes.is_empty() {
                let _ = self.store.set_setting(DHT_NODES_KEY, &nodes);
            }
            d.shutdown();
        }
        if let Some((_, h)) = self.bt.utp.lock().unwrap().take()
            && let Some(h) = h
        {
            h.abort();
        }
    }

    /// uTP soketini dinleme portunun UDP'sine bağlar (olmazsa rastgele portta yalnızca giden).
    /// `incoming` ise gelen uTP bağlantıları TCP'dekiyle aynı denetimlerden geçerek kabul edilir.
    async fn ensure_utp(self: &Arc<Self>, port: u16, incoming: bool) -> Option<UtpSocket> {
        if let Some((u, _)) = self.bt.utp.lock().unwrap().as_ref() {
            return Some(u.clone());
        }
        let hooks = self.bt.hooks();
        let ip = hooks
            .listen
            .map_or(std::net::IpAddr::from([0, 0, 0, 0]), |a| a.ip());
        let iface = self.bt.iface.lock().unwrap().clone();
        let iface = iface.as_deref();
        let sock = match UtpSocket::bind_on(SocketAddr::new(ip, port), iface).await {
            Ok(u) => u,
            Err(_) => UtpSocket::bind_on(SocketAddr::new(ip, 0), iface)
                .await
                .ok()?,
        };
        let accept = incoming.then(|| {
            let mut rx = sock.listen();
            let me = self.clone();
            tokio::spawn(async move {
                while let Some((stream, peer)) = rx.recv().await {
                    let me = me.clone();
                    tokio::spawn(async move { me.bt_incoming(Box::new(stream), peer, UTP).await });
                }
            })
            .abort_handle()
        });
        let mut g = self.bt.utp.lock().unwrap();
        if let Some((u, _)) = g.as_ref() {
            // Aynı anda başka oturum bağladı: onunkini kullan.
            if let Some(h) = accept {
                h.abort();
            }
            return Some(u.clone());
        }
        *g = Some((sock.clone(), accept));
        Some(sock)
    }

    fn ensure_listener(self: &Arc<Self>, cfg: &TorrentSettings) -> Option<SocketAddr> {
        if let Some((a, _)) = self.bt.listener.lock().unwrap().as_ref() {
            return Some(*a);
        }
        let hooks = self.bt.hooks();
        if hooks.tcp_disabled {
            return hooks.listen;
        }
        let candidates: Vec<SocketAddr> = match hooks.listen {
            Some(a) => vec![a],
            None => {
                let p = cfg.listen_port;
                (0..10u16)
                    .map(|i| SocketAddr::from(([0, 0, 0, 0], p.saturating_add(i))))
                    .chain(std::iter::once(SocketAddr::from(([0, 0, 0, 0], 0))))
                    .collect()
            }
        };
        // Bağdaştırıcı verilip bağlanamazsa dinlenmez (başka bağdaştırıcıdan kabul edilmez).
        let iface = self.bt.iface.lock().unwrap().clone();
        let l = candidates.iter().find_map(|a| {
            let sock = if a.is_ipv4() {
                TcpSocket::new_v4()
            } else {
                TcpSocket::new_v6()
            }
            .ok()?;
            #[cfg(not(windows))]
            sock.set_reuseaddr(true).ok()?;
            if let Some(i) = &iface {
                crate::tcp::bind_tcp_interface(&sock, i, a.is_ipv6()).ok()?;
            }
            sock.bind(*a).ok()?;
            sock.listen(1024).ok()
        })?;
        let addr = l.local_addr().ok()?;
        let me = self.clone();
        let h = tokio::spawn(async move {
            loop {
                let Ok((s, peer)) = l.accept().await else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let me = me.clone();
                let _ = s.set_nodelay(true);
                tokio::spawn(async move { me.bt_incoming(Box::new(s), peer, TCP).await });
            }
        });
        *self.bt.listener.lock().unwrap() = Some((addr, h.abort_handle()));
        Some(addr)
    }

    async fn bt_incoming(
        self: Arc<Self>,
        mut s: PeerStream,
        peer: SocketAddr,
        transport: &'static str,
    ) {
        let mut raw = [0u8; 68];
        if tokio::time::timeout(HANDSHAKE_TIMEOUT, s.read_exact(&mut raw))
            .await
            .is_err()
        {
            return;
        }
        let Ok(hs) = Handshake::decode(&raw) else {
            return;
        };
        let Some(sess) = self.bt.session_by_hash(&hs.info_hash) else {
            return;
        };
        if sess.stopped() || hs.peer_id == sess.peer_id {
            return;
        }
        if sess.blocklist.is_blocked(peer.ip())
            || (peer.ip().is_loopback() && !sess.hooks.allow_loopback)
        {
            return;
        }
        {
            let mut book = sess.book.lock().unwrap();
            if book.connected.len() >= MAX_PEERS + 10
                || book.connected.contains(&peer)
                || book.is_banned(&peer)
            {
                return;
            }
            book.connected.insert(peer);
        }
        let ours = Handshake::new(sess.info_hash, sess.peer_id)
            .v2(sess.v2_swarm)
            .encode();
        if s.write_all(&ours).await.is_err() {
            sess.book.lock().unwrap().closed(peer);
            return;
        }
        run_peer(sess, self, s, peer, hs, transport).await;
    }

    async fn ensure_dht(self: &Arc<Self>, port: u16) -> Option<Arc<Dht>> {
        let mut g = self.bt.dht.lock().await;
        if let Some(d) = g.as_ref() {
            return Some(d.clone());
        }
        let hooks = self.bt.hooks();
        let cfg = self.torrent_settings();
        let blocklist = load_blocklist(&cfg);
        let dcfg = DhtConfig {
            allow_private: hooks.allow_loopback,
            blocklist,
            query_timeout: Duration::from_secs(2),
        };
        // uTP açıksa DHT onun soketini paylaşır (aynı UDP portu; eşler ikisini de orada bulur).
        let shared = self
            .bt
            .utp
            .lock()
            .unwrap()
            .as_ref()
            .map(|(u, _)| u.clone())
            .filter(|u| hooks.dht_bind.is_none() && u.local_addr().is_ok_and(|a| a.port() == port));
        let bind = hooks
            .dht_bind
            .unwrap_or(SocketAddr::from(([0, 0, 0, 0], port)));
        let shared_dht =
            shared.and_then(|u| Dht::bind_shared(u.udp(), u.route_other(), dcfg.clone()).ok());
        let d = match shared_dht {
            Some(d) => d,
            None => {
                let iface = self.bt.iface.lock().unwrap().clone();
                let iface = iface.as_deref();
                match Dht::bind_on(bind, iface, dcfg.clone()).await {
                    Ok(d) => d,
                    Err(_) => Dht::bind_on(SocketAddr::from(([0, 0, 0, 0], 0)), iface, dcfg)
                        .await
                        .ok()?,
                }
            }
        };
        *g = Some(d.clone());
        drop(g);
        let mut routers: Vec<String> = self
            .store
            .setting::<Vec<String>>(DHT_NODES_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        match hooks.dht_bootstrap {
            Some(b) => routers = b,
            None => routers.extend(DEFAULT_BOOTSTRAP.iter().map(|s| s.to_string())),
        }
        let d2 = d.clone();
        tokio::spawn(async move { d2.bootstrap(&routers).await });
        Some(d)
    }

    async fn start_session(
        self: &Arc<Self>,
        rec: &TorrentRecord,
        cfg: &TorrentSettings,
        down_bps: u64,
        up_bps: u64,
    ) -> Result<(), String> {
        let info_hash = hash_from_hex(&rec.info_hash).ok_or("Torrentin info hash'i geçersiz.")?;
        let hooks = self.bt.hooks();
        let (net, proxied) = peer_network(&self.network(), cfg);
        let incoming = cfg.incoming_enabled && !proxied;
        let port = if incoming {
            self.ensure_listener(cfg)
                .map_or(cfg.listen_port, |a| a.port())
        } else {
            cfg.listen_port
        };
        // uTP UDP'dir, proxy'den geçmez: proxy varken (DHT gibi) kapalı.
        let utp = if cfg.utp_enabled && !proxied {
            self.ensure_utp(port, incoming).await
        } else {
            None
        };
        // TCP dinleyicisi yokken (port bilinmiyor) duyurulacak port uTP'ninki.
        let port = match (&utp, port) {
            (Some(u), 0) => u.local_addr().map_or(0, |a| a.port()),
            _ => port,
        };
        let mut st = State::new();
        st.sequential = rec.sequential;
        st.private = rec.private;
        let mut spans = Vec::new();
        if rec.piece_count > 0 {
            let meta = Arc::new(Meta::from_record(rec)?);
            spans = spans_from(rec);
            let mut have = rec.pieces_have.clone();
            // Dışarıda silinmiş dosyaların parçaları artık yok sayılır.
            for s in &spans {
                if s.selected && s.len > 0 && !s.path.exists() {
                    let a = (s.offset / meta.piece_len) as usize;
                    let b = ((s.offset + s.len - 1) / meta.piece_len) as usize;
                    for h in have.iter_mut().take(b + 1).skip(a) {
                        *h = false;
                    }
                }
            }
            let wanted = wanted_from(&meta, &spans);
            st.prio = prio_from(&meta, &spans);
            st.install(meta, have, wanted);
            if rec.state == TorrentState::Seeding && !st.missing_wanted() {
                st.phase = Phase::Seeding(Instant::now());
            }
        }
        let trackers = rec
            .trackers
            .iter()
            .map(|t| TrackerSlot {
                view: TorrentTracker {
                    status: "Bekliyor".into(),
                    ..t.clone()
                },
                next_at: Instant::now(),
                retry_low: None,
                fails: 0,
                in_flight: false,
                started_sent: false,
                force: false,
            })
            .collect();
        let info = self.bt.info_cache.lock().unwrap().get(&info_hash).cloned();
        let v2_swarm = rec
            .info_hash_v2
            .as_ref()
            .is_some_and(|h| h.starts_with(&rec.info_hash));
        let hash_v2 = rec
            .info_hash_v2
            .as_ref()
            .and_then(|h| hex::decode(h).ok())
            .and_then(|h| h.try_into().ok());
        let (have_tx, _) = broadcast::channel(1024);
        let sess = Arc::new(Session {
            id: rec.id,
            info_hash,
            peer_id: new_peer_id(),
            stop: AtomicBool::new(false),
            stop_notify: Notify::new(),
            peers_ready: Notify::new(),
            download_complete: Notify::new(),
            st: Mutex::new(st),
            files: Mutex::new(Files::new(
                spans,
                if cfg.max_open_files == 0 {
                    MAX_OPEN_FILES_DEFAULT
                } else {
                    cfg.max_open_files
                },
                rec.use_existing_files,
            )),
            book: Mutex::new(PeerBook::default()),
            suspect: Mutex::new(HashMap::new()),
            fetch: Mutex::new(None),
            hash_v2,
            v2_swarm,
            layers: Mutex::new(None),
            trees: OnceLock::new(),
            info_bytes: RwLock::new(info),
            have_tx,
            trackers: Mutex::new(trackers),
            down_total: AtomicU64::new(0),
            up_total: AtomicU64::new(0),
            cfg: RwLock::new(cfg.clone()),
            hooks,
            net,
            proxied,
            port,
            utp,
            upload: TokenBucket::new(up_bps),
            download: TokenBucket::new(down_bps),
            tasks: Mutex::new(Vec::new()),
            base_uploaded: rec.uploaded_bytes,
            base_seeding: rec.seeding_secs,
            blocklist: load_blocklist(cfg),
            key: u32::from_be_bytes(random_bytes::<4>()),
            web_off: Mutex::new(HashSet::new()),
            ext_port: self.bt.ext_port.clone(),
        });
        // Bilinen eşler (önceki duyurudan) yeniden denenir.
        sess.add_peers(
            rec.peers
                .iter()
                .filter_map(|p| Some(SocketAddr::new(p.ip.parse().ok()?, p.port))),
        );
        if let Some(peers) = self.bt.carry_peers.lock().unwrap().remove(&rec.id) {
            sess.add_peers(peers);
        }
        self.bt
            .sessions
            .lock()
            .unwrap()
            .insert(rec.id, sess.clone());
        let mut tasks = Vec::new();
        tasks.push(tokio::spawn(connector_loop(sess.clone(), self.clone())));
        tasks.push(tokio::spawn(tracker_loop(sess.clone(), self.clone())));
        tasks.push(tokio::spawn(maintenance_loop(sess.clone(), self.clone())));
        if cfg.dht_enabled && !proxied {
            tasks.push(tokio::spawn(dht_loop(sess.clone(), self.clone(), incoming)));
        }
        for (slot, base) in rec.web_seeds.iter().take(MAX_WEB_SEEDS).enumerate() {
            for _ in 0..WEBSEED_WORKERS {
                tasks.push(tokio::spawn(webseed_loop(
                    sess.clone(),
                    self.clone(),
                    slot,
                    base.clone(),
                )));
            }
        }
        sess.tasks.lock().unwrap().extend(tasks);
        Ok(())
    }

    fn stop_session(&self, s: &Arc<Session>) {
        if s.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        s.stop_notify.notify_waiters();
        for t in s.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        for (_, h) in s.book.lock().unwrap().tasks.drain() {
            h.abort();
        }
        s.files.lock().unwrap().flush();
        self.persist_session(s, true);
        // Tracker'lara "durdu" bildirimi (en fazla 5 sn; sonucu beklenmez).
        let urls: Vec<String> = s
            .trackers
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.started_sent)
            .map(|t| t.view.url.clone())
            .collect();
        if !urls.is_empty()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let net = if s.proxied {
                s.net.clone()
            } else {
                self.network()
            };
            let s = s.clone();
            rt.spawn(async move {
                let req = announce_request(&s, AnnounceEvent::Stopped);
                for u in urls {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(5),
                        announce_one(&net, &s.hooks, s.proxied, &u, &req),
                    )
                    .await;
                }
            });
        }
    }

    /// Oturum durumunu kayda yazar. Kullanıcının değiştirdiği alanlara (seçim, ad, duraklatma)
    /// dokunmaz; durumu yalnızca hâlâ "indiriliyor / paylaşılıyor" ise değiştirir.
    fn persist_session(&self, s: &Session, final_: bool) -> bool {
        let (have, verified, phase, error, owned, private, peers) = {
            let mut st = s.st.lock().unwrap();
            st.dirty = false;
            st.urgent = false;
            let owned: Vec<usize> = s
                .files
                .lock()
                .unwrap()
                .spans
                .iter()
                .filter(|x| x.owned)
                .map(|x| x.index)
                .collect();
            (
                st.meta.is_some().then(|| st.have.clone()),
                st.verified_bytes,
                st.phase,
                st.error.clone(),
                owned,
                st.private,
                if final_ { Vec::new() } else { peer_list(&st) },
            )
        };
        let meta = s.meta();
        let uploaded = s.base_uploaded + s.up_total.load(Ordering::Relaxed);
        let trackers: Vec<TorrentTracker> = s
            .trackers
            .lock()
            .unwrap()
            .iter()
            .map(|t| t.view.clone())
            .collect();
        let seeding = match phase {
            Phase::Seeding(since) => s.base_seeding + since.elapsed().as_secs(),
            _ => s.base_seeding,
        };
        self.update_torrent(s.id, |rec| {
            if let (Some(have), Some(meta)) = (have, meta.as_ref())
                && rec.piece_count == have.len()
            {
                // Dosya başına tamamlanan bayt.
                let starts = file_starts(rec);
                for (f, a) in rec.files.iter_mut().zip(starts) {
                    let b = a + f.size;
                    let mut done = 0u64;
                    if f.size > 0 {
                        let first = (a / meta.piece_len) as usize;
                        let last = ((b - 1) / meta.piece_len) as usize;
                        for (i, h) in have.iter().enumerate().take(last + 1).skip(first) {
                            if *h {
                                let ps = i as u64 * meta.piece_len;
                                let pe = ps + u64::from(meta.piece_size(i));
                                done += pe.min(b) - ps.max(a);
                            }
                        }
                    }
                    f.completed_bytes = done;
                    if owned.contains(&f.index) {
                        f.owned_by_akis = true;
                    }
                }
                rec.pieces_have = have;
                rec.downloaded_bytes = verified;
            }
            rec.uploaded_bytes = uploaded;
            rec.seeding_secs = seeding;
            rec.trackers = trackers;
            rec.private = rec.private || private;
            if !peers.is_empty() || final_ {
                rec.peers = peers;
            }
            rec.down_bps = 0;
            rec.up_bps = 0;
            if matches!(rec.state, TorrentState::Downloading | TorrentState::Seeding) {
                if let Some(e) = error {
                    rec.state = TorrentState::Error;
                    rec.error = Some(e);
                } else {
                    match phase {
                        Phase::Seeding(_) => rec.state = TorrentState::Seeding,
                        Phase::Finished => rec.state = TorrentState::Done,
                        Phase::Downloading => {}
                    }
                    rec.error = None;
                }
            }
        })
        .is_some()
    }
}

async fn announce_one(
    net: &Network,
    hooks: &BtHooks,
    proxied: bool,
    url: &str,
    req: &AnnounceRequest,
) -> Result<AnnounceResponse, String> {
    let allowed = is_allowed_tracker_url(url)
        || (hooks.allow_loopback
            && url::Url::parse(url).is_ok_and(|u| {
                u.host_str()
                    .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "[::1]")
            }));
    if !allowed {
        return Err("Tracker adresi yerel / özel ağda; bağlanılmadı.".into());
    }
    if url.starts_with("udp://") {
        if proxied {
            return Err("Proxy açıkken UDP tracker kullanılmaz (adres sızmasın).".into());
        }
        let opts = UdpAnnounceOptions {
            allow_private: hooks.allow_loopback,
            interface: net.config().interface.clone(),
            ..UdpAnnounceOptions::default()
        };
        announce_udp(url, req, &opts).await
    } else {
        let client = net
            .client_with(true, &[], None)
            .map_err(|e| e.to_string())?;
        announce_http(&client, url, req).await
    }
}

fn load_blocklist(cfg: &TorrentSettings) -> IpBlocklist {
    cfg.blocklist_path
        .as_deref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| IpBlocklist::parse(&s))
        .unwrap_or_default()
}

fn announce_request(s: &Session, event: AnnounceEvent) -> AnnounceRequest {
    let st = s.st.lock().unwrap();
    let left = match &st.meta {
        Some(m) => m.bytes.saturating_sub(st.verified_bytes),
        None => 16 * 1024,
    };
    AnnounceRequest {
        info_hash: s.info_hash,
        peer_id: s.peer_id,
        port: s.public_port(),
        uploaded: s.up_total.load(Ordering::Relaxed),
        downloaded: s.down_total.load(Ordering::Relaxed),
        left,
        event,
        numwant: 50,
        key: s.key,
    }
}

// ============================================================================
// Oturum görevleri
// ============================================================================

async fn connector_loop(s: Arc<Session>, mgr: Arc<Manager>) {
    loop {
        if s.stopped() {
            return;
        }
        let want_peers = {
            let st = s.st.lock().unwrap();
            // Bitti ve paylaşmıyorsak yeni eş aranmaz.
            st.meta.is_none() || st.missing_wanted() || matches!(st.phase, Phase::Seeding(_))
        };
        if want_peers {
            let addrs = {
                let mut book = s.book.lock().unwrap();
                book.tasks.retain(|_, h| !h.is_finished());
                let room = MAX_PEERS.saturating_sub(book.connected.len() + book.connecting);
                let half = MAX_HALF_OPEN.saturating_sub(book.connecting);
                let take = book.take(room.min(half));
                book.connecting += take.len();
                take
            };
            for a in addrs {
                let (s2, m2) = (s.clone(), mgr.clone());
                let h = tokio::spawn(async move { connect_peer(s2, m2, a).await });
                let mut book = s.book.lock().unwrap();
                book.next_key += 1;
                let k = book.next_key;
                book.tasks.insert(k, h.abort_handle());
            }
        }
        tokio::select! {
            _ = s.peers_ready.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            _ = s.stop_notify.notified() => return,
        }
    }
}

/// El sıkışmış eş akışı ve taşıması.
type Connected = (PeerStream, Handshake, &'static str);

/// BitTorrent el sıkışması: kendi el sıkışmamızı gönderir, karşınınkini okuyup denetler.
async fn handshake_out<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    s: &Session,
) -> Result<Handshake, String> {
    let ours = Handshake::new(s.info_hash, s.peer_id)
        .v2(s.v2_swarm)
        .encode();
    let mut raw = [0u8; 68];
    tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
        stream.write_all(&ours).await?;
        stream.read_exact(&mut raw).await
    })
    .await
    .map_err(|_| "el sıkışma zaman aşımı".to_string())?
    .map_err(|e| e.to_string())?;
    let hs = Handshake::decode(&raw)?;
    if hs.info_hash != s.info_hash {
        return Err("eş başka torrent".to_string());
    }
    if hs.peer_id == s.peer_id {
        return Err("kendimiz".to_string());
    }
    Ok(hs)
}

async fn connect_tcp(s: &Session, a: SocketAddr) -> Result<Connected, String> {
    if s.hooks.tcp_disabled {
        return Err("TCP kapalı".into());
    }
    let mut stream = tokio::time::timeout(CONNECT_TIMEOUT, async {
        if s.proxied {
            s.net
                .connect_tcp(&a.ip().to_string(), a.port())
                .await
                .map(|(t, _)| t)
        } else {
            s.net.socket_to(a).await
        }
    })
    .await
    .map_err(|_| "bağlantı zaman aşımı".to_string())?
    .map_err(|e| e.to_string())?;
    let _ = stream.set_nodelay(true);
    let hs = handshake_out(&mut stream, s).await?;
    Ok((Box::new(stream), hs, TCP))
}

async fn connect_utp(s: &Session, a: SocketAddr) -> Result<Connected, String> {
    // Ayar sürerken kapatılırsa yeni giden uTP bağlantısı açılmaz.
    let Some(u) = s.utp.as_ref().filter(|_| s.cfg.read().unwrap().utp_enabled) else {
        return Err("uTP kapalı".into());
    };
    let mut stream = tokio::time::timeout(CONNECT_TIMEOUT, u.connect(a))
        .await
        .map_err(|_| "uTP bağlantı zaman aşımı".to_string())?
        .map_err(|e| e.to_string())?;
    let hs = handshake_out(&mut stream, s).await?;
    Ok((Box::new(stream), hs, UTP))
}

/// TCP ve uTP aynı anda denenir; önce el sıkışan kullanılır, öteki bırakılır (uTP'de FIN gider).
async fn connect_any(s: &Session, a: SocketAddr) -> Result<Connected, String> {
    let tcp = connect_tcp(s, a);
    let utp = connect_utp(s, a);
    tokio::pin!(tcp, utp);
    let mut tcp_err = None;
    let mut utp_err = None;
    loop {
        tokio::select! {
            r = &mut tcp, if tcp_err.is_none() => match r {
                Ok(x) => return Ok(x),
                Err(e) => tcp_err = Some(e),
            },
            r = &mut utp, if utp_err.is_none() => match r {
                Ok(x) => return Ok(x),
                Err(e) => utp_err = Some(e),
            },
        }
        if let (Some(t), Some(u)) = (&tcp_err, &utp_err) {
            // "kendimiz" hangi taşımadan gelirse gelsin eşi yasaklatır.
            return Err(if u == "kendimiz" || s.hooks.tcp_disabled {
                u.clone()
            } else {
                t.clone()
            });
        }
    }
}

async fn connect_peer(s: Arc<Session>, mgr: Arc<Manager>, a: SocketAddr) {
    let res = connect_any(&s, a).await;
    match res {
        Ok((stream, hs, transport)) => {
            {
                let mut book = s.book.lock().unwrap();
                book.connecting = book.connecting.saturating_sub(1);
                if book.connected.contains(&a) {
                    return;
                }
                book.connected.insert(a);
                if let Some(k) = book.known.get_mut(&a) {
                    k.fails = 0;
                }
            }
            run_peer(s, mgr, stream, a, hs, transport).await;
        }
        Err(e) => {
            let mut book = s.book.lock().unwrap();
            book.connecting = book.connecting.saturating_sub(1);
            if e == "kendimiz" {
                book.ban(a);
            } else {
                book.failed(a);
            }
            drop(book);
            // Boşalan yere sıradaki eş hemen denenir.
            s.peers_ready.notify_one();
        }
    }
}

async fn tracker_loop(s: Arc<Session>, mgr: Arc<Manager>) {
    let (done_tx, mut done_rx) =
        mpsc::channel::<(usize, AnnounceEvent, Result<AnnounceResponse, String>)>(16);
    loop {
        if s.stopped() {
            return;
        }
        let complete = std::mem::take(&mut s.st.lock().unwrap().complete_pending);
        let low = s.book.lock().unwrap().connected.len() < 5;
        let private = s.st.lock().unwrap().private;
        let due: Vec<(usize, String, AnnounceEvent)> = {
            let mut ts = s.trackers.lock().unwrap();
            let now = Instant::now();
            let mut v = Vec::new();
            for (i, t) in ts.iter_mut().enumerate() {
                if t.in_flight {
                    continue;
                }
                let ev = if !t.started_sent {
                    AnnounceEvent::Started
                } else if complete {
                    AnnounceEvent::Completed
                } else {
                    AnnounceEvent::None
                };
                let low_due = low && t.retry_low.is_some_and(|r| r <= now);
                if t.next_at <= now || low_due || ev == AnnounceEvent::Completed {
                    t.in_flight = true;
                    t.force = false;
                    v.push((i, t.view.url.clone(), ev));
                }
            }
            v
        };
        let _ = private;
        for (i, url, ev) in due {
            let (s2, m2, tx) = (s.clone(), mgr.clone(), done_tx.clone());
            tokio::spawn(async move {
                let req = announce_request(&s2, ev);
                let net = if s2.proxied {
                    s2.net.clone()
                } else {
                    m2.network()
                };
                let r = announce_one(&net, &s2.hooks, s2.proxied, &url, &req).await;
                let _ = tx.send((i, ev, r)).await;
            });
        }
        // Sonuçları topla (en çok 1 sn bekle).
        let deadline = tokio::time::sleep(Duration::from_secs(1));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                r = done_rx.recv() => {
                    let Some((i, ev, r)) = r else { break };
                    let peers = match &r { Ok(resp) => resp.peers.clone(), Err(_) => Vec::new() };
                    let added = s.add_peers(peers.iter().copied());
                    let mut ts = s.trackers.lock().unwrap();
                    let Some(t) = ts.get_mut(i) else { continue };
                    t.in_flight = false;
                    let now = Instant::now();
                    match r {
                        Ok(resp) => {
                            if ev == AnnounceEvent::Started {
                                t.started_sent = true;
                            }
                            t.fails = 0;
                            t.view.status = "Çalışıyor".into();
                            t.view.last_error = resp.warning.clone();
                            t.view.seeders = resp.seeders;
                            t.view.leechers = resp.leechers;
                            t.view.peers = peers.len().max(added);
                            t.next_at = if t.force { now } else { now + resp.next_after() };
                            t.retry_low = Some(now + resp.min_interval.unwrap_or(Duration::from_secs(120)).max(Duration::from_secs(60)));
                        }
                        Err(e) => {
                            t.fails += 1;
                            t.view.status = "Hata".into();
                            t.view.last_error = Some(e);
                            t.next_at = now + Duration::from_secs((60u64 << t.fails.min(5)).min(1800));
                            t.retry_low = None;
                        }
                    }
                }
            }
        }
    }
}

async fn dht_loop(s: Arc<Session>, mgr: Arc<Manager>, incoming: bool) {
    tokio::time::sleep(Duration::from_millis(300)).await;
    let Some(dht) = mgr.ensure_dht(s.port).await else {
        return;
    };
    // Önyükleme bitmeden yapılan arama boş tabloyla boş döner: tablo dolsun (en çok 20 sn).
    let t0 = Instant::now();
    while dht.node_count() < 8 && t0.elapsed() < Duration::from_secs(20) {
        if s.stopped() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let mut retry = Duration::from_secs(5);
    loop {
        // Üst veri gelince gizli torrent olduğu anlaşılırsa DHT bırakılır.
        if s.stopped() || s.st.lock().unwrap().private {
            return;
        }
        let ann = incoming.then_some(s.public_port());
        let peers = dht.get_peers(s.info_hash, ann).await;
        let found = !peers.is_empty();
        s.add_peers(peers);
        let few = s.book.lock().unwrap().connected.len() < 5;
        let wait = if !few {
            Duration::from_secs(300)
        } else if found {
            Duration::from_secs(60)
        } else {
            // Eş yoksa sık dene, giderek seyrelt (5, 10, 20, 40, 60 sn).
            let w = retry;
            retry = (retry * 2).min(Duration::from_secs(60));
            if dht.node_count() < 8 {
                let routers: Vec<String> =
                    DEFAULT_BOOTSTRAP.iter().map(|r| r.to_string()).collect();
                let routers = s.hooks.dht_bootstrap.clone().unwrap_or(routers);
                dht.bootstrap(&routers).await;
            }
            w
        };
        tokio::time::sleep(wait).await;
    }
}

/// Aynı torrent en çok bu sıklıkla yeniden duyurulur (BEP 14 dakikada birden azını ister).
const LPD_REANNOUNCE: Duration = Duration::from_secs(300);

/// Yerel eş keşfi (BEP 14). Gelen duyuru, çerezi bizim değilse ve yerel ağ adresinden
/// geliyorsa ilgili torrente eş ekler. "Yerel ağ duyurusu" da açıksa (ve gelen bağlantı
/// açıkken) etkin torrentler duyurulur. Gizli torrent (BEP 27) duyurulmaz ve duyuruyla eş almaz.
async fn lpd_loop(mgr: Arc<Manager>) {
    let hooks = mgr.bt.hooks();
    let iface = mgr.bt.iface.lock().unwrap().clone();
    let (bind, join) = match hooks.lpd_bind {
        Some(a) => (a, false),
        None => (SocketAddr::from(([0, 0, 0, 0], bt_lpd::LPD_PORT)), true),
    };
    let target = hooks.lpd_target.unwrap_or_else(bt_lpd::lpd_addr);
    let Ok(sock) = bt_lpd::open_socket(bind, join, iface.as_deref()) else {
        return;
    };
    let cookie: String = random_bytes::<6>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut sent: HashMap<[u8; 20], Instant> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let mut buf = vec![0u8; bt_lpd::MAX_PACKET + 1];
    loop {
        tokio::select! {
            r = sock.recv_from(&mut buf) => {
                let Ok((n, from)) = r else { continue };
                let Some(a) = bt_lpd::parse_announce(&buf[..n]) else { continue };
                if a.cookie.as_deref() == Some(cookie.as_str()) {
                    continue;
                }
                let ip = from.ip();
                let lan = match ip {
                    std::net::IpAddr::V4(v) => v.is_private() || v.is_link_local(),
                    std::net::IpAddr::V6(_) => false,
                } || (hooks.allow_loopback && ip.is_loopback());
                if !lan {
                    continue;
                }
                let peer = SocketAddr::new(ip, a.port);
                let sessions: Vec<Arc<Session>> =
                    mgr.bt.sessions.lock().unwrap().values().cloned().collect();
                for s in sessions {
                    if a.info_hashes.contains(&s.info_hash) && lpd_eligible(&s) {
                        s.add_peers([peer]);
                    }
                }
            }
            _ = tick.tick() => {
                let cfg = mgr.torrent_settings();
                if !(cfg.announce_local_network && cfg.incoming_enabled) {
                    continue;
                }
                let now = Instant::now();
                sent.retain(|_, t| now.duration_since(*t) < LPD_REANNOUNCE);
                // Porta göre gruplanır (hepsi aynı dinleyiciyi kullanır ama emin olalım).
                let mut due: HashMap<u16, Vec<[u8; 20]>> = HashMap::new();
                let sessions: Vec<Arc<Session>> =
                    mgr.bt.sessions.lock().unwrap().values().cloned().collect();
                for s in sessions {
                    if lpd_eligible(&s) && s.port != 0 && !sent.contains_key(&s.info_hash) {
                        due.entry(s.port).or_default().push(s.info_hash);
                    }
                }
                for (port, hashes) in due {
                    for chunk in hashes.chunks(bt_lpd::MAX_HASHES_PER_PACKET) {
                        let pkt = bt_lpd::encode_announce(port, chunk, &cookie);
                        if sock.send_to(&pkt, target).await.is_ok() {
                            for h in chunk {
                                sent.insert(*h, now);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn lpd_eligible(s: &Session) -> bool {
    !s.stopped()
        && !s.proxied
        && s.cfg.read().unwrap().local_peer_discovery
        && !s.st.lock().unwrap().private
}

/// Yönlendiricide TCP (eşler) ve UDP (DHT) portunu açık tutar; ömrün yarısında yeniler.
async fn nat_loop(
    nat: Arc<Mutex<NatSlot>>,
    ext: Arc<AtomicU16>,
    hook: Option<SocketAddr>,
    ssdp: Option<SocketAddr>,
    port: u16,
) {
    let gw = match hook {
        Some(g) => Some(g),
        None => tokio::task::spawn_blocking(default_gateway)
            .await
            .ok()
            .flatten()
            .map(|g| SocketAddr::new(g.into(), PORTMAP_SERVER_PORT)),
    };
    let Some(gw) = gw else {
        nat.lock().unwrap().status.error =
            Some("Yönlendirici bulunamadı (NAT arkasında değil ya da ağ yok).".into());
        return;
    };
    nat.lock().unwrap().status.gateway = Some(gw.ip().to_string());
    let (mut tcp, mut udp): (Option<Mapping>, Option<Mapping>) = (None, None);
    loop {
        let t = match map_port(gw, PortProto::Tcp, port, tcp.as_ref(), ssdp).await {
            Ok(m) => m,
            Err(e) => {
                log::info!("torrent: port açılamadı ({gw}): {e}");
                tcp = None;
                udp = None;
                ext.store(0, Ordering::Relaxed);
                {
                    let mut n = nat.lock().unwrap();
                    n.mappings.clear();
                    n.status.active = false;
                    n.status.external_port = None;
                    n.status.udp = false;
                    n.status.error = Some(e);
                }
                tokio::time::sleep(Duration::from_secs(300)).await;
                continue;
            }
        };
        // UDP, TCP'nin bulduğu yöntemle (UPnP'de aynı denetim adresi, aynı dış port).
        let udp_prev = udp.clone().or_else(|| Some(t.clone()));
        udp = map_port(gw, PortProto::Udp, port, udp_prev.as_ref(), ssdp)
            .await
            .ok();
        ext.store(
            if t.external_port != port {
                t.external_port
            } else {
                0
            },
            Ordering::Relaxed,
        );
        {
            let mut n = nat.lock().unwrap();
            n.mappings = std::iter::once(t.clone()).chain(udp.clone()).collect();
            n.status.active = true;
            n.status.protocol = Some(t.protocol_name().into());
            n.status.external_port = Some(t.external_port);
            n.status.external_ip = t.external_ip.map(|i| i.to_string());
            n.status.udp = udp.is_some();
            n.status.error = None;
        }
        // Süresiz UPnP eşlemesi de ara ara yenilenir (yönlendirici yeniden başlarsa).
        let wait = if t.lifetime_secs == 0 {
            MAP_LIFETIME_SECS / 2
        } else {
            (t.lifetime_secs / 2).max(60)
        };
        tcp = Some(t);
        tokio::time::sleep(Duration::from_secs(u64::from(wait))).await;
    }
}

// ============================================================================
// WebSeed (BEP 19): parçaları HTTP(S) aynasından indirme
// ============================================================================

/// WebSeed görünümlerinin anahtarları (eş sayacıyla çakışmaz).
const WEBSEED_KEY_BASE: u64 = 1 << 62;
/// WebSeed adresi başına eşzamanlı istek.
const WEBSEED_WORKERS: usize = 4;
/// Tek istekte istenen bayt: `START` ile başlar, sunucunun hızına göre değişir.
const WEBSEED_START_RUN: u64 = 4 * 1024 * 1024;
const WEBSEED_MIN_RUN: u64 = 1024 * 1024;
const WEBSEED_MAX_RUN: u64 = 8 * 1024 * 1024;
/// Koşu bundan kısa sürdüyse sonraki uzatılır.
const WEBSEED_RUN_TIME: Duration = Duration::from_secs(3);
/// Sıralı indirmede (oynatıcı izlerken) koşu sınırı: hız bütün isteklere bölünür; uzun koşular
/// uzaktaki veriyi taşırken oynatıcının beklediği parça geç gelir.
const WEBSEED_STREAM_RUN: u64 = 512 * 1024;
const WEBSEED_TIMEOUT: Duration = Duration::from_secs(60);

/// Torrentteki bir dosyanın konumu ve WebSeed'deki adresi.
struct WebFile {
    offset: u64,
    len: u64,
    url: String,
    /// Dolgu dosyası (BEP 47): sunucuda bulunmaz, içeriği sıfırdır.
    pad: bool,
}

enum WebErr {
    /// Geçici (ağ, 5xx, 429): beklenip yeniden denenir.
    Retry(String),
    /// Kalıcı (404, aralık desteği yok, bozuk veri): bu WebSeed bırakılır.
    Fatal(String),
    /// Torrent durdu ya da diske yazılamadı.
    Stop,
}

/// WebSeed ya da yönlendirme hedefi herkese açık bir HTTP(S) adresi mi?
fn web_seed_allowed(u: &url::Url, loopback: bool) -> bool {
    if !matches!(u.scheme(), "http" | "https") {
        return false;
    }
    is_allowed_tracker_url(u.as_str())
        || (loopback && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
}

/// Seçicinin verdiği blokları torrent içinde ardışık aralıklara böler (parça sınırını
/// aşabilir: bir parçanın son bloğunu sonraki parçanın ilk bloğu izliyorsa).
fn contiguous_runs(blocks: &[(u32, u32, u32)], piece_len: u64) -> Vec<Vec<(u32, u32, u32)>> {
    let mut runs: Vec<Vec<(u32, u32, u32)>> = Vec::new();
    for &b in blocks {
        let joins = |l: &(u32, u32, u32)| {
            (l.0 == b.0 && l.1 + l.2 == b.1)
                || (b.0 == l.0 + 1 && b.1 == 0 && u64::from(l.1 + l.2) == piece_len)
        };
        match runs.last_mut() {
            Some(r) if r.last().is_some_and(joins) => r.push(b),
            _ => runs.push(vec![b]),
        }
    }
    runs
}

async fn webseed_loop(s: Arc<Session>, mgr: Arc<Manager>, slot: usize, base: String) {
    let key = WEBSEED_KEY_BASE + slot as u64;
    // Magnet'te üst veri gelene kadar bekle.
    let meta = loop {
        if s.stopped() {
            return;
        }
        if let Some(m) = s.meta() {
            break m;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let Some(rec) = mgr.stored_torrents().into_iter().find(|t| t.id == s.id) else {
        return;
    };
    let files: Vec<WebFile> = rec
        .files
        .iter()
        .zip(file_starts(&rec))
        .map(|(f, offset)| {
            let url = resolve_webseed_urls(
                std::slice::from_ref(&base),
                &rec.name,
                &f.rel_path,
                rec.is_multi_file,
            )
            .into_iter()
            .next()
            .unwrap_or_default();
            WebFile {
                offset,
                len: f.size,
                url,
                pad: f.pad,
            }
        })
        .collect();
    let loopback = s.hooks.allow_loopback;
    let valid = files.iter().map(|f| f.len).sum::<u64>() == meta.bytes
        && files.iter().all(|f| {
            f.len == 0
                || f.pad
                || url::Url::parse(&f.url).is_ok_and(|u| web_seed_allowed(&u, loopback))
        });
    if !valid {
        return;
    }
    let guard: RedirectGuard = Arc::new(move |u: &url::Url| web_seed_allowed(u, loopback));
    // Proxy açıkken WebSeed de proxy'den (adres sızmasın); değilse olağan ağ ayarı.
    let net = if s.proxied {
        s.net.clone()
    } else {
        mgr.network()
    };
    let Ok(client) = net.client_guarded(true, guard) else {
        return;
    };
    // Görünüm, hangi işçi önce gelirse onunla ve indirmeden önce açılır (bırakılma bilgisi
    // sonradan açılan görünümle silinmesin).
    let host = url::Url::parse(&base)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    s.st.lock()
        .unwrap()
        .peers
        .entry(key)
        .or_insert_with(|| PeerView {
            client: "WebSeed".into(),
            web: Some(host),
            have: meta.count(),
            ..Default::default()
        });
    let mut max_run = WEBSEED_START_RUN;
    let per_run = (WEBSEED_START_RUN.min(meta.piece_len) / u64::from(BLOCK_LEN)).max(1) as usize;
    let mut backoff = Duration::from_secs(5);
    loop {
        if s.stopped() || s.web_off.lock().unwrap().contains(&key) {
            return;
        }
        let blocks = {
            let mut st = s.st.lock().unwrap();
            if st.phase != Phase::Downloading || st.error.is_some() {
                Vec::new()
            } else {
                st.pick_web(max_run, per_run)
            }
        };
        if blocks.is_empty() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let mut result = Ok(());
        let mut done = 0usize;
        let began = Instant::now();
        for run in contiguous_runs(&blocks, meta.piece_len) {
            let start = u64::from(run[0].0) * meta.piece_len + u64::from(run[0].1);
            let len: u64 = run.iter().map(|b| u64::from(b.2)).sum();
            // Susan sunucu 10 sn'de bırakılır; üst üste olursa daha uzun beklenir.
            let idle = (backoff * 2).min(WEBSEED_TIMEOUT);
            let mut sink = WebSink {
                s: &s,
                mgr: &mgr,
                key,
                blocks: &run,
                done: 0,
                part: Vec::new(),
            };
            result = webseed_fetch(&client, &files, start, len, idle, &mut sink).await;
            done += sink.done;
            if result.is_err() {
                break;
            }
        }
        match result {
            Ok(()) => {
                backoff = Duration::from_secs(5);
                // İstekler arasındaki gidiş dönüş boş geçer: hızlı sunucudan daha uzun, yavaş
                // sunucudan (parçaları eşlerden saklamasın) daha kısa koşu istenir.
                let took = began.elapsed();
                if took < WEBSEED_RUN_TIME {
                    max_run = (max_run * 2).min(WEBSEED_MAX_RUN);
                } else if took > 4 * WEBSEED_RUN_TIME {
                    max_run = (max_run / 2).max(WEBSEED_MIN_RUN);
                }
            }
            Err(WebErr::Stop) => return,
            Err(e) => {
                // Teslim edilmemiş bloklar başkasına (eşe ya da başka WebSeed'e) bırakılır.
                {
                    let mut st = s.st.lock().unwrap();
                    for &(idx, begin, _) in blocks.iter().skip(done) {
                        st.release(idx, begin);
                    }
                }
                match e {
                    WebErr::Stop => return,
                    WebErr::Fatal(msg) => {
                        log::info!("torrent #{}: WebSeed bırakıldı ({base}): {msg}", s.id);
                        s.web_off.lock().unwrap().insert(key);
                        let mut st = s.st.lock().unwrap();
                        if let Some(v) = st.peers.get_mut(&key) {
                            v.client = format!("WebSeed — {msg}");
                            v.down_bps = 0;
                        }
                        return;
                    }
                    WebErr::Retry(msg) => {
                        log::debug!("torrent #{}: WebSeed geçici hata ({base}): {msg}", s.id);
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(Duration::from_secs(120));
                    }
                }
            }
        }
    }
}

/// İnen veriyi geldikçe bloklara böler; biten parça istek sürerken doğrulanıp yazılır.
struct WebSink<'a> {
    s: &'a Arc<Session>,
    mgr: &'a Arc<Manager>,
    key: u64,
    blocks: &'a [(u32, u32, u32)],
    /// Teslim edilen blok sayısı.
    done: usize,
    /// Yarım kalan blok.
    part: Vec<u8>,
}

impl WebSink<'_> {
    async fn push(&mut self, mut data: &[u8]) -> Result<(), WebErr> {
        while !data.is_empty() {
            let Some(&(_, _, len)) = self.blocks.get(self.done) else {
                return Err(WebErr::Retry("fazla veri".into()));
            };
            let len = len as usize;
            if self.part.is_empty() && data.len() >= len {
                let (block, rest) = data.split_at(len);
                data = rest;
                self.deliver(block).await?;
                continue;
            }
            let take = (len - self.part.len()).min(data.len());
            self.part.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.part.len() == len {
                let mut block = std::mem::take(&mut self.part);
                let r = self.deliver(&block).await;
                block.clear();
                self.part = block;
                r?;
            }
        }
        Ok(())
    }

    async fn deliver(&mut self, block: &[u8]) -> Result<(), WebErr> {
        let (s, key) = (self.s, self.key);
        let (idx, begin, len) = self.blocks[self.done];
        self.done += 1;
        s.down_total.fetch_add(u64::from(len), Ordering::Relaxed);
        let wait = s.download.reserve(block.len());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let r = {
            let mut st = s.st.lock().unwrap();
            if let Some(v) = st.peers.get_mut(&key) {
                v.web_total += u64::from(len);
            }
            st.on_block(idx, begin, block, key)
        };
        if let BlockResult::Complete(buf, from) = r {
            let sole = from.iter().all(|k| *k == key);
            if verify_piece(s, self.mgr, idx, buf, from).await.is_err() {
                return Err(WebErr::Stop);
            }
            if sole && !s.st.lock().unwrap().have[idx as usize] {
                return Err(WebErr::Fatal("WebSeed bozuk veri gönderdi".into()));
            }
        }
        Ok(())
    }
}

/// Torrent içindeki `[start, start+len)` aralığını dosya dosya WebSeed'den indirir.
async fn webseed_fetch(
    client: &reqwest::Client,
    files: &[WebFile],
    start: u64,
    len: u64,
    idle: Duration,
    sink: &mut WebSink<'_>,
) -> Result<(), WebErr> {
    const ZEROS: [u8; BLOCK_LEN as usize] = [0; BLOCK_LEN as usize];
    let end = start + len;
    for f in files {
        if f.len == 0 || f.offset + f.len <= start || f.offset >= end {
            continue;
        }
        let a = start.max(f.offset) - f.offset;
        let b = end.min(f.offset + f.len) - f.offset;
        if f.pad {
            let mut left = b - a;
            while left > 0 {
                let n = left.min(ZEROS.len() as u64);
                sink.push(&ZEROS[..n as usize]).await?;
                left -= n;
            }
            continue;
        }
        webseed_get(client, &f.url, a, b, idle, sink).await?;
    }
    Ok(())
}

/// Tek dosyanın `[a, b)` aralığı; sunucu aralığı tam olarak döndürmeli. `idle` boyunca hiç veri
/// göndermeyen ya da toplamda [`WEBSEED_TIMEOUT`] bekleten sunucu geçici hata sayılır (hız
/// sınırının ve diskin payı sunucuya yazılmaz).
async fn webseed_get(
    client: &reqwest::Client,
    url: &str,
    a: u64,
    b: u64,
    idle: Duration,
    sink: &mut WebSink<'_>,
) -> Result<(), WebErr> {
    let silent = |_| WebErr::Retry("sunucu yanıt vermiyor".into());
    let want = (b - a) as usize;
    let mut left = WEBSEED_TIMEOUT;
    let mut asked = Instant::now();
    let req = client
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes={a}-{}", b - 1))
        .send();
    let mut resp = tokio::time::timeout(idle, req)
        .await
        .map_err(silent)?
        .map_err(|e| WebErr::Retry(e.to_string()))?;
    let code = resp.status().as_u16();
    match code {
        206 => {
            let first = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().strip_prefix("bytes "))
                .and_then(|v| v.split('-').next())
                .and_then(|v| v.trim().parse::<u64>().ok());
            if first != Some(a) {
                return Err(WebErr::Fatal("sunucu yanlış aralık döndürdü".into()));
            }
        }
        // Aralığı yok sayıp dosyanın tamamını gönderen sunucu: yalnızca baştan okunabilir.
        200 if a == 0 => {}
        200 => return Err(WebErr::Fatal("sunucu aralık isteğini desteklemiyor".into())),
        408 | 429 | 500..=599 => return Err(WebErr::Retry(format!("HTTP {code}"))),
        _ => return Err(WebErr::Fatal(format!("HTTP {code}"))),
    }
    let mut got = 0usize;
    while got < want {
        left = left.saturating_sub(asked.elapsed());
        if left.is_zero() {
            return Err(WebErr::Retry("zaman aşımı".into()));
        }
        asked = Instant::now();
        let chunk = tokio::time::timeout(idle.min(left), resp.chunk())
            .await
            .map_err(silent)?;
        left = left.saturating_sub(asked.elapsed());
        match chunk {
            Ok(Some(c)) => {
                let take = (want - got).min(c.len());
                got += take;
                sink.push(&c[..take]).await?;
            }
            Ok(None) => break,
            Err(e) => return Err(WebErr::Retry(e.to_string())),
        }
        asked = Instant::now();
    }
    if got < want {
        return Err(WebErr::Retry("yanıt kısa kaldı".into()));
    }
    Ok(())
}

async fn maintenance_loop(s: Arc<Session>, mgr: Arc<Manager>) {
    let mut last_persist = Instant::now();
    loop {
        tokio::select! {
            _ = s.download_complete.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            _ = s.stop_notify.notified() => return,
        }
        if s.stopped() {
            return;
        }
        let cfg = s.cfg.read().unwrap().clone();
        let mut mark: Vec<PathBuf> = Vec::new();
        {
            let mut st = s.st.lock().unwrap();
            // Hız örneği.
            let now = Instant::now();
            let (t0, d0, u0) = st.sample;
            let dt = now.duration_since(t0).as_secs_f64().max(0.001);
            let (d, u) = (
                s.down_total.load(Ordering::Relaxed),
                s.up_total.load(Ordering::Relaxed),
            );
            st.down_bps = ((d - d0) as f64 / dt) as u64;
            st.up_bps = ((u - u0) as f64 / dt) as u64;
            st.sample = (now, d, u);
            for v in st.peers.values_mut().filter(|v| v.web.is_some()) {
                v.down_bps = ((v.web_total - v.web_sample) as f64 / dt) as u64;
                v.web_sample = v.web_total;
            }
            // Bitti mi?
            if st.meta.is_some()
                && st.phase == Phase::Downloading
                && st.verifying.is_empty()
                && !st.missing_wanted()
            {
                st.phase = if cfg.seed_after_finish {
                    Phase::Seeding(Instant::now())
                } else {
                    Phase::Finished
                };
                st.complete_pending = true;
                st.urgent = true;
                mark = s
                    .files
                    .lock()
                    .unwrap()
                    .spans
                    .iter()
                    .filter(|x| x.selected)
                    .map(|x| x.path.clone())
                    .collect();
            }
            if let Phase::Seeding(since) = st.phase {
                let total = st.meta.as_ref().map_or(1, |m| m.bytes.max(1));
                let ratio =
                    (s.base_uploaded + s.up_total.load(Ordering::Relaxed)) as f64 / total as f64;
                let secs = s.base_seeding + since.elapsed().as_secs();
                let ratio_hit = cfg.seed_ratio_limit.is_some_and(|r| r > 0.0 && ratio >= r);
                let time_hit = cfg
                    .seed_minutes_limit
                    .is_some_and(|m| m > 0 && secs >= m * 60);
                if ratio_hit || time_hit {
                    st.phase = Phase::Finished;
                    st.urgent = true;
                }
            }
        }
        if !mark.is_empty() && mgr.preferences().mark_origin {
            s.files.lock().unwrap().flush();
            for p in &mark {
                if p.exists() {
                    crate::storage::mark_origin(p, None);
                }
            }
        }
        let (dirty, urgent) = {
            let st = s.st.lock().unwrap();
            (st.dirty, st.urgent)
        };
        if urgent
            || (dirty && last_persist.elapsed() >= PERSIST_EVERY)
            || last_persist.elapsed() >= Duration::from_secs(30)
        {
            sync_from_record(&s, &mgr);
            if !mgr.persist_session(&s, false) {
                // Kayıt silinmiş.
                s.stop.store(true, Ordering::SeqCst);
                s.stop_notify.notify_waiters();
                return;
            }
            last_persist = Instant::now();
        }
    }
}

/// Kullanıcının çalışırken yaptığı değişiklikleri (dosya seçimi, ad, sıralı kip, yeni tracker)
/// oturuma uygular.
fn sync_from_record(s: &Session, mgr: &Manager) {
    let Some(rec) = mgr.stored_torrents().into_iter().find(|r| r.id == s.id) else {
        return;
    };
    {
        let mut ts = s.trackers.lock().unwrap();
        for t in &rec.trackers {
            if !ts.iter().any(|x| x.view.url == t.url) {
                ts.push(TrackerSlot {
                    view: TorrentTracker {
                        status: "Bekliyor".into(),
                        ..t.clone()
                    },
                    next_at: Instant::now(),
                    retry_low: None,
                    fails: 0,
                    in_flight: false,
                    started_sent: false,
                    force: false,
                });
            }
        }
    }
    let Some(meta) = s.meta() else { return };
    let new_spans = spans_from(&rec);
    let mut files = s.files.lock().unwrap();
    let changed = files.spans.len() != new_spans.len()
        || files
            .spans
            .iter()
            .zip(&new_spans)
            .any(|(a, b)| a.path != b.path || a.selected != b.selected || a.prio != b.prio);
    if changed {
        let owned: HashSet<usize> = files
            .spans
            .iter()
            .filter(|x| x.owned)
            .map(|x| x.index)
            .collect();
        files.handles.clear();
        files.spans = new_spans
            .into_iter()
            .map(|mut x| {
                x.owned = x.owned || owned.contains(&x.index);
                x
            })
            .collect();
        let wanted = wanted_from(&meta, &files.spans);
        let prio = prio_from(&meta, &files.spans);
        let mut st = s.st.lock().unwrap();
        st.wanted = wanted;
        st.prio = prio;
        if (st.phase == Phase::Finished || matches!(st.phase, Phase::Seeding(_)))
            && st.missing_wanted()
        {
            st.phase = Phase::Downloading;
        }
    }
    s.st.lock().unwrap().sequential = rec.sequential;
}

// ============================================================================
// Eş bağlantısı
// ============================================================================

struct Peer {
    key: u64,
    addr: SocketAddr,
    bits: Vec<u8>,
    raw_bits: Option<Vec<u8>>,
    raw_haves: Vec<u32>,
    counted: bool,
    peer_choking: bool,
    peer_interested: bool,
    am_choking: bool,
    am_interested: bool,
    has_slot: bool,
    outstanding: HashMap<(u32, u32), Instant>,
    pipeline: usize,
    reqq: usize,
    ext: ExtHandshake,
    uploads: VecDeque<(u32, u32, u32)>,
    last_recv: Instant,
    last_send: Instant,
    last_block: Instant,
    down: u64,
    up: u64,
    sample: (Instant, u64, u64),
    ticks: u64,
    client: String,
    pex_sent: bool,
    /// Özet isteğini reddetti ya da yanıtsız bıraktı: bu ana kadar yeniden sorulmaz.
    hashes_off: Option<Instant>,
}

impl Peer {
    fn have_count(&self) -> usize {
        self.bits.iter().map(|b| b.count_ones() as usize).sum()
    }
}

async fn run_peer(
    s: Arc<Session>,
    mgr: Arc<Manager>,
    stream: PeerStream,
    addr: SocketAddr,
    hs: Handshake,
    transport: &'static str,
) {
    let key = {
        let mut b = s.book.lock().unwrap();
        b.next_key += 1;
        b.next_key
    };
    let result = peer_session(&s, &mgr, stream, addr, hs, key, transport).await;
    if let Err(e) = &result {
        log::debug!("torrent #{} eş {addr}: {e}", s.id);
    }
    s.book.lock().unwrap().closed(addr);
}

async fn peer_session(
    s: &Arc<Session>,
    mgr: &Arc<Manager>,
    stream: PeerStream,
    addr: SocketAddr,
    hs: Handshake,
    key: u64,
    transport: &'static str,
) -> Result<(), String> {
    let (rd, mut wr) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::channel::<Message>(256);
    let max_bf = s.meta().map_or(256 * 1024, |m| m.count().div_ceil(8));
    let reader = tokio::spawn(async move {
        let mut rd = BufReader::with_capacity(256 * 1024, rd);
        while let Ok(m) = read_message(&mut rd, max_bf).await {
            if tx.send(m).await.is_err() {
                break;
            }
        }
    });
    let now = Instant::now();
    let mut p = Peer {
        key,
        addr,
        bits: Vec::new(),
        raw_bits: None,
        raw_haves: Vec::new(),
        counted: false,
        peer_choking: true,
        peer_interested: false,
        am_choking: true,
        am_interested: false,
        has_slot: false,
        outstanding: HashMap::new(),
        pipeline: MIN_PIPELINE,
        reqq: 250,
        ext: ExtHandshake::default(),
        uploads: VecDeque::new(),
        last_recv: now,
        last_send: now,
        last_block: now,
        down: 0,
        up: 0,
        sample: (now, 0, 0),
        ticks: 0,
        client: client_from_peer_id(&hs.peer_id),
        pex_sent: false,
        hashes_off: None,
    };
    if let Some(m) = s.meta() {
        p.bits = vec![0; m.count().div_ceil(8)];
        p.counted = true;
    }
    s.st.lock().unwrap().peers.insert(
        key,
        PeerView {
            addr: Some(addr),
            client: p.client.clone(),
            transport,
            ..Default::default()
        },
    );
    let mut have_rx = s.have_tx.subscribe();
    let mut out: Vec<u8> = Vec::with_capacity(64 * 1024);
    if hs.supports_extensions() {
        let size = s.info_bytes.read().unwrap().as_ref().map(|b| b.len());
        let port =
            (s.cfg.read().unwrap().incoming_enabled && !s.proxied).then_some(s.public_port());
        Message::Extended {
            id: EXT_HANDSHAKE,
            payload: ExtHandshake::encode(size, port, super::bencode::CLIENT_USER_AGENT),
        }
        .encode(&mut out);
    }
    if let Some(bits) = s.piece_bits() {
        Message::Bitfield(bits).encode(&mut out);
    }
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let result: Result<(), String> = loop {
        if s.stopped() {
            break Ok(());
        }
        if !out.is_empty() {
            match tokio::time::timeout(WRITE_TIMEOUT, wr.write_all(&out)).await {
                Ok(Ok(())) => {
                    out.clear();
                    p.last_send = Instant::now();
                }
                _ => break Err("yazma başarısız".into()),
            }
        }
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { break Err("bağlantı kapandı".into()) };
                p.last_recv = Instant::now();
                if let Err(e) = handle_message(s, mgr, &mut p, m, &mut out).await {
                    break Err(e);
                }
            }
            h = have_rx.recv() => {
                match h {
                    Ok(i) => {
                        if !bitfield_get(&p.bits, i as usize) {
                            Message::Have(i).encode(&mut out);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break Ok(()),
                }
            }
            _ = tick.tick() => {
                if let Err(e) = on_tick(s, &mut p, &mut out) {
                    break Err(e);
                }
            }
            _ = s.stop_notify.notified() => break Ok(()),
        }
        refill(s, &mut p, &mut out);
        if let Err(e) = serve_uploads(s, &mut p, &mut out).await {
            break Err(e);
        }
    };
    reader.abort();
    if let Some(f) = s.layers.lock().unwrap().as_mut() {
        f.forget_peer(key);
    }
    // Temizlik: istenen bloklar serbest, nadirlik sayacı ve gönderim yuvası geri.
    {
        let mut st = s.st.lock().unwrap();
        for (i, b) in p.outstanding.keys() {
            st.release(*i, *b);
        }
        if p.counted {
            st.add_avail(&p.bits, -1);
        }
        if p.has_slot {
            st.unchoked = st.unchoked.saturating_sub(1);
        }
        st.peers.remove(&key);
    }
    result
}

/// Üst veri gelmeden önce alınan bitfield / have iletilerini işler.
fn adopt_bits(s: &Session, p: &mut Peer) -> Result<(), String> {
    if p.counted {
        return Ok(());
    }
    let Some(meta) = s.meta() else { return Ok(()) };
    let n = meta.count();
    p.bits = match p.raw_bits.take() {
        Some(b) if bitfield_valid(&b, n) => b,
        Some(_) => return Err("eşin bitfield'i torrentle uyuşmuyor".into()),
        None => vec![0; n.div_ceil(8)],
    };
    for i in std::mem::take(&mut p.raw_haves) {
        if (i as usize) < n {
            p.bits[i as usize / 8] |= 0x80 >> (i % 8);
        }
    }
    s.st.lock().unwrap().add_avail(&p.bits, 1);
    p.counted = true;
    Ok(())
}

fn update_interest(s: &Session, p: &mut Peer, out: &mut Vec<u8>) {
    if !p.counted {
        return;
    }
    let want = s.st.lock().unwrap().peer_has_wanted(&p.bits);
    if want != p.am_interested {
        p.am_interested = want;
        if want {
            Message::Interested.encode(out);
        } else {
            Message::NotInterested.encode(out);
        }
    }
}

fn give_slot(s: &Session, p: &mut Peer, out: &mut Vec<u8>) {
    if !p.peer_interested || !p.am_choking || !p.counted {
        return;
    }
    let mut st = s.st.lock().unwrap();
    if st.unchoked < UPLOAD_SLOTS && st.have_count > 0 {
        st.unchoked += 1;
        p.has_slot = true;
        p.am_choking = false;
        Message::Unchoke.encode(out);
    }
}

async fn handle_message(
    s: &Arc<Session>,
    mgr: &Arc<Manager>,
    p: &mut Peer,
    m: Message,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    match m {
        Message::KeepAlive | Message::Unknown(_) => {}
        Message::Choke => {
            p.peer_choking = true;
            let mut st = s.st.lock().unwrap();
            for (i, b) in p.outstanding.drain().map(|(k, _)| k) {
                st.release(i, b);
            }
        }
        Message::Unchoke => {
            p.peer_choking = false;
            p.last_block = Instant::now();
        }
        Message::Interested => {
            p.peer_interested = true;
            give_slot(s, p, out);
        }
        Message::NotInterested => {
            p.peer_interested = false;
            if p.has_slot {
                p.has_slot = false;
                p.am_choking = true;
                p.uploads.clear();
                Message::Choke.encode(out);
                let mut st = s.st.lock().unwrap();
                st.unchoked = st.unchoked.saturating_sub(1);
            }
        }
        Message::Have(i) => {
            if !p.counted {
                if p.raw_haves.len() < 1_000_000 {
                    p.raw_haves.push(i);
                }
                return Ok(());
            }
            let n = p.bits.len() * 8;
            if i as usize >= n || s.meta().is_some_and(|m| i as usize >= m.count()) {
                return Err("eş geçersiz parça bildirdi".into());
            }
            if !bitfield_get(&p.bits, i as usize) {
                p.bits[i as usize / 8] |= 0x80 >> (i % 8);
                let mut st = s.st.lock().unwrap();
                st.avail[i as usize] += 1;
                let wants = st.wants(i as usize);
                drop(st);
                if wants && !p.am_interested {
                    p.am_interested = true;
                    Message::Interested.encode(out);
                }
            }
        }
        Message::Bitfield(b) => {
            if p.counted {
                let n = s.meta().map_or(0, |m| m.count());
                if !bitfield_valid(&b, n) {
                    return Err("eşin bitfield'i torrentle uyuşmuyor".into());
                }
                let mut st = s.st.lock().unwrap();
                st.add_avail(&p.bits, -1);
                st.add_avail(&b, 1);
                drop(st);
                p.bits = b;
                update_interest(s, p, out);
            } else {
                p.raw_bits = Some(b);
            }
        }
        Message::Request {
            index,
            begin,
            length,
        } => {
            let ok = {
                let st = s.st.lock().unwrap();
                st.meta.as_ref().is_some_and(|m| {
                    (index as usize) < m.count()
                        && st.have[index as usize]
                        && length > 0
                        && length <= MAX_REQUEST_LEN
                        && u64::from(begin) + u64::from(length)
                            <= u64::from(m.piece_size(index as usize))
                })
            };
            if !ok {
                return Err("eş geçersiz blok istedi".into());
            }
            if !p.am_choking && p.uploads.len() < MAX_UPLOAD_QUEUE {
                p.uploads.push_back((index, begin, length));
            }
        }
        Message::Cancel {
            index,
            begin,
            length,
        } => {
            p.uploads.retain(|r| *r != (index, begin, length));
        }
        Message::Piece { index, begin, data } => {
            let len = data.len() as u64;
            s.down_total.fetch_add(len, Ordering::Relaxed);
            p.down += len;
            p.last_block = Instant::now();
            let requested = p.outstanding.remove(&(index, begin)).is_some();
            let wait = s.download.reserve(data.len());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let r = s.st.lock().unwrap().on_block(index, begin, &data, p.key);
            match r {
                BlockResult::Ignored => return Ok(()),
                BlockResult::Stored => {}
                BlockResult::Complete(buf, from) => {
                    verify_piece(s, mgr, index, buf, from).await?;
                }
            }
            if requested && p.ticks <= 1 && p.pipeline < 128 {
                p.pipeline = startup_pipeline(p.pipeline, p.down, p.sample.0.elapsed(), p.reqq);
            }
        }
        Message::Port(port) => {
            if port != 0
                && let Some(d) = mgr.bt.dht.lock().await.as_ref()
            {
                let node = SocketAddr::new(p.addr.ip(), port);
                if s.allowed(&node) && !s.st.lock().unwrap().private {
                    let d = d.clone();
                    tokio::spawn(async move { d.add_node(node).await });
                }
            }
        }
        Message::Extended { id, payload } => handle_extended(s, mgr, p, id, &payload, out)?,
        Message::HashRequest(r) => match s.answer_hashes(&r) {
            Some(list) => {
                let wait = s.upload.reserve(list.len() * 32);
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                Message::Hashes(r, list).encode(out);
            }
            None => Message::HashReject(r).encode(out),
        },
        Message::Hashes(r, list) => {
            let done = {
                let mut g = s.layers.lock().unwrap();
                match g.as_mut().map(|f| f.on_hashes(p.key, &r, list)) {
                    Some(Answer::Bad) => {
                        drop(g);
                        s.book.lock().unwrap().ban(p.addr);
                        return Err("eş bozuk parça katmanı gönderdi".into());
                    }
                    Some(Answer::Complete) => g.take(),
                    _ => None,
                }
            };
            if let Some(f) = done {
                let (torrent, info) = f.into_torrent();
                install_metadata(s, mgr, &torrent, info)?;
                adopt_bits(s, p)?;
                update_interest(s, p, out);
            } else {
                request_layers(s, p, out);
            }
        }
        Message::HashReject(r) => {
            if let Some(f) = s.layers.lock().unwrap().as_mut()
                && f.rejected(p.key, &r)
            {
                p.hashes_off = Some(Instant::now() + HASHES_RETRY);
            }
        }
    }
    Ok(())
}

async fn verify_piece(
    s: &Arc<Session>,
    mgr: &Arc<Manager>,
    index: u32,
    data: Vec<u8>,
    from: Vec<u64>,
) -> Result<(), String> {
    let Some(meta) = s.meta() else { return Ok(()) };
    let expected = meta.hashes.get(index as usize).copied().unwrap_or_default();
    let offset = u64::from(index) * meta.piece_len;
    let block_hashes = |data: &[u8]| -> Vec<[u8; 20]> {
        data.chunks(BLOCK_LEN as usize).map(sha1_digest).collect()
    };
    let suspects = s.suspect.lock().unwrap().remove(&index);
    let compare_blocks = suspects.is_some();
    let s2 = s.clone();
    let v2 = meta.v2.get(index as usize).copied();
    let piece_len = meta.piece_len as usize;
    let r = tokio::task::spawn_blocking(move || -> io::Result<Checked> {
        let ok = match v2 {
            Some((h, true)) => merkle_root_bep52(&data) == h,
            Some((h, false)) => piece_hash_v2(&data, piece_len) == h,
            None => sha1_digest(&data) == expected,
        };
        if !ok {
            return Ok((None, block_hashes(&data)));
        }
        // Sağlam parçayı ikinci kez blok blok özetlemek yalnızca daha önce
        // bozuk parça gönderen eşler karşılaştırılacaksa gerekir.
        let hashes = if compare_blocks {
            block_hashes(&data)
        } else {
            Vec::new()
        };
        s2.files
            .lock()
            .unwrap()
            .write(offset, &data)
            .map(|c| (Some(c), hashes))
    })
    .await
    .map_err(|e| e.to_string())?;
    let addr_of = |k: &u64| s.st.lock().unwrap().peers.get(k).and_then(|v| v.addr);
    match r {
        Ok((Some(created), hashes)) => {
            {
                let mut st = s.st.lock().unwrap();
                st.on_verified(index, true);
                if st.verifying.is_empty() && st.active.is_empty() && !st.missing_wanted() {
                    s.download_complete.notify_one();
                }
                if !created.is_empty() {
                    st.urgent = true;
                }
            }
            // Akıllı engelleme: daha önce bozuk gelen bloğu doğru veriden farklı olan eş.
            if let Some(list) = suspects {
                let mut book = s.book.lock().unwrap();
                for (b, a, h) in list {
                    if hashes.get(b as usize).is_some_and(|good| *good != h) {
                        book.ban(a);
                    }
                }
            }
            let _ = s.have_tx.send(index);
            Ok(())
        }
        Ok((None, hashes)) => {
            s.st.lock().unwrap().on_verified(index, false);
            let mut uniq: Vec<u64> = from.iter().copied().filter(|k| *k != NO_SENDER).collect();
            uniq.sort_unstable();
            uniq.dedup();
            if let [only] = uniq[..] {
                // Tek gönderen: kesin bozuk, engellenir.
                if let Some(a) = addr_of(&only) {
                    s.book.lock().unwrap().ban(a);
                }
            } else {
                // Birden çok gönderen: kim olduğu belli değil; bloklar hatırlanır, parça
                // doğrulanınca farklı veri gönderen engellenir.
                let blocks: Vec<SuspectBlock> = from
                    .iter()
                    .enumerate()
                    .filter_map(|(b, k)| Some((b as u32, addr_of(k)?, *hashes.get(b)?)))
                    .collect();
                let mut sus = s.suspect.lock().unwrap();
                if sus.len() < MAX_SUSPECT_PIECES || sus.contains_key(&index) {
                    sus.entry(index).or_default().extend(blocks);
                }
                for a in uniq.iter().filter_map(&addr_of) {
                    let mut book = s.book.lock().unwrap();
                    let k = book.known.entry(a).or_insert(Known {
                        fails: 0,
                        next_try: Instant::now(),
                        banned: false,
                        strikes: 0,
                    });
                    k.strikes += 1;
                }
            }
            let _ = mgr;
            Ok(())
        }
        Err(e) => {
            s.st.lock().unwrap().on_verified(index, false);
            s.fail(format!("Diske yazılamadı: {e}"));
            Err(e.to_string())
        }
    }
}

fn handle_extended(
    s: &Arc<Session>,
    mgr: &Arc<Manager>,
    p: &mut Peer,
    id: u8,
    payload: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), String> {
    match id {
        EXT_HANDSHAKE => {
            let Ok(eh) = ExtHandshake::decode(payload) else {
                return Ok(());
            };
            if let Some(c) = eh.client.clone().filter(|c| !c.is_empty()) {
                p.client = c;
            }
            if let Some(q) = eh.reqq {
                p.reqq = (q as usize).clamp(1, MAX_PIPELINE);
            }
            p.ext = eh;
            if let Some(v) = s.st.lock().unwrap().peers.get_mut(&p.key) {
                v.client = p.client.clone();
            }
            request_metadata(s, p, out);
        }
        OUR_UT_METADATA => {
            let Ok(mm) = MetadataMsg::decode(payload) else {
                return Ok(());
            };
            match mm {
                MetadataMsg::Request { piece } => {
                    let Some(their) = p.ext.ut_metadata else {
                        return Ok(());
                    };
                    let info = s.info_bytes.read().unwrap().clone();
                    let reply = match info {
                        Some(info)
                            if piece * METADATA_PIECE < info.len()
                                && !s.st.lock().unwrap().private =>
                        {
                            let a = piece * METADATA_PIECE;
                            let b = (a + METADATA_PIECE).min(info.len());
                            MetadataMsg::Data {
                                piece,
                                total_size: info.len(),
                                data: info[a..b].to_vec(),
                            }
                        }
                        _ => MetadataMsg::Reject { piece },
                    };
                    Message::Extended {
                        id: their,
                        payload: reply.encode(),
                    }
                    .encode(out);
                }
                MetadataMsg::Data {
                    piece,
                    total_size,
                    data,
                } => {
                    if let Some(info) = on_metadata_piece(s, piece, total_size, data) {
                        on_info(s, mgr, info)?;
                        adopt_bits(s, p)?;
                        update_interest(s, p, out);
                        request_layers(s, p, out);
                    }
                }
                MetadataMsg::Reject { piece } => {
                    if let Some(f) = s.fetch.lock().unwrap().as_mut() {
                        f.asked.remove(&piece);
                    }
                    p.ext.metadata_size = None;
                }
            }
        }
        OUR_UT_PEX if !s.st.lock().unwrap().private => {
            s.add_peers(parse_pex(payload));
        }
        _ => {}
    }
    Ok(())
}

/// Eksik v2 parça katmanlarını eşten ister (eş bizi kısıtlasa da yanıtlar, BEP 52).
fn request_layers(s: &Session, p: &mut Peer, out: &mut Vec<u8>) {
    let now = Instant::now();
    if p.hashes_off.is_some_and(|t| now < t) {
        return;
    }
    let mut g = s.layers.lock().unwrap();
    let Some(f) = g.as_mut() else { return };
    let (reqs, silent) = f.next_requests(p.key, now);
    if silent {
        p.hashes_off = Some(now + HASHES_RETRY);
    }
    for r in reqs {
        Message::HashRequest(r).encode(out);
    }
}

fn request_metadata(s: &Session, p: &mut Peer, out: &mut Vec<u8>) {
    if s.meta().is_some() || s.layers.lock().unwrap().is_some() {
        return;
    }
    let (Some(their), Some(size)) = (p.ext.ut_metadata, p.ext.metadata_size) else {
        return;
    };
    if size > MAX_TORRENT_BYTES {
        return;
    }
    let mut g = s.fetch.lock().unwrap();
    let f = g.get_or_insert_with(|| MetaFetch {
        size,
        pieces: vec![None; size.div_ceil(METADATA_PIECE)],
        asked: HashMap::new(),
    });
    if f.size != size {
        return;
    }
    let now = Instant::now();
    let mut n = 0;
    for i in 0..f.pieces.len() {
        if n >= 4 {
            break;
        }
        if f.pieces[i].is_some()
            || f.asked
                .get(&i)
                .is_some_and(|t| now.duration_since(*t) < Duration::from_secs(10))
        {
            continue;
        }
        f.asked.insert(i, now);
        Message::Extended {
            id: their,
            payload: MetadataMsg::Request { piece: i }.encode(),
        }
        .encode(out);
        n += 1;
    }
}

fn on_metadata_piece(s: &Session, piece: usize, total: usize, data: Vec<u8>) -> Option<Vec<u8>> {
    let mut g = s.fetch.lock().unwrap();
    let f = g.as_mut()?;
    if total != f.size || piece >= f.pieces.len() {
        return None;
    }
    let expect = if piece + 1 == f.pieces.len() {
        f.size - piece * METADATA_PIECE
    } else {
        METADATA_PIECE
    };
    if data.len() != expect {
        return None;
    }
    f.pieces[piece] = Some(data);
    f.asked.remove(&piece);
    if f.pieces.iter().any(Option::is_none) {
        return None;
    }
    let mut info = Vec::with_capacity(f.size);
    for p in f.pieces.iter().flatten() {
        info.extend_from_slice(p);
    }
    // v2 ağında özet SHA-256'dır (magnet `btmh`); yalnızca ilk 20 baytı değil tamamı tutmalı.
    let genuine = if s.v2_swarm {
        s.hash_v2 == Some(Sha256::digest(&info).into())
    } else {
        sha1_digest(&info) == s.info_hash
    };
    if !genuine {
        // Biri bozuk parça gönderdi: baştan topla.
        *g = None;
        return None;
    }
    Some(info)
}

/// Magnet'in üst verisi özetiyle doğrulandı: hemen kurulur ya da (saf v2) önce parça katmanları
/// toplanır. Doğrulanmış üst veri okunamıyorsa başka eş de çare değildir: torrent hataya düşer.
fn on_info(s: &Session, mgr: &Manager, info: Vec<u8>) -> Result<(), String> {
    let mut wrapped = b"d4:info".to_vec();
    wrapped.extend_from_slice(&info);
    wrapped.push(b'e');
    let layers = parse_torrent(&wrapped).and_then(|meta| {
        if meta.info_hash_v2.is_some() && meta.piece_hashes.is_empty() && meta.v2_pieces.is_empty()
        {
            LayerFetch::new(info.clone())
        } else {
            Ok(None)
        }
    });
    match layers {
        Ok(Some(f)) => {
            let mut g = s.layers.lock().unwrap();
            if g.is_none() && s.meta().is_none() {
                *g = Some(f);
            }
            *s.fetch.lock().unwrap() = None;
            Ok(())
        }
        Ok(None) => install_metadata(s, mgr, &wrapped, info),
        Err(e) => {
            s.fail(e.clone());
            Err(e)
        }
    }
}

/// Melez torrent yalnızca v2 özetiyle (`btmh`) eklenmiş: parçalar v1 özetleriyle doğrulandığı
/// için aynı torrentin v1 ağına geçilir. Oturum bir saniye içinde yeni özetle yeniden kurulur.
fn move_to_v1_swarm(
    s: &Session,
    mgr: &Manager,
    meta: &super::bencode::TorrentMeta,
    info: Vec<u8>,
) -> Result<(), String> {
    let twin = |r: &TorrentRecord| r.id != s.id && r.info_hash == meta.info_hash;
    if mgr.stored_torrents().iter().any(twin) {
        let e = "Bu torrent listede zaten var.".to_string();
        s.fail(e.clone());
        return Err(e);
    }
    let cfg = s.cfg.read().unwrap().clone();
    if let Some(h) = hash_from_hex(&meta.info_hash) {
        mgr.bt.remember_info(h, info);
    }
    mgr.update_torrent(s.id, |rec| {
        rec.info_hash = meta.info_hash.clone();
        super::torrent::apply_meta(rec, meta, None, &cfg);
    })
    .ok_or("Torrent kaydı bulunamadı.")?;
    let peers: Vec<SocketAddr> = {
        let b = s.book.lock().unwrap();
        b.known
            .iter()
            .filter(|(_, k)| !k.banned)
            .map(|(a, _)| *a)
            .collect()
    };
    mgr.bt.carry_peers.lock().unwrap().insert(s.id, peers);
    mgr.bt_stop_session(s.id);
    Err("v1 ağına geçiliyor".into())
}

/// Magnet'ten gelen üst veriyi (`torrent`: `info` ve varsa parça katmanları) kayda ve oturuma
/// işler.
fn install_metadata(
    s: &Session,
    mgr: &Manager,
    torrent: &[u8],
    info: Vec<u8>,
) -> Result<(), String> {
    if s.meta().is_some() {
        return Ok(());
    }
    let meta = parse_torrent(torrent).inspect_err(|e| s.fail(e.clone()))?;
    if s.v2_swarm && !meta.piece_hashes.is_empty() {
        return move_to_v1_swarm(s, mgr, &meta, info);
    }
    let cfg = s.cfg.read().unwrap().clone();
    let rec = mgr
        .update_torrent(s.id, |rec| {
            super::torrent::apply_meta(rec, &meta, None, &cfg)
        })
        .ok_or("Torrent kaydı bulunamadı.")?;
    let m = match Meta::from_record(&rec) {
        Ok(m) => Arc::new(m),
        Err(e) => {
            s.fail(e.clone());
            return Err(e);
        }
    };
    let spans = spans_from(&rec);
    let wanted = wanted_from(&m, &spans);
    let prio = prio_from(&m, &spans);
    s.files.lock().unwrap().spans = spans;
    {
        let mut st = s.st.lock().unwrap();
        st.install(m, rec.pieces_have.clone(), wanted);
        st.prio = prio;
        st.private = meta.private;
        st.dirty = true;
    }
    *s.info_bytes.write().unwrap() = Some(Arc::new(info));
    *s.fetch.lock().unwrap() = None;
    Ok(())
}

fn on_tick(s: &Arc<Session>, p: &mut Peer, out: &mut Vec<u8>) -> Result<(), String> {
    if s.stopped() {
        return Err("durdu".into());
    }
    if s.book.lock().unwrap().is_banned(&p.addr) {
        return Err("bozuk veri gönderdi".into());
    }
    let now = Instant::now();
    if now.duration_since(p.last_recv) > PEER_IDLE_TIMEOUT {
        return Err("eş yanıt vermiyor".into());
    }
    if !p.outstanding.is_empty() && now.duration_since(p.last_block) > REQUEST_TIMEOUT {
        return Err("istekler yanıtsız kaldı".into());
    }
    if now.duration_since(p.last_send) > KEEPALIVE_EVERY {
        Message::KeepAlive.encode(out);
    }
    p.ticks += 1;
    adopt_bits(s, p)?;
    if p.ticks.is_multiple_of(5) {
        update_interest(s, p, out);
    }
    if p.ticks.is_multiple_of(3) {
        request_metadata(s, p, out);
        request_layers(s, p, out);
    }
    give_slot(s, p, out);
    // Bitti ve paylaşmıyorsak ilgisiz eşi bırak.
    {
        let st = s.st.lock().unwrap();
        if st.phase == Phase::Finished && !p.peer_interested {
            return Err("indirme bitti".into());
        }
    }
    // PEX: bir kez bildiğimiz birkaç eşi paylaş.
    if !p.pex_sent
        && p.ticks >= 5
        && let Some(their) = p.ext.ut_pex
        && !s.st.lock().unwrap().private
    {
        let peers: Vec<SocketAddr> = s
            .book
            .lock()
            .unwrap()
            .connected
            .iter()
            .filter(|a| **a != p.addr)
            .take(30)
            .copied()
            .collect();
        if !peers.is_empty() {
            Message::Extended {
                id: their,
                payload: encode_pex(&peers),
            }
            .encode(out);
        }
        p.pex_sent = true;
    }
    // Hız ve boru hattı derinliği.
    let (t0, d0, u0) = p.sample;
    let dt = now.duration_since(t0).as_secs_f64().max(0.001);
    let down_bps = ((p.down - d0) as f64 / dt) as u64;
    let up_bps = ((p.up - u0) as f64 / dt) as u64;
    p.sample = (now, p.down, p.up);
    p.pipeline = ((down_bps as f64 * 1.5 / f64::from(BLOCK_LEN)) as usize + 8)
        .clamp(MIN_PIPELINE, MAX_PIPELINE);
    let have = p.have_count();
    if let Some(v) = s.st.lock().unwrap().peers.get_mut(&p.key) {
        v.down_bps = down_bps;
        v.up_bps = up_bps;
        v.have = have;
        v.client = p.client.clone();
    }
    Ok(())
}

fn refill(s: &Session, p: &mut Peer, out: &mut Vec<u8>) {
    if p.peer_choking || !p.am_interested || !p.counted {
        return;
    }
    let target = p.pipeline.min(p.reqq);
    if p.outstanding.len() + (target / 4).clamp(1, 4) > target && !p.outstanding.is_empty() {
        return;
    }
    let n = target.saturating_sub(p.outstanding.len());
    if n == 0 {
        return;
    }
    let picks = s.st.lock().unwrap().pick(&p.bits, n, &p.outstanding);
    let now = Instant::now();
    if p.outstanding.is_empty() {
        p.last_block = now;
    }
    for (index, begin, length) in picks {
        Message::Request {
            index,
            begin,
            length,
        }
        .encode(out);
        p.outstanding.insert((index, begin), now);
    }
}

async fn serve_uploads(s: &Arc<Session>, p: &mut Peer, out: &mut Vec<u8>) -> Result<(), String> {
    for _ in 0..4 {
        if p.am_choking {
            p.uploads.clear();
            return Ok(());
        }
        let Some((index, begin, length)) = p.uploads.pop_front() else {
            return Ok(());
        };
        let Some(meta) = s.meta() else { return Ok(()) };
        let wait = s.upload.reserve(length as usize);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let offset = u64::from(index) * meta.piece_len + u64::from(begin);
        let s2 = s.clone();
        let data = tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; length as usize];
            s2.files.lock().unwrap().read(offset, &mut buf).map(|_| buf)
        })
        .await
        .map_err(|e| e.to_string())?;
        let Ok(data) = data else {
            // Diskte yoksa (ör. seçilmemiş dosya) gönderilmez.
            continue;
        };
        p.up += u64::from(length);
        s.up_total.fetch_add(u64::from(length), Ordering::Relaxed);
        Message::Piece { index, begin, data }.encode(out);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::bencode::{parse_magnet, push_web_seed};

    #[test]
    fn web_seed_urls_are_filtered_and_capped() {
        let mut v = Vec::new();
        for u in [
            "https://a.example/x",
            "ftp://a.example/x",
            "https://a.example/x",
            "  http://b.example/  ",
        ] {
            push_web_seed(&mut v, u);
        }
        assert_eq!(v, vec!["https://a.example/x", "http://b.example/"]);
        for i in 0..20 {
            push_web_seed(&mut v, &format!("https://m{i}.example/"));
        }
        assert_eq!(v.len(), MAX_WEB_SEEDS);
        let m = parse_magnet(
            "magnet:?xt=urn:btih:e75a1a6b922815d64cfa9b8904208d3a85143495&ws=https%3A%2F%2Fmirror.example%2Fd.iso",
        )
        .unwrap();
        assert_eq!(m.web_seeds, vec!["https://mirror.example/d.iso"]);
    }

    #[test]
    fn web_seed_and_redirect_targets_must_be_public() {
        let ok = |s: &str, lb: bool| web_seed_allowed(&url::Url::parse(s).unwrap(), lb);
        assert!(ok("https://cdimage.example.org/a.iso", false));
        assert!(!ok("http://192.168.1.1/a", false));
        assert!(!ok("http://10.0.0.5/a", false));
        assert!(!ok("http://127.0.0.1:8080/a", false));
        assert!(!ok("http://router.local/a", false));
        assert!(!ok("udp://tracker.example:80/a", false));
        assert!(ok("http://127.0.0.1:8080/a", true));
        assert!(!ok("http://192.168.1.1/a", true));
    }

    fn picker(prio: Vec<FilePriority>) -> State {
        let n = prio.len();
        let mut st = State::new();
        let meta = Meta {
            piece_len: u64::from(BLOCK_LEN),
            total: n as u64 * u64::from(BLOCK_LEN),
            bytes: n as u64 * u64::from(BLOCK_LEN),
            hashes: vec![[0; 20]; n],
            v2: Vec::new(),
            sizes: Vec::new(),
        };
        st.install(Arc::new(meta), vec![false; n], vec![true; n]);
        st.prio = prio;
        st
    }

    #[test]
    fn startup_pipeline_grows_on_delivery_and_respects_peer_capacity() {
        let bytes = 8 * u64::from(BLOCK_LEN);
        let fast = Duration::from_millis(50);
        assert_eq!(startup_pipeline(16, bytes - 1, fast, 100), 16);
        assert_eq!(startup_pipeline(16, bytes, fast, 100), 32);
        assert_eq!(startup_pipeline(16, bytes, fast, 20), 20);
        assert_eq!(
            startup_pipeline(16, bytes, Duration::from_millis(900), 100),
            16
        );
    }

    #[test]
    fn endgame_does_not_repeat_a_block_from_the_current_batch() {
        let mut st = picker(vec![FilePriority::Normal]);
        let empty = HashMap::new();
        let first = st.pick(&[0x80], 1, &empty);
        st.release(first[0].0, first[0].1);
        assert_eq!(st.pick(&[0x80], 16, &empty), first);
        // Başka eşten ikinci kez istenmesi ise bitiş kipinde hâlâ mümkün.
        assert_eq!(st.pick(&[0x80], 16, &empty), first);
    }

    #[test]
    fn high_priority_pieces_come_first_and_low_last() {
        use FilePriority::{High, Low, Normal};
        let prio = vec![Low, Low, Normal, Normal, High, High, Normal, Low];
        for sequential in [false, true] {
            let mut st = picker(prio.clone());
            st.sequential = sequential;
            // Nadirlik önceliğin önüne geçmez.
            st.avail = vec![1, 1, 5, 5, 9, 9, 5, 1];
            let order: Vec<u32> = st
                .pick(&[0xFF], 8, &HashMap::new())
                .iter()
                .map(|b| b.0)
                .collect();
            let got: Vec<FilePriority> = order.iter().map(|&i| prio[i as usize]).collect();
            assert_eq!(
                got,
                [High, High, Normal, Normal, Normal, Low, Low, Low],
                "{order:?}"
            );
        }
        // Yüksek öncelikli parça bu eşte yoksa eldeki en yükseğe geçilir; eş boş beklemez.
        let mut st = picker(prio.clone());
        assert!([2, 3, 6].contains(&st.choose_new(&[0b1111_0011]).unwrap()));
        // Oynatıcı bir yeri bekliyorsa oradan sürer.
        st.sequential = true;
        st.focus = Some(1);
        assert_eq!(st.choose_new(&[0xFF]), Some(1));
        // WebSeed koşusu da öncelikli bölgeden başlar, sınırında biter.
        let mut st = picker(prio);
        let run: Vec<u32> = st.pick_run(1 << 20).iter().map(|b| b.0).collect();
        assert_eq!(run, [4, 5]);
    }

    #[test]
    fn web_seed_runs_are_short_while_streaming() {
        let mut st = picker(vec![FilePriority::Normal; 300]);
        assert_eq!(st.pick_run(WEBSEED_START_RUN).len(), 256);
        let mut st = picker(vec![FilePriority::Normal; 300]);
        st.sequential = true;
        st.focus = Some(100);
        let run: Vec<u32> = st.pick_run(WEBSEED_START_RUN).iter().map(|b| b.0).collect();
        assert_eq!(run, (100..132).collect::<Vec<u32>>());
    }

    #[test]
    fn released_pieces_come_back_first_while_streaming() {
        let mut st = picker(vec![FilePriority::Normal; 300]);
        st.sequential = true;
        let first = st.pick_web(WEBSEED_START_RUN, 8);
        assert_eq!((first[0].0, first.len()), (0, 32));
        // Takılan sunucu 4. parçadan sonrasını bırakır: yeni koşu değil, bunlar alınır.
        for &(i, b, _) in &first[4..] {
            st.release(i, b);
        }
        let next: Vec<u32> = st
            .pick_web(WEBSEED_START_RUN, 8)
            .iter()
            .map(|b| b.0)
            .collect();
        assert_eq!(next, (4..12).collect::<Vec<u32>>());
        // Oynatıcı ileri sardıysa bırakılanlardan da ona yakın olan önce gelir.
        st.focus = Some(20);
        assert_eq!(st.pick_web(WEBSEED_START_RUN, 8)[0].0, 20);
    }

    #[test]
    fn runs_join_across_pieces_and_split_on_gap() {
        let b = BLOCK_LEN;
        let pl = u64::from(2 * b);
        let runs = contiguous_runs(
            &[(0, 0, b), (0, b, b), (1, 0, b), (1, 2 * b, 100), (3, 0, b)],
            pl,
        );
        assert_eq!(
            runs,
            vec![
                vec![(0, 0, b), (0, b, b), (1, 0, b)],
                vec![(1, 2 * b, 100)],
                vec![(3, 0, b)]
            ]
        );
    }
}
