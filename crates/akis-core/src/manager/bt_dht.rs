//! DHT düğümü (BEP 5): eş arama ve duyurma.
//!
//! Yalnızca IPv4 (BEP 32 yok). KRPC iletileri bencode sözlükleridir; tek UDP soketi hem
//! gelen sorguları yanıtlar hem de kendi sorgularımızın yanıtlarını bekleyen tabloya dağıtır.
//! Gerçek kullanımda (`allow_private = false`) yalnızca genel IP'lerle konuşulur ve engel
//! listesine uyulur.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::future::join_all;
use futures_util::stream::FuturesUnordered;
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use ring::rand::{SecureRandom, SystemRandom};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::manager::bencode::{
    BValue, IpBlocklist, decode_bencode, encode_bencode, is_allowed_peer,
};

/// Varsayılan önyükleme düğümleri (yalnızca sabit liste; burada ağ erişimi yapılmaz).
pub const DEFAULT_BOOTSTRAP: &[&str] = &[
    "router.bittorrent.com:6881",
    "dht.transmissionbt.com:6881",
    "router.utorrent.com:6881",
];

type NodeId = [u8; 20];
type Dict = BTreeMap<Vec<u8>, BValue>;

/// Kova başına düğüm sayısı ve bir aramada tutulan en yakın düğüm sayısı.
const K: usize = 8;
/// Bir aramada aynı anda uçuşta olan sorgu sayısı.
const ALPHA: usize = 3;
const ID_BITS: usize = 160;
/// Bundan büyük gelen paketler okunmadan atılır.
const MAX_PACKET: usize = 1500;
/// Art arda bu kadar yanıtsız kalan düğüm tablodan çıkar.
const MAX_FAILS: u8 = 3;
const MAX_LOOKUP_QUERIES: usize = 64;
const LOOKUP_LIMIT: Duration = Duration::from_secs(15);
const SHORTLIST_MAX: usize = 128;
const MAX_FOUND_PEERS: usize = 500;
const SECRET_ROTATE: Duration = Duration::from_secs(5 * 60);
const PEER_TTL: Duration = Duration::from_secs(30 * 60);
const PEERS_PER_HASH: usize = 100;
const MAX_HASHES: usize = 1000;
/// Bir get_peers yanıtındaki en fazla eş (paket 1500 baytın altında kalsın).
const VALUES_PER_REPLY: usize = 50;
const MAX_PENDING: usize = 4096;
const MAX_TID_LEN: usize = 32;
const MAX_TOKEN_LEN: usize = 64;
const RATE_WINDOW: Duration = Duration::from_secs(1);
const RATE_MAX: u32 = 100;
const RATE_TABLE_MAX: usize = 4096;
const GOOD_NODES_MAX: usize = 200;
const MAX_ROUTERS: usize = 16;
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct DhtConfig {
    /// Testler için: loopback / özel ağ düğümlerine izin ver. Gerçek kullanımda false (yalnızca genel IP'ler; blocklist'e uy).
    pub allow_private: bool,
    pub blocklist: IpBlocklist,
    /// Tek bir sorgunun zaman aşımı (gerçekte ~2 sn; testte kısa).
    pub query_timeout: Duration,
}

// ============================================================================
// KRPC kodlama / çözme
// ============================================================================

#[derive(Debug, PartialEq)]
enum Krpc {
    Query {
        t: Vec<u8>,
        method: Vec<u8>,
        args: Dict,
    },
    Response {
        t: Vec<u8>,
        r: Dict,
    },
    Error {
        t: Vec<u8>,
        code: i64,
        msg: String,
    },
}

fn bytes(b: &[u8]) -> BValue {
    BValue::Bytes(b.to_vec())
}

fn message(t: &[u8], y: &[u8], body: Vec<(&[u8], BValue)>) -> Vec<u8> {
    let mut m = Dict::new();
    m.insert(b"t".to_vec(), bytes(t));
    m.insert(b"y".to_vec(), bytes(y));
    for (k, v) in body {
        m.insert(k.to_vec(), v);
    }
    encode_bencode(&BValue::Dict(m))
}

fn encode_query(t: &[u8], method: &[u8], args: Dict) -> Vec<u8> {
    message(
        t,
        b"q",
        vec![(b"q", bytes(method)), (b"a", BValue::Dict(args))],
    )
}

fn encode_response(t: &[u8], r: Dict) -> Vec<u8> {
    message(t, b"r", vec![(b"r", BValue::Dict(r))])
}

fn encode_error(t: &[u8], code: i64, msg: &str) -> Vec<u8> {
    let e = BValue::List(vec![BValue::Int(code), bytes(msg.as_bytes())]);
    message(t, b"e", vec![(b"e", e)])
}

/// Paketi çözer. Hata durumunda `Some(t)` dönerse paket bir sorguydu ve 203 ile yanıtlanabilir;
/// `None` ise sessizce yok sayılır.
fn parse_krpc(data: &[u8]) -> Result<Krpc, Option<Vec<u8>>> {
    let Ok(BValue::Dict(mut m)) = decode_bencode(data) else {
        return Err(None);
    };
    let t = match m.remove(b"t".as_slice()) {
        Some(BValue::Bytes(t)) if t.len() <= MAX_TID_LEN => t,
        _ => return Err(None),
    };
    let y = m
        .get(b"y".as_slice())
        .and_then(BValue::as_bytes)
        .map(<[u8]>::to_vec);
    match y.as_deref() {
        Some(b"q") => {
            let Some(BValue::Bytes(method)) = m.remove(b"q".as_slice()) else {
                return Err(Some(t));
            };
            let Some(BValue::Dict(args)) = m.remove(b"a".as_slice()) else {
                return Err(Some(t));
            };
            Ok(Krpc::Query { t, method, args })
        }
        Some(b"r") => match m.remove(b"r".as_slice()) {
            Some(BValue::Dict(r)) => Ok(Krpc::Response { t, r }),
            _ => Err(None),
        },
        Some(b"e") => {
            let list = m
                .get(b"e".as_slice())
                .and_then(BValue::as_list)
                .ok_or(None)?;
            let code = list.first().and_then(BValue::as_i64).unwrap_or(201);
            let msg = list.get(1).and_then(BValue::as_str).unwrap_or_default();
            Ok(Krpc::Error { t, code, msg })
        }
        _ => Err(None),
    }
}

fn id_from(v: Option<&BValue>) -> Option<NodeId> {
    v?.as_bytes()?.try_into().ok()
}

fn encode_compact_peer(a: SocketAddrV4) -> [u8; 6] {
    let mut out = [0u8; 6];
    out[..4].copy_from_slice(&a.ip().octets());
    out[4..].copy_from_slice(&a.port().to_be_bytes());
    out
}

fn decode_compact_peer(b: &[u8]) -> Option<SocketAddrV4> {
    let b: &[u8; 6] = b.try_into().ok()?;
    Some(SocketAddrV4::new(
        Ipv4Addr::new(b[0], b[1], b[2], b[3]),
        u16::from_be_bytes([b[4], b[5]]),
    ))
}

/// Sıkışık düğüm bilgisi: düğüm başına 20 bayt kimlik + 6 bayt adres.
fn encode_compact_nodes(nodes: &[(NodeId, SocketAddrV4)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nodes.len() * 26);
    for (id, addr) in nodes {
        out.extend_from_slice(id);
        out.extend_from_slice(&encode_compact_peer(*addr));
    }
    out
}

/// Sondaki eksik parça yok sayılır.
fn decode_compact_nodes(b: &[u8]) -> Vec<(NodeId, SocketAddrV4)> {
    let (chunks, _) = b.as_chunks::<26>();
    chunks
        .iter()
        .filter_map(|c| {
            let id: NodeId = c[..20].try_into().ok()?;
            Some((id, decode_compact_peer(&c[20..])?))
        })
        .collect()
}

fn xor(a: &NodeId, b: &NodeId) -> NodeId {
    let mut out = [0u8; 20];
    for (i, o) in out.iter_mut().enumerate() {
        *o = a[i] ^ b[i];
    }
    out
}

fn leading_zeros(d: &NodeId) -> usize {
    for (i, b) in d.iter().enumerate() {
        if *b != 0 {
            return i * 8 + b.leading_zeros() as usize;
        }
    }
    ID_BITS
}

fn make_token(secret: &[u8; 16], ip: Ipv4Addr) -> Vec<u8> {
    let mut buf = secret.to_vec();
    buf.extend_from_slice(&ip.octets());
    digest(&SHA1_FOR_LEGACY_USE_ONLY, &buf).as_ref().to_vec()
}

/// Bu adresle konuşulabilir mi (gelen paket kabulü ve giden sorgu için ortak denetim).
fn addr_allowed(cfg: &DhtConfig, addr: SocketAddrV4) -> bool {
    let ip = *addr.ip();
    if addr.port() == 0 || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
        return false;
    }
    if cfg.allow_private {
        !cfg.blocklist.is_blocked(IpAddr::V4(ip))
    } else {
        is_allowed_peer(IpAddr::V4(ip), &cfg.blocklist, false)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ============================================================================
// Yönlendirme tablosu
// ============================================================================

struct Node {
    id: NodeId,
    addr: SocketAddrV4,
    last_seen: Instant,
    /// 0: iyi (sorgumuza yanıt verdi). Yalnızca bize sorgu atan düğüm 1 ile başlar.
    fails: u8,
}

struct RoutingTable {
    own: NodeId,
    /// Kova i: bizimle en yüksek farklı biti i olan düğümler (0 en yakın).
    buckets: Vec<Vec<Node>>,
}

impl RoutingTable {
    fn new(own: NodeId) -> Self {
        Self {
            own,
            buckets: (0..ID_BITS).map(|_| Vec::new()).collect(),
        }
    }

    fn bucket_of(&self, id: &NodeId) -> Option<usize> {
        let lz = leading_zeros(&xor(&self.own, id));
        (lz < ID_BITS).then(|| ID_BITS - 1 - lz)
    }

    /// `verified`: düğüm sorgumuza yanıt verdi. Doğrulanmamış düğüm dolu kovada yer açtırmaz.
    fn insert(&mut self, id: NodeId, addr: SocketAddrV4, now: Instant, verified: bool) {
        let Some(bi) = self.bucket_of(&id) else {
            return;
        };
        // Aynı adres başka kimlikle duruyorsa eskisini at.
        for b in &mut self.buckets {
            b.retain(|n| n.addr != addr || n.id == id);
        }
        let bucket = &mut self.buckets[bi];
        if let Some(n) = bucket.iter_mut().find(|n| n.id == id) {
            n.addr = addr;
            n.last_seen = now;
            if verified {
                n.fails = 0;
            }
            return;
        }
        let node = Node {
            id,
            addr,
            last_seen: now,
            fails: u8::from(!verified),
        };
        if bucket.len() < K {
            bucket.push(node);
            return;
        }
        if !verified {
            return;
        }
        if let Some(worst) = bucket
            .iter_mut()
            .filter(|n| n.fails > 0)
            .max_by_key(|n| n.fails)
        {
            *worst = node;
        }
    }

    fn mark_failed(&mut self, addr: SocketAddrV4) {
        for b in &mut self.buckets {
            if let Some(n) = b.iter_mut().find(|n| n.addr == addr) {
                n.fails = n.fails.saturating_add(1);
                b.retain(|n| n.fails < MAX_FAILS);
                return;
            }
        }
    }

    fn closest(&self, target: &NodeId, n: usize) -> Vec<(NodeId, SocketAddrV4)> {
        let mut all: Vec<(NodeId, NodeId, SocketAddrV4)> = self
            .buckets
            .iter()
            .flatten()
            .map(|n| (xor(&n.id, target), n.id, n.addr))
            .collect();
        all.sort_unstable_by_key(|a| a.0);
        all.into_iter().take(n).map(|(_, id, a)| (id, a)).collect()
    }

    fn len(&self) -> usize {
        self.buckets.iter().map(Vec::len).sum()
    }

    fn good(&self, max: usize) -> Vec<SocketAddrV4> {
        let mut good: Vec<&Node> = self
            .buckets
            .iter()
            .flatten()
            .filter(|n| n.fails == 0)
            .collect();
        good.sort_by_key(|n| std::cmp::Reverse(n.last_seen));
        good.into_iter().take(max).map(|n| n.addr).collect()
    }
}

// ============================================================================
// Duyurulan eşler
// ============================================================================

#[derive(Default)]
struct PeerStore {
    map: HashMap<NodeId, Vec<(SocketAddrV4, Instant)>>,
}

impl PeerStore {
    fn add(&mut self, h: NodeId, peer: SocketAddrV4, now: Instant) {
        if !self.map.contains_key(&h) && self.map.len() >= MAX_HASHES {
            self.map.retain(|_, v| {
                v.retain(|(_, t)| now.duration_since(*t) < PEER_TTL);
                !v.is_empty()
            });
            if self.map.len() >= MAX_HASHES {
                // En uzun süredir duyurulmayan kaydı at.
                let oldest = self
                    .map
                    .iter()
                    .min_by_key(|(_, v)| v.iter().map(|(_, t)| *t).max())
                    .map(|(k, _)| *k);
                if let Some(k) = oldest {
                    self.map.remove(&k);
                }
            }
        }
        let list = self.map.entry(h).or_default();
        list.retain(|(_, t)| now.duration_since(*t) < PEER_TTL);
        if let Some(e) = list.iter_mut().find(|(a, _)| *a == peer) {
            e.1 = now;
            return;
        }
        if list.len() >= PEERS_PER_HASH
            && let Some(i) = list
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(i, _)| i)
        {
            list.remove(i);
        }
        list.push((peer, now));
    }

    /// Süresi dolmamış eşler, en yeniden eskiye.
    fn get(&mut self, h: &NodeId, now: Instant, max: usize) -> Vec<SocketAddrV4> {
        let Some(list) = self.map.get_mut(h) else {
            return Vec::new();
        };
        list.retain(|(_, t)| now.duration_since(*t) < PEER_TTL);
        if list.is_empty() {
            self.map.remove(h);
            return Vec::new();
        }
        let mut v = list.clone();
        v.sort_by_key(|e| std::cmp::Reverse(e.1));
        v.into_iter().take(max).map(|(a, _)| a).collect()
    }
}

// ============================================================================
// Düğüm durumu
// ============================================================================

struct State {
    table: RoutingTable,
    peers: PeerStore,
    secret: [u8; 16],
    prev_secret: [u8; 16],
    secret_at: Instant,
    rate: HashMap<Ipv4Addr, (Instant, u32)>,
}

impl State {
    fn rotate_secret(&mut self, now: Instant, rng: &SystemRandom) {
        if now.duration_since(self.secret_at) < SECRET_ROTATE {
            return;
        }
        let mut s = [0u8; 16];
        if rng.fill(&mut s).is_ok() {
            self.prev_secret = self.secret;
            self.secret = s;
            self.secret_at = now;
        }
    }

    fn token_ok(&self, ip: Ipv4Addr, token: &[u8]) -> bool {
        token == make_token(&self.secret, ip).as_slice()
            || token == make_token(&self.prev_secret, ip).as_slice()
    }

    /// IP başına saniyede en fazla `RATE_MAX` sorgu.
    fn rate_ok(&mut self, ip: Ipv4Addr, now: Instant) -> bool {
        if self.rate.len() >= RATE_TABLE_MAX {
            self.rate
                .retain(|_, (t, _)| now.duration_since(*t) < RATE_WINDOW);
            if self.rate.len() >= RATE_TABLE_MAX {
                self.rate.clear();
            }
        }
        let e = self.rate.entry(ip).or_insert((now, 0));
        if now.duration_since(e.0) >= RATE_WINDOW {
            *e = (now, 0);
        }
        e.1 = e.1.saturating_add(1);
        e.1 <= RATE_MAX
    }
}

struct Pending {
    addr: SocketAddrV4,
    /// `None`: karşı taraf hata iletisiyle yanıtladı.
    tx: oneshot::Sender<Option<Dict>>,
}

#[derive(Clone, Copy)]
enum Lookup {
    FindNode,
    GetPeers,
}

enum CandState {
    New,
    Asked,
    Done(Option<Vec<u8>>),
    Failed,
}

struct Cand {
    addr: SocketAddrV4,
    state: CandState,
}

struct LookupOut {
    peers: Vec<SocketAddrV4>,
    /// Yanıt veren en yakın düğümler ve verdikleri token.
    closest: Vec<(SocketAddrV4, Vec<u8>)>,
}

pub struct Dht {
    id: NodeId,
    local: SocketAddr,
    cfg: DhtConfig,
    rng: SystemRandom,
    socket: Mutex<Option<Arc<UdpSocket>>>,
    task: Mutex<Option<JoinHandle<()>>>,
    stopped: AtomicBool,
    next_tid: AtomicU16,
    pending: Mutex<HashMap<Vec<u8>, Pending>>,
    state: Mutex<State>,
}

impl Dht {
    /// UDP soketini bağlar ve gelen sorguları yanıtlayan arka plan görevini başlatır.
    pub async fn bind(addr: SocketAddr, cfg: DhtConfig) -> std::io::Result<Arc<Dht>> {
        Self::bind_on(addr, None, cfg).await
    }

    /// `iface` verilirse soket yalnızca o bağdaştırıcıdan gönderir ve alır.
    pub async fn bind_on(
        addr: SocketAddr,
        iface: Option<&str>,
        cfg: DhtConfig,
    ) -> std::io::Result<Arc<Dht>> {
        let udp = UdpSocket::bind(addr).await?;
        if let Some(i) = iface {
            crate::tcp::bind_udp_interface(&udp, i, addr.is_ipv6())?;
        }
        Self::start(Arc::new(udp), None, cfg)
    }

    /// Başka bir protokolün (uTP) soketini paylaşır: gönderim o soketten, gelen DHT
    /// paketleri `inbound` kanalından. Böylece DHT ile uTP aynı UDP portunda çalışır.
    pub fn bind_shared(
        sock: Arc<UdpSocket>,
        inbound: mpsc::Receiver<(Vec<u8>, SocketAddr)>,
        cfg: DhtConfig,
    ) -> std::io::Result<Arc<Dht>> {
        Self::start(sock, Some(inbound), cfg)
    }

    fn start(
        sock: Arc<UdpSocket>,
        inbound: Option<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
        cfg: DhtConfig,
    ) -> std::io::Result<Arc<Dht>> {
        let addr = sock.local_addr()?;
        if !addr.is_ipv4() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "DHT yalnızca IPv4 adresine bağlanabilir.",
            ));
        }
        let rng = SystemRandom::new();
        let rand_err = |_| std::io::Error::other("DHT için rastgele sayı üretilemedi.");
        let mut id = [0u8; 20];
        let mut secret = [0u8; 16];
        let mut prev_secret = [0u8; 16];
        let mut tid = [0u8; 2];
        rng.fill(&mut id).map_err(rand_err)?;
        rng.fill(&mut secret).map_err(rand_err)?;
        rng.fill(&mut prev_secret).map_err(rand_err)?;
        rng.fill(&mut tid).map_err(rand_err)?;

        let local = addr;
        let dht = Arc::new(Dht {
            id,
            local,
            cfg,
            rng,
            socket: Mutex::new(Some(sock.clone())),
            task: Mutex::new(None),
            stopped: AtomicBool::new(false),
            next_tid: AtomicU16::new(u16::from_be_bytes(tid)),
            pending: Mutex::new(HashMap::new()),
            state: Mutex::new(State {
                table: RoutingTable::new(id),
                peers: PeerStore::default(),
                secret,
                prev_secret,
                secret_at: Instant::now(),
                rate: HashMap::new(),
            }),
        });
        let handle = match inbound {
            None => tokio::spawn(recv_loop(sock, Arc::downgrade(&dht))),
            Some(rx) => tokio::spawn(shared_recv_loop(rx, sock, Arc::downgrade(&dht))),
        };
        *lock(&dht.task) = Some(handle);
        Ok(dht)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    pub fn node_id(&self) -> [u8; 20] {
        self.id
    }

    /// Bilinen bir düğümü ekler (ping atıp yanıt verirse yönlendirme tablosuna girer).
    pub async fn add_node(&self, addr: SocketAddr) {
        if let SocketAddr::V4(a) = addr {
            let _ = self.query(a, b"ping", Dict::new()).await;
        }
    }

    /// "host:port" biçimindeki önyükleme düğümlerini çözüp kendi kimliğimiz için find_node yapar.
    pub async fn bootstrap(&self, routers: &[String]) {
        let deadline = tokio::time::Instant::now() + LOOKUP_LIMIT;
        let mut addrs: Vec<SocketAddrV4> = Vec::new();
        for r in routers.iter().take(MAX_ROUTERS) {
            let Ok(Ok(found)) =
                tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host(r.as_str())).await
            else {
                continue;
            };
            for a in found {
                if let SocketAddr::V4(v4) = a
                    && self.allowed(v4)
                    && !addrs.contains(&v4)
                {
                    addrs.push(v4);
                }
            }
        }
        let asks = addrs.iter().map(|a| {
            let mut args = Dict::new();
            args.insert(b"target".to_vec(), bytes(&self.id));
            self.query(*a, b"find_node", args)
        });
        let replies = tokio::time::timeout_at(deadline, join_all(asks))
            .await
            .unwrap_or_default();
        let mut seeds = Vec::new();
        for r in replies.into_iter().flatten() {
            if let Some(n) = r.get(b"nodes".as_slice()).and_then(BValue::as_bytes) {
                seeds.extend(decode_compact_nodes(n));
            }
        }
        self.lookup(self.id, Lookup::FindNode, seeds, deadline)
            .await;
    }

    /// Yinelemeli get_peers araması (alpha=3, k=8; en yakın düğümlere doğru), bulunan eşleri döndürür;
    /// announce_port Some ise en yakın düğümlere aldığı token ile announce_peer gönderir.
    /// Toplam süre en fazla 15 sn ve 64 sorgu.
    pub async fn get_peers(
        &self,
        info_hash: [u8; 20],
        announce_port: Option<u16>,
    ) -> Vec<SocketAddr> {
        let deadline = tokio::time::Instant::now() + LOOKUP_LIMIT;
        let out = self
            .lookup(info_hash, Lookup::GetPeers, Vec::new(), deadline)
            .await;
        let mut seen: HashSet<SocketAddrV4> = out.peers.iter().copied().collect();
        let mut found = out.peers;
        // Bize doğrudan duyurulmuş eşler de sonuca girer.
        let own = lock(&self.state)
            .peers
            .get(&info_hash, Instant::now(), MAX_FOUND_PEERS);
        for p in own {
            if found.len() < MAX_FOUND_PEERS && self.allowed(p) && seen.insert(p) {
                found.push(p);
            }
        }
        if let Some(port) = announce_port.filter(|p| *p != 0)
            && !out.closest.is_empty()
        {
            let asks = out.closest.into_iter().map(|(addr, token)| {
                let mut args = Dict::new();
                args.insert(b"info_hash".to_vec(), bytes(&info_hash));
                args.insert(b"port".to_vec(), BValue::Int(i64::from(port)));
                args.insert(b"token".to_vec(), BValue::Bytes(token));
                args.insert(b"implied_port".to_vec(), BValue::Int(0));
                self.query(addr, b"announce_peer", args)
            });
            let _ = tokio::time::timeout_at(deadline, join_all(asks)).await;
        }
        found.into_iter().map(SocketAddr::V4).collect()
    }

    pub fn node_count(&self) -> usize {
        lock(&self.state).table.len()
    }

    /// Kalıcı saklama için iyi düğümlerin adresleri (en fazla 200, en son görülen önce).
    pub fn good_nodes(&self) -> Vec<SocketAddr> {
        lock(&self.state)
            .table
            .good(GOOD_NODES_MAX)
            .into_iter()
            .map(SocketAddr::V4)
            .collect()
    }

    /// Arka plan görevini durdurur, soketi bırakır. Bekleyen sorgular hemen boş döner.
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(h) = lock(&self.task).take() {
            h.abort();
        }
        lock(&self.socket).take();
        lock(&self.pending).clear();
    }

    fn allowed(&self, addr: SocketAddrV4) -> bool {
        addr_allowed(&self.cfg, addr)
    }

    /// Tek sorgu: yanıtın `r` sözlüğü ya da (zaman aşımı, hata, izin yok) `None`.
    async fn query(&self, addr: SocketAddrV4, method: &[u8], mut args: Dict) -> Option<Dict> {
        if self.stopped.load(Ordering::Acquire) || !self.allowed(addr) {
            return None;
        }
        let sock = lock(&self.socket).clone()?;
        args.insert(b"id".to_vec(), bytes(&self.id));
        let (tx, rx) = oneshot::channel();
        let t = {
            let mut p = lock(&self.pending);
            if p.len() >= MAX_PENDING {
                return None;
            }
            let t = loop {
                let t = self
                    .next_tid
                    .fetch_add(1, Ordering::Relaxed)
                    .to_be_bytes()
                    .to_vec();
                if !p.contains_key(&t) {
                    break t;
                }
            };
            p.insert(t.clone(), Pending { addr, tx });
            t
        };
        let msg = encode_query(&t, method, args);
        let sent = sock.send_to(&msg, SocketAddr::V4(addr)).await;
        drop(sock);
        if sent.is_err() {
            lock(&self.pending).remove(&t);
            return None;
        }
        match tokio::time::timeout(self.cfg.query_timeout, rx).await {
            Ok(Ok(Some(r))) => {
                let id = id_from(r.get(b"id".as_slice()))?;
                lock(&self.state)
                    .table
                    .insert(id, addr, Instant::now(), true);
                Some(r)
            }
            // Hata yanıtı ya da kapatma.
            Ok(_) => None,
            Err(_) => {
                lock(&self.pending).remove(&t);
                lock(&self.state).table.mark_failed(addr);
                None
            }
        }
    }

    fn add_cand(
        &self,
        short: &mut BTreeMap<NodeId, Cand>,
        seen: &mut HashSet<SocketAddrV4>,
        target: &NodeId,
        id: NodeId,
        addr: SocketAddrV4,
    ) {
        if id == self.id || !self.allowed(addr) || !seen.insert(addr) {
            return;
        }
        short.entry(xor(&id, target)).or_insert(Cand {
            addr,
            state: CandState::New,
        });
    }

    /// Yinelemeli Kademlia araması: en yakın k düğümün hepsi sorulana dek ilerler.
    async fn lookup(
        &self,
        target: NodeId,
        kind: Lookup,
        seeds: Vec<(NodeId, SocketAddrV4)>,
        deadline: tokio::time::Instant,
    ) -> LookupOut {
        let mut short: BTreeMap<NodeId, Cand> = BTreeMap::new();
        let mut seen: HashSet<SocketAddrV4> = HashSet::new();
        let from_table = lock(&self.state).table.closest(&target, K * 2);
        for (id, a) in from_table.into_iter().chain(seeds) {
            self.add_cand(&mut short, &mut seen, &target, id, a);
        }
        let mut peers = Vec::new();
        let mut peer_set = HashSet::new();
        let mut inflight = FuturesUnordered::new();
        let mut asked = 0usize;
        loop {
            while inflight.len() < ALPHA && asked < MAX_LOOKUP_QUERIES {
                let next = short
                    .iter()
                    .filter(|(_, c)| !matches!(c.state, CandState::Failed))
                    .take(K)
                    .find(|(_, c)| matches!(c.state, CandState::New))
                    .map(|(k, c)| (*k, c.addr));
                let Some((key, addr)) = next else {
                    break;
                };
                if let Some(c) = short.get_mut(&key) {
                    c.state = CandState::Asked;
                }
                asked += 1;
                let mut args = Dict::new();
                let method: &'static [u8] = match kind {
                    Lookup::FindNode => {
                        args.insert(b"target".to_vec(), bytes(&target));
                        b"find_node"
                    }
                    Lookup::GetPeers => {
                        args.insert(b"info_hash".to_vec(), bytes(&target));
                        b"get_peers"
                    }
                };
                inflight.push(async move { (key, self.query(addr, method, args).await) });
            }
            if inflight.is_empty() {
                break;
            }
            let Ok(Some((key, res))) = tokio::time::timeout_at(deadline, inflight.next()).await
            else {
                break;
            };
            let Some(r) = res else {
                if let Some(c) = short.get_mut(&key) {
                    c.state = CandState::Failed;
                }
                continue;
            };
            let token = r
                .get(b"token".as_slice())
                .and_then(BValue::as_bytes)
                .filter(|t| !t.is_empty() && t.len() <= MAX_TOKEN_LEN)
                .map(<[u8]>::to_vec);
            if let Some(c) = short.get_mut(&key) {
                c.state = CandState::Done(token);
            }
            if let Some(n) = r.get(b"nodes".as_slice()).and_then(BValue::as_bytes) {
                for (id, a) in decode_compact_nodes(n) {
                    self.add_cand(&mut short, &mut seen, &target, id, a);
                }
            }
            if matches!(kind, Lookup::GetPeers)
                && let Some(vals) = r.get(b"values".as_slice()).and_then(BValue::as_list)
            {
                for v in vals {
                    if let Some(p) = v.as_bytes().and_then(decode_compact_peer)
                        && peers.len() < MAX_FOUND_PEERS
                        && self.allowed(p)
                        && peer_set.insert(p)
                    {
                        peers.push(p);
                    }
                }
            }
            while short.len() > SHORTLIST_MAX {
                short.pop_last();
            }
        }
        let closest = short
            .values()
            .filter_map(|c| match &c.state {
                CandState::Done(Some(t)) => Some((c.addr, t.clone())),
                _ => None,
            })
            .take(K)
            .collect();
        LookupOut { peers, closest }
    }

    /// Gelen paketi işler; gönderilecek yanıt varsa döndürür.
    fn handle_packet(&self, data: &[u8], src: SocketAddrV4) -> Option<Vec<u8>> {
        if data.len() > MAX_PACKET || !self.allowed(src) {
            return None;
        }
        match parse_krpc(data) {
            Err(None) => None,
            Err(Some(t)) => self
                .rate_ok(src)
                .then(|| encode_error(&t, 203, "Protocol Error")),
            Ok(Krpc::Query { t, method, args }) => self
                .rate_ok(src)
                .then(|| self.answer_query(&t, &method, &args, src)),
            Ok(Krpc::Response { t, r }) => {
                self.deliver(&t, src, Some(r));
                None
            }
            Ok(Krpc::Error { t, code, msg }) => {
                log::debug!("DHT hata yanıtı {src}: {code} {msg}");
                self.deliver(&t, src, None);
                None
            }
        }
    }

    fn rate_ok(&self, src: SocketAddrV4) -> bool {
        // Yerel testlerde tüm düğümler aynı IP'den gelir; loopback sınırlanmaz.
        src.ip().is_loopback() || lock(&self.state).rate_ok(*src.ip(), Instant::now())
    }

    /// Yanıtı bekleyen sorguya iletir; işlem kimliği ve gönderen adres eşleşmeli.
    fn deliver(&self, t: &[u8], src: SocketAddrV4, reply: Option<Dict>) {
        let mut p = lock(&self.pending);
        if p.get(t).is_some_and(|e| e.addr == src)
            && let Some(e) = p.remove(t)
        {
            let _ = e.tx.send(reply);
        }
    }

    fn answer_query(&self, t: &[u8], method: &[u8], args: &Dict, src: SocketAddrV4) -> Vec<u8> {
        let protocol_error = || encode_error(t, 203, "Protocol Error");
        let Some(qid) = id_from(args.get(b"id".as_slice())) else {
            return protocol_error();
        };
        let read_only = args.get(b"ro".as_slice()).and_then(BValue::as_i64) == Some(1);
        let now = Instant::now();
        let mut st = lock(&self.state);
        if !read_only {
            st.table.insert(qid, src, now, false);
        }
        let mut r = Dict::new();
        r.insert(b"id".to_vec(), bytes(&self.id));
        match method {
            b"ping" => {}
            b"find_node" => {
                let Some(target) = id_from(args.get(b"target".as_slice())) else {
                    return protocol_error();
                };
                let nodes = st.table.closest(&target, K);
                r.insert(
                    b"nodes".to_vec(),
                    BValue::Bytes(encode_compact_nodes(&nodes)),
                );
            }
            b"get_peers" => {
                let Some(h) = id_from(args.get(b"info_hash".as_slice())) else {
                    return protocol_error();
                };
                st.rotate_secret(now, &self.rng);
                let token = make_token(&st.secret, *src.ip());
                r.insert(b"token".to_vec(), BValue::Bytes(token));
                let peers = st.peers.get(&h, now, VALUES_PER_REPLY);
                if peers.is_empty() {
                    let nodes = st.table.closest(&h, K);
                    r.insert(
                        b"nodes".to_vec(),
                        BValue::Bytes(encode_compact_nodes(&nodes)),
                    );
                } else {
                    let values = peers
                        .into_iter()
                        .map(|p| bytes(&encode_compact_peer(p)))
                        .collect();
                    r.insert(b"values".to_vec(), BValue::List(values));
                }
            }
            b"announce_peer" => {
                let Some(h) = id_from(args.get(b"info_hash".as_slice())) else {
                    return protocol_error();
                };
                let token = args
                    .get(b"token".as_slice())
                    .and_then(BValue::as_bytes)
                    .unwrap_or_default();
                st.rotate_secret(now, &self.rng);
                if !st.token_ok(*src.ip(), token) {
                    return encode_error(t, 203, "Bad token");
                }
                let implied = args
                    .get(b"implied_port".as_slice())
                    .and_then(BValue::as_i64)
                    == Some(1);
                let port = if implied {
                    src.port()
                } else {
                    args.get(b"port".as_slice())
                        .and_then(BValue::as_i64)
                        .and_then(|p| u16::try_from(p).ok())
                        .unwrap_or(0)
                };
                if port == 0 {
                    return encode_error(t, 203, "Bad port");
                }
                st.peers.add(h, SocketAddrV4::new(*src.ip(), port), now);
            }
            _ => return encode_error(t, 204, "Method Unknown"),
        }
        encode_response(t, r)
    }

    #[cfg(test)]
    fn task_finished(&self) -> bool {
        lock(&self.task)
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Dht {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Arka plan görevi: soketi okur, sorguları yanıtlar, yanıtları bekleyenlere dağıtır.
/// `Dht`'yi zayıf tutar; düğüm bırakılınca ya da kapatılınca biter.
async fn recv_loop(sock: Arc<UdpSocket>, weak: Weak<Dht>) {
    let mut buf = vec![0u8; MAX_PACKET + 1];
    loop {
        let res = sock.recv_from(&mut buf).await;
        let Some(dht) = weak.upgrade() else {
            break;
        };
        if dht.stopped.load(Ordering::Acquire) {
            break;
        }
        let (n, src) = match res {
            Ok(x) => x,
            Err(_) => {
                // Ör. Windows'ta ICMP "port kapalı" bildirimi; döngü dönmeye devam eder.
                drop(dht);
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            }
        };
        let SocketAddr::V4(src) = src else {
            continue;
        };
        let reply = dht.handle_packet(&buf[..n], src);
        drop(dht);
        if let Some(reply) = reply {
            let _ = sock.send_to(&reply, SocketAddr::V4(src)).await;
        }
    }
}

/// Paylaşılan soketin DHT payı: paketler kanaldan gelir, yanıtlar aynı soketten gider.
async fn shared_recv_loop(
    mut rx: mpsc::Receiver<(Vec<u8>, SocketAddr)>,
    sock: Arc<UdpSocket>,
    weak: Weak<Dht>,
) {
    while let Some((data, src)) = rx.recv().await {
        let Some(dht) = weak.upgrade() else {
            break;
        };
        if dht.stopped.load(Ordering::Acquire) {
            break;
        }
        let SocketAddr::V4(src) = src else {
            continue;
        };
        let reply = dht.handle_packet(&data, src);
        drop(dht);
        if let Some(reply) = reply {
            let _ = sock.send_to(&reply, SocketAddr::V4(src)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg(allow_private: bool) -> DhtConfig {
        DhtConfig {
            allow_private,
            blocklist: IpBlocklist::default(),
            query_timeout: Duration::from_millis(300),
        }
    }

    async fn node() -> Arc<Dht> {
        Dht::bind("127.0.0.1:0".parse().unwrap(), test_cfg(true))
            .await
            .unwrap()
    }

    async fn client() -> UdpSocket {
        UdpSocket::bind("127.0.0.1:0").await.unwrap()
    }

    /// Ham istemciyle bir ileti gönderip yanıtını bekler.
    async fn exchange(sock: &UdpSocket, to: SocketAddr, msg: &[u8]) -> Option<Krpc> {
        sock.send_to(msg, to).await.unwrap();
        let mut buf = [0u8; 2048];
        match tokio::time::timeout(Duration::from_millis(400), sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => parse_krpc(&buf[..n]).ok(),
            _ => None,
        }
    }

    fn args(pairs: &[(&[u8], BValue)]) -> Dict {
        pairs.iter().map(|(k, v)| (k.to_vec(), v.clone())).collect()
    }

    #[test]
    fn krpc_kodlama_cozme() {
        // BEP 5 örnekleri bayt bayt.
        let ping = encode_query(
            b"aa",
            b"ping",
            args(&[(b"id", bytes(b"abcdefghij0123456789"))]),
        );
        assert_eq!(
            ping,
            b"d1:ad2:id20:abcdefghij0123456789e1:q4:ping1:t2:aa1:y1:qe"
        );
        match parse_krpc(&ping).unwrap() {
            Krpc::Query { t, method, args } => {
                assert_eq!(t, b"aa");
                assert_eq!(method, b"ping");
                assert_eq!(
                    id_from(args.get(b"id".as_slice())).unwrap(),
                    *b"abcdefghij0123456789"
                );
            }
            other => panic!("beklenmeyen: {other:?}"),
        }
        let resp = encode_response(b"aa", args(&[(b"id", bytes(b"mnopqrstuvwxyz123456"))]));
        assert_eq!(resp, b"d1:rd2:id20:mnopqrstuvwxyz123456e1:t2:aa1:y1:re");
        assert!(matches!(parse_krpc(&resp), Ok(Krpc::Response { .. })));
        let err = encode_error(b"aa", 201, "A Generic Error Ocurred");
        assert_eq!(err, b"d1:eli201e23:A Generic Error Ocurrede1:t2:aa1:y1:ee");
        assert_eq!(
            parse_krpc(&err).unwrap(),
            Krpc::Error {
                t: b"aa".to_vec(),
                code: 201,
                msg: "A Generic Error Ocurred".into()
            }
        );

        // Sıkışık düğüm ve eş bilgisi gidiş-dönüş.
        let nodes = vec![
            (
                [1u8; 20],
                SocketAddrV4::new(Ipv4Addr::new(1, 2, 3, 4), 6881),
            ),
            (
                [2u8; 20],
                SocketAddrV4::new(Ipv4Addr::new(5, 6, 7, 8), 65535),
            ),
        ];
        let mut enc = encode_compact_nodes(&nodes);
        assert_eq!(enc.len(), 52);
        enc.extend_from_slice(&[9, 9, 9]); // eksik kuyruk yok sayılır
        assert_eq!(decode_compact_nodes(&enc), nodes);
        let p = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 5555);
        assert_eq!(decode_compact_peer(&encode_compact_peer(p)), Some(p));
        assert_eq!(decode_compact_peer(&[1, 2, 3]), None);

        // Bozuk paketler.
        assert_eq!(parse_krpc(b"cop"), Err(None));
        assert_eq!(parse_krpc(b"d1:t2:aa1:y1:qe"), Err(Some(b"aa".to_vec())));
        assert_eq!(parse_krpc(b"d1:y1:qe"), Err(None));
    }

    #[test]
    fn yonlendirme_tablosu_sinirli_ve_kotu_dugum_cikar() {
        let own = [0u8; 20];
        let mut t = RoutingTable::new(own);
        let now = Instant::now();
        // Hepsi en uzak kovaya düşer (ilk bit 1).
        for i in 0..20u8 {
            let mut id = [0u8; 20];
            id[0] = 0x80;
            id[19] = i;
            t.insert(
                id,
                SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, i), 1000),
                now,
                true,
            );
        }
        assert_eq!(t.len(), K);
        t.insert(
            own,
            SocketAddrV4::new(Ipv4Addr::new(2, 2, 2, 2), 1),
            now,
            true,
        );
        assert_eq!(t.len(), K, "kendi kimliğimiz eklenmez");
        let victim = SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 0), 1000);
        t.mark_failed(victim);
        // Doğrulanmamış düğüm yer açtıramaz, doğrulanmış açtırır.
        let mut id = [0u8; 20];
        id[0] = 0x81;
        let newcomer = SocketAddrV4::new(Ipv4Addr::new(3, 3, 3, 3), 1);
        t.insert(id, newcomer, now, false);
        assert!(!t.good(100).contains(&newcomer));
        t.insert(id, newcomer, now, true);
        assert!(t.good(100).contains(&newcomer));
        assert_eq!(t.len(), K);
        // Art arda yanıtsız düğüm çıkar.
        let a = SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 5), 1000);
        for _ in 0..MAX_FAILS {
            t.mark_failed(a);
        }
        assert_eq!(t.len(), K - 1);
    }

    #[test]
    fn token_doner_ve_bir_oncekini_kabul_eder() {
        let rng = SystemRandom::new();
        let start = Instant::now();
        let mut st = State {
            table: RoutingTable::new([0; 20]),
            peers: PeerStore::default(),
            secret: [1; 16],
            prev_secret: [2; 16],
            secret_at: start,
            rate: HashMap::new(),
        };
        let ip = Ipv4Addr::new(8, 8, 8, 8);
        let tok = make_token(&st.secret, ip);
        assert!(st.token_ok(ip, &tok));
        assert!(
            !st.token_ok(Ipv4Addr::new(8, 8, 4, 4), &tok),
            "token IP'ye bağlı"
        );
        st.rotate_secret(start + Duration::from_secs(301), &rng);
        assert!(st.token_ok(ip, &tok), "bir önceki gizli kabul edilir");
        st.rotate_secret(start + Duration::from_secs(602), &rng);
        assert!(!st.token_ok(ip, &tok));

        // IP başına hız sınırı.
        let now = Instant::now();
        let ok = (0..RATE_MAX + 5).filter(|_| st.rate_ok(ip, now)).count();
        assert_eq!(ok, RATE_MAX as usize);
        assert!(st.rate_ok(ip, now + RATE_WINDOW));
    }

    #[test]
    fn es_deposu_sinirli_ve_eskiler_dusar() {
        let mut s = PeerStore::default();
        let h = [7u8; 20];
        let start = Instant::now();
        for i in 0..150u16 {
            s.add(
                h,
                SocketAddrV4::new(Ipv4Addr::new(1, 2, 3, 4), 1000 + i),
                start,
            );
        }
        assert_eq!(s.map[&h].len(), PEERS_PER_HASH);
        assert_eq!(s.get(&h, start, 1000).len(), PEERS_PER_HASH);
        assert!(s.get(&h, start + PEER_TTL, 1000).is_empty());
        assert!(s.map.is_empty());
    }

    #[test]
    fn genel_olmayan_adresler_ayiklanir() {
        let mut cfg = test_cfg(false);
        let lo = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 6881);
        let lan = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 2), 6881);
        let public = SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), 6881);
        assert!(!addr_allowed(&cfg, lo));
        assert!(!addr_allowed(&cfg, lan));
        assert!(addr_allowed(&cfg, public));
        assert!(!addr_allowed(
            &cfg,
            SocketAddrV4::new(Ipv4Addr::new(8, 8, 8, 8), 0)
        ));
        cfg.blocklist = IpBlocklist::parse("8.8.8.0/24");
        assert!(!addr_allowed(&cfg, public));
        let open = test_cfg(true);
        assert!(addr_allowed(&open, lo));
        assert!(!addr_allowed(
            &open,
            SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 1)
        ));
    }

    #[tokio::test]
    async fn iki_dugum_birbirini_gorur() {
        let a = node().await;
        let b = node().await;
        a.add_node(b.local_addr()).await;
        assert!(a.node_count() >= 1);
        assert!(b.node_count() >= 1);
        assert_eq!(a.good_nodes(), vec![b.local_addr()]);
        assert_ne!(a.node_id(), b.node_id());
    }

    #[tokio::test]
    async fn kucuk_agda_duyuru_bulunur() {
        let root = node().await;
        let router = vec![format!("127.0.0.1:{}", root.local_addr().port())];
        let mut nodes = vec![root.clone()];
        for _ in 0..7 {
            let n = node().await;
            n.bootstrap(&router).await;
            nodes.push(n);
        }
        for n in &nodes {
            assert!(n.node_count() >= 3, "tablo çok küçük: {}", n.node_count());
        }
        let h = [0x42u8; 20];
        let first = nodes[3].get_peers(h, Some(5555)).await;
        assert!(first.is_empty());
        let want: SocketAddr = "127.0.0.1:5555".parse().unwrap();
        let found = nodes[6].get_peers(h, None).await;
        assert!(found.contains(&want), "bulunamadı: {found:?}");

        // Duyuruyu almamış yeni düğüm ağdan bulur (yalnızca kendi deposundan değil).
        let late = node().await;
        late.bootstrap(&router).await;
        let found = late.get_peers(h, None).await;
        assert!(found.contains(&want), "geç düğüm bulamadı: {found:?}");
    }

    #[tokio::test]
    async fn gecersiz_token_reddedilir() {
        let n = node().await;
        let c = client().await;
        let to = n.local_addr();
        let h = bytes(&[9u8; 20]);
        let my_id = bytes(&[3u8; 20]);
        let gp = encode_query(
            b"g1",
            b"get_peers",
            args(&[(b"id", my_id.clone()), (b"info_hash", h.clone())]),
        );
        let Some(Krpc::Response { r, .. }) = exchange(&c, to, &gp).await else {
            panic!("get_peers yanıtı yok");
        };
        let token = r.get(b"token".as_slice()).unwrap().clone();
        assert!(r.contains_key(b"nodes".as_slice()));
        assert!(!r.contains_key(b"values".as_slice()));

        let bad = encode_query(
            b"a1",
            b"announce_peer",
            args(&[
                (b"id", my_id.clone()),
                (b"info_hash", h.clone()),
                (b"port", BValue::Int(7777)),
                (b"token", bytes(b"sahte")),
            ]),
        );
        match exchange(&c, to, &bad).await {
            Some(Krpc::Error { t, code, .. }) => {
                assert_eq!(t, b"a1");
                assert_eq!(code, 203);
            }
            other => panic!("hata bekleniyordu: {other:?}"),
        }
        let Some(Krpc::Response { r, .. }) = exchange(&c, to, &gp).await else {
            panic!("get_peers yanıtı yok");
        };
        assert!(!r.contains_key(b"values".as_slice()), "eş eklenmemeli");

        // Geçerli token + implied_port: kaynak port kullanılır.
        let good = encode_query(
            b"a2",
            b"announce_peer",
            args(&[
                (b"id", my_id.clone()),
                (b"info_hash", h.clone()),
                (b"port", BValue::Int(7777)),
                (b"implied_port", BValue::Int(1)),
                (b"token", token),
            ]),
        );
        assert!(matches!(
            exchange(&c, to, &good).await,
            Some(Krpc::Response { .. })
        ));
        let Some(Krpc::Response { r, .. }) = exchange(&c, to, &gp).await else {
            panic!("get_peers yanıtı yok");
        };
        let vals = r
            .get(b"values".as_slice())
            .and_then(BValue::as_list)
            .unwrap();
        let SocketAddr::V4(me) = c.local_addr().unwrap() else {
            unreachable!()
        };
        assert_eq!(vals.len(), 1);
        assert_eq!(decode_compact_peer(vals[0].as_bytes().unwrap()), Some(me));
    }

    #[tokio::test]
    async fn ozel_adreslere_izin_yoksa_konusmaz() {
        let strict = Dht::bind("127.0.0.1:0".parse().unwrap(), test_cfg(false))
            .await
            .unwrap();
        let open = node().await;
        let c = client().await;
        let ping = encode_query(b"p1", b"ping", args(&[(b"id", bytes(&[5u8; 20]))]));
        assert!(exchange(&c, strict.local_addr(), &ping).await.is_none());

        strict.add_node(open.local_addr()).await;
        assert_eq!(strict.node_count(), 0);
        assert_eq!(open.node_count(), 0, "sorgu gönderilmemeli");
        assert!(strict.get_peers([1; 20], Some(1234)).await.is_empty());
        strict
            .bootstrap(&[format!("127.0.0.1:{}", open.local_addr().port())])
            .await;
        assert_eq!(open.node_count(), 0);

        open.add_node(strict.local_addr()).await;
        assert_eq!(open.node_count(), 0);
        assert_eq!(strict.node_count(), 0);
    }

    #[tokio::test]
    async fn bozuk_paket_dugumu_cokertmez() {
        let n = node().await;
        let c = client().await;
        let to = n.local_addr();
        c.send_to(b"\xff\x00cop", to).await.unwrap();
        c.send_to(&vec![b'd'; 4000], to).await.unwrap();
        c.send_to(&vec![b'l'; 1400], to).await.unwrap();
        c.send_to(b"d1:rd2:id20:mnopqrstuvwxyz123456e1:t2:zz1:y1:re", to)
            .await
            .unwrap();
        // Kimliği bozuk sorgu: 203.
        let bad_id = encode_query(b"b1", b"ping", args(&[(b"id", bytes(b"kisa"))]));
        assert!(matches!(
            exchange(&c, to, &bad_id).await,
            Some(Krpc::Error { code: 203, .. })
        ));
        // Bilinmeyen yöntem: 204.
        let unknown = encode_query(b"b2", b"vote", args(&[(b"id", bytes(&[4u8; 20]))]));
        assert!(matches!(
            exchange(&c, to, &unknown).await,
            Some(Krpc::Error { code: 204, .. })
        ));
        let ping = encode_query(b"b3", b"ping", args(&[(b"id", bytes(&[4u8; 20]))]));
        match exchange(&c, to, &ping).await {
            Some(Krpc::Response { t, r }) => {
                assert_eq!(t, b"b3");
                assert_eq!(id_from(r.get(b"id".as_slice())), Some(n.node_id()));
            }
            other => panic!("ping yanıtı yok: {other:?}"),
        }
    }

    #[tokio::test]
    async fn kapatma_gorevi_durdurur() {
        let n = node().await;
        let addr = n.local_addr();
        assert!(!n.task_finished());
        n.shutdown();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(n.task_finished());
        // Soket bırakıldı: aynı port yeniden bağlanabilir.
        let again = UdpSocket::bind(addr).await;
        assert!(again.is_ok(), "soket bırakılmadı: {again:?}");
        drop(again);
        let other = node().await;
        other.add_node(addr).await;
        assert_eq!(other.node_count(), 0);
        assert!(n.get_peers([1; 20], None).await.is_empty());
    }

    #[tokio::test]
    async fn gelecekler_send() {
        fn is_send<T: Send>(_: T) {}
        let n = node().await;
        is_send(n.get_peers([0; 20], Some(1)));
        is_send(n.bootstrap(&[]));
        is_send(n.add_node(n.local_addr()));
    }
}
