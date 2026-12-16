//! uTP (BEP 29): BitTorrent'in UDP üstündeki güvenilir, gecikmeye duyarlı taşıması.
//!
//! - 20 baytlık başlık, `ST_DATA` / `ST_FIN` / `ST_STATE` / `ST_RESET` / `ST_SYN`.
//! - Yeniden gönderim (RTO, üç yinelenen onayda hızlı yeniden gönderim), seçici onay
//!   (eklenti 1) hem okunur hem gönderilir; sıra dışı gelen paketler tamponlanır.
//! - LEDBAT tıkanıklık denetimi: tek yönlü kuyruk gecikmesi 100 ms hedefin altındayken
//!   pencere büyür, üstündeyken küçülür; ev bağlantısını tıkamadan paylaşmanın nedeni budur.
//! - Bir UDP soketi tüm bağlantılar içindir; uTP olmayan paketler (DHT'nin bencode'u)
//!   ayrı bir kanala yönlendirilir, böylece DHT ile aynı portu paylaşır.
//!
//! Uygulamaya her bağlantı bir `DuplexStream` ucu olarak verilir (`AsyncRead + AsyncWrite`).
//! Kapanış: uygulama yazma ucunu kapatınca FIN gider; karşı taraf FIN gönderince okuma ucu
//! dosya sonu verir. Bağlantı koparsa (zaman aşımı, RESET) okuma dosya sonu, yazma hata verir.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom as _, SystemRandom};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

const ST_DATA: u8 = 0;
const ST_FIN: u8 = 1;
const ST_STATE: u8 = 2;
const ST_RESET: u8 = 3;
const ST_SYN: u8 = 4;
const VERSION: u8 = 1;
const HEADER: usize = 20;
const EXT_SACK: u8 = 1;

/// Bir pakette en çok bu kadar veri (UDP yükü 1400 baytın altında kalsın, parçalanmasın).
pub const MAX_PAYLOAD: usize = 1360;
/// LEDBAT hedef kuyruk gecikmesi.
const TARGET_DELAY_US: f64 = 100_000.0;
/// RTT başına en çok pencere büyümesi (libutp ile aynı).
const MAX_CWND_INCREASE_PER_RTT: f64 = 3000.0;
const MIN_CWND: f64 = (2 * MAX_PAYLOAD) as f64;
/// Seçici onay maskesi bütün pencereyi kapsasın (252 bayt = 2016 paket).
const MAX_CWND: f64 = (2 * 1024 * 1024) as f64;
const SACK_MAX_BYTES: usize = 252;
/// Duyurulan alma penceresi.
const RECV_WINDOW: usize = 1024 * 1024;
/// Uygulamadan okunup henüz onaylanmamış en çok veri.
const SEND_BUFFER: usize = 1024 * 1024;
/// Uygulama ile görev arasındaki çift yönlü tampon.
const DUPLEX_BUF: usize = 256 * 1024;
const INITIAL_RTO: Duration = Duration::from_millis(1000);
const MIN_RTO: Duration = Duration::from_millis(500);
const MAX_RTO: Duration = Duration::from_secs(8);
/// Bir paket bu kadar kez gönderilip onaylanmazsa bağlantı kopmuş sayılır.
const MAX_TRANSMITS: u32 = 8;
const MAX_SYN_TRANSMITS: u32 = 4;
/// Bu süre hiç paket gelmezse bağlantı kopmuş sayılır.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Boşta bağlantıyı (ve NAT eşlemesini) canlı tutan boş onay aralığı.
const KEEPALIVE: Duration = Duration::from_secs(29);
/// Sıra dışı tamponlanabilecek en uzak paket.
const REORDER_LIMIT: u16 = 2000;
/// İki yönde de FIN sonrası en çok bekleme.
const LINGER: Duration = Duration::from_secs(10);

// ============================================================================
// Paket biçimi
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
    ty: u8,
    conn_id: u16,
    ts: u32,
    ts_diff: u32,
    wnd: u32,
    seq: u16,
    ack: u16,
}

#[derive(Debug)]
struct Packet {
    h: Header,
    /// Seçici onay bit maskesi (`ack + 2`'den başlar).
    sack: Option<Vec<u8>>,
    payload: Vec<u8>,
}

/// İlk bayt uTP sürüm 1 ve geçerli bir tür mü? (DHT paketleri `d` ile başlar.)
pub fn looks_like_utp(buf: &[u8]) -> bool {
    buf.len() >= HEADER && buf[0] & 0x0f == VERSION && buf[0] >> 4 <= ST_SYN
}

fn parse(buf: &[u8]) -> Option<Packet> {
    if !looks_like_utp(buf) {
        return None;
    }
    let be16 = |i: usize| u16::from_be_bytes([buf[i], buf[i + 1]]);
    let be32 = |i: usize| u32::from_be_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
    let h = Header {
        ty: buf[0] >> 4,
        conn_id: be16(2),
        ts: be32(4),
        ts_diff: be32(8),
        wnd: be32(12),
        seq: be16(16),
        ack: be16(18),
    };
    let mut ext = buf[1];
    let mut i = HEADER;
    let mut sack = None;
    while ext != 0 {
        if i + 2 > buf.len() {
            return None;
        }
        let next = buf[i];
        let len = buf[i + 1] as usize;
        i += 2;
        if i + len > buf.len() {
            return None;
        }
        if ext == EXT_SACK {
            sack = Some(buf[i..i + len].to_vec());
        }
        i += len;
        ext = next;
    }
    Some(Packet {
        h,
        sack,
        payload: buf[i..].to_vec(),
    })
}

fn encode(h: &Header, sack: Option<&[u8]>, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + 2 + sack.map_or(0, <[u8]>::len) + payload.len());
    out.push((h.ty << 4) | VERSION);
    out.push(if sack.is_some() { EXT_SACK } else { 0 });
    out.extend_from_slice(&h.conn_id.to_be_bytes());
    out.extend_from_slice(&h.ts.to_be_bytes());
    out.extend_from_slice(&h.ts_diff.to_be_bytes());
    out.extend_from_slice(&h.wnd.to_be_bytes());
    out.extend_from_slice(&h.seq.to_be_bytes());
    out.extend_from_slice(&h.ack.to_be_bytes());
    if let Some(s) = sack {
        out.push(0);
        out.push(s.len() as u8);
        out.extend_from_slice(s);
    }
    out.extend_from_slice(payload);
    out
}

/// 16 bitlik sıra numaralarında sarmalı "a, b'den önce mi".
fn seq_lt(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) < 0
}

fn seq_le(a: u16, b: u16) -> bool {
    a == b || seq_lt(a, b)
}

// ============================================================================
// Soket ve çoğullayıcı
// ============================================================================

/// Ham UDP paketi ve gönderen (uTP olmayan paketler için).
pub type Datagram = (Vec<u8>, SocketAddr);

struct Mux {
    sock: Arc<UdpSocket>,
    epoch: Instant,
    /// (karşı adres, bizim aldığımız bağlantı kimliği) → bağlantı görevi.
    conns: Mutex<HashMap<(SocketAddr, u16), mpsc::Sender<Packet>>>,
    accept: Mutex<Option<mpsc::Sender<(DuplexStream, SocketAddr)>>>,
    /// uTP olmayan paketler (DHT).
    other: Mutex<Option<mpsc::Sender<Datagram>>>,
    recv_task: Mutex<Option<AbortHandle>>,
    rng: SystemRandom,
    /// Test: her n. veri paketini düşür (0: kapalı).
    drop_every: AtomicU32,
    sent_data: AtomicU32,
}

impl Mux {
    fn now_us(&self) -> u32 {
        self.epoch.elapsed().as_micros() as u32
    }

    fn random_u16(&self) -> u16 {
        let mut b = [0u8; 2];
        let _ = self.rng.fill(&mut b);
        u16::from_be_bytes(b)
    }

    async fn send(&self, to: SocketAddr, bytes: &[u8], is_data: bool) {
        if is_data {
            let n = self.drop_every.load(Ordering::Relaxed);
            let k = self.sent_data.fetch_add(1, Ordering::Relaxed) + 1;
            if n > 0 && k.is_multiple_of(n) {
                return;
            }
        }
        let _ = self.sock.send_to(bytes, to).await;
    }

    async fn reset(&self, to: SocketAddr, conn_id: u16, ack: u16) {
        let h = Header {
            ty: ST_RESET,
            conn_id,
            ts: self.now_us(),
            ts_diff: 0,
            wnd: 0,
            seq: self.random_u16(),
            ack,
        };
        self.send(to, &encode(&h, None, &[]), false).await;
    }
}

impl Drop for Mux {
    fn drop(&mut self) {
        if let Some(h) = self.recv_task.lock().unwrap().take() {
            h.abort();
        }
    }
}

/// Tüm uTP bağlantılarının paylaştığı UDP soketi.
#[derive(Clone)]
pub struct UtpSocket {
    mux: Arc<Mux>,
}

impl UtpSocket {
    pub async fn bind(addr: SocketAddr) -> io::Result<UtpSocket> {
        Self::bind_on(addr, None).await
    }

    /// `iface` verilirse soket yalnızca o bağdaştırıcıdan gönderir ve alır.
    pub async fn bind_on(addr: SocketAddr, iface: Option<&str>) -> io::Result<UtpSocket> {
        let udp = UdpSocket::bind(addr).await?;
        if let Some(i) = iface {
            crate::tcp::bind_udp_interface(&udp, i, addr.is_ipv6())?;
        }
        let sock = Arc::new(udp);
        let mux = Arc::new(Mux {
            sock: sock.clone(),
            epoch: Instant::now(),
            conns: Mutex::new(HashMap::new()),
            accept: Mutex::new(None),
            other: Mutex::new(None),
            recv_task: Mutex::new(None),
            rng: SystemRandom::new(),
            drop_every: AtomicU32::new(0),
            sent_data: AtomicU32::new(0),
        });
        let h = tokio::spawn(recv_loop(sock, Arc::downgrade(&mux)));
        *mux.recv_task.lock().unwrap() = Some(h.abort_handle());
        Ok(UtpSocket { mux })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.mux.sock.local_addr()
    }

    /// Aynı soketi paylaşan başka protokol (DHT) gönderim için bunu kullanır.
    pub fn udp(&self) -> Arc<UdpSocket> {
        self.mux.sock.clone()
    }

    /// uTP olmayan paketleri (DHT) bundan sonra bu kanala verir; öncekinin yerini alır.
    pub fn route_other(&self) -> mpsc::Receiver<Datagram> {
        let (tx, rx) = mpsc::channel(1024);
        *self.mux.other.lock().unwrap() = Some(tx);
        rx
    }

    /// Gelen bağlantıları kabul etmeye başlar; alıcı bırakılınca gelen SYN'ler RESET alır.
    pub fn listen(&self) -> mpsc::Receiver<(DuplexStream, SocketAddr)> {
        let (tx, rx) = mpsc::channel(64);
        *self.mux.accept.lock().unwrap() = Some(tx);
        rx
    }

    /// Test: her `n`. veri paketini düşürür (kayıp benzetimi; 0 kapatır).
    #[doc(hidden)]
    pub fn set_drop_every(&self, n: u32) {
        self.mux.drop_every.store(n, Ordering::Relaxed);
    }

    pub fn active_connections(&self) -> usize {
        self.mux.conns.lock().unwrap().len()
    }

    /// Karşı tarafa bağlanır; SYN'e yanıt gelmezse (yaklaşık 1+2+4 sn) hata döner.
    pub async fn connect(&self, to: SocketAddr) -> io::Result<DuplexStream> {
        let mux = self.mux.clone();
        let (recv_id, rx) = {
            let mut conns = mux.conns.lock().unwrap();
            let mut id = mux.random_u16();
            while conns.contains_key(&(to, id)) || conns.contains_key(&(to, id.wrapping_add(1))) {
                id = mux.random_u16();
            }
            let (tx, rx) = mpsc::channel(1024);
            conns.insert((to, id), tx);
            (id, rx)
        };
        let (app, task_end) = tokio::io::duplex(DUPLEX_BUF);
        let (ready_tx, ready_rx) = oneshot::channel();
        let mut c = Conn::new(mux, to, recv_id, recv_id.wrapping_add(1), 1, 0);
        c.state = State::SynSent;
        c.ready = Some(ready_tx);
        c.queue_packet(ST_SYN, Vec::new());
        tokio::spawn(c.run(rx, task_end));
        match ready_rx.await {
            Ok(Ok(())) => Ok(app),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "uTP bağlantısı kurulamadı",
            )),
        }
    }
}

async fn recv_loop(sock: Arc<UdpSocket>, weak: Weak<Mux>) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let res = sock.recv_from(&mut buf).await;
        let Some(mux) = weak.upgrade() else {
            return;
        };
        let (n, from) = match res {
            Ok(x) => x,
            Err(_) => {
                // Windows'ta ICMP "port kapalı" bildirimi okumayı bozar; sürdür.
                drop(mux);
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            }
        };
        let data = &buf[..n];
        let Some(p) = parse(data) else {
            let other = mux.other.lock().unwrap().clone();
            if let Some(tx) = other {
                let _ = tx.try_send((data.to_vec(), from));
            }
            continue;
        };
        dispatch(&mux, p, from).await;
    }
}

async fn dispatch(mux: &Arc<Mux>, p: Packet, from: SocketAddr) {
    let h = p.h;
    if h.ty == ST_SYN {
        let recv_id = h.conn_id.wrapping_add(1);
        let existing = mux.conns.lock().unwrap().get(&(from, recv_id)).cloned();
        if let Some(tx) = existing {
            let _ = tx.try_send(p);
            return;
        }
        let accept = mux.accept.lock().unwrap().clone();
        let Some(accept) = accept.filter(|a| !a.is_closed() && a.capacity() > 0) else {
            mux.reset(from, h.conn_id, h.seq).await;
            return;
        };
        let (tx, rx) = mpsc::channel(1024);
        mux.conns.lock().unwrap().insert((from, recv_id), tx);
        let (app, task_end) = tokio::io::duplex(DUPLEX_BUF);
        let mut c = Conn::new(
            mux.clone(),
            from,
            recv_id,
            h.conn_id,
            mux.random_u16(),
            h.seq,
        );
        c.reply_micro = mux.now_us().wrapping_sub(h.ts);
        c.peer_wnd = h.wnd;
        // SYN'in onayı: sıra numarası artmaz.
        c.send_state().await;
        tokio::spawn(c.run(rx, task_end));
        if accept.try_send((app, from)).is_err() {
            // Kabul kuyruğu dolu: uygulama ucunu bırakınca görev kendiliğinden kapanır.
        }
        return;
    }
    let tx = {
        let conns = mux.conns.lock().unwrap();
        let mut found = conns.get(&(from, h.conn_id)).cloned();
        if found.is_none() && h.ty == ST_RESET {
            // RESET'i gönderen hangi kimliği yazdığını bilemeyebilir (gönderme ya da alma).
            found = [h.conn_id.wrapping_add(1), h.conn_id.wrapping_sub(1)]
                .iter()
                .find_map(|id| conns.get(&(from, *id)).cloned());
        }
        found
    };
    match tx {
        Some(tx) => {
            let _ = tx.try_send(p);
        }
        None if h.ty != ST_RESET => mux.reset(from, h.conn_id, h.seq).await,
        None => {}
    }
}

// ============================================================================
// Bağlantı
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    SynSent,
    Connected,
}

struct Outgoing {
    seq: u16,
    ty: u8,
    payload: Vec<u8>,
    sent_at: Option<Instant>,
    transmits: u32,
    /// Zaman aşımı ya da hızlı yeniden gönderim için yeniden yollanacak.
    resend: bool,
    /// Son gönderimin sırası; kendisinden sonra gönderilen üç paket onaylanınca kayıp sayılır.
    tx_order: u64,
}

/// Gecikme örneklerinin kayan en küçüğü (iki dakikalık taban gecikme).
struct DelayHistory {
    buckets: VecDeque<(Instant, u32)>,
}

impl DelayHistory {
    const BUCKET: Duration = Duration::from_secs(20);
    const KEEP: usize = 6;

    fn add(&mut self, sample: u32, now: Instant) {
        match self.buckets.back_mut() {
            Some((start, min)) if now.duration_since(*start) < Self::BUCKET => {
                if (sample.wrapping_sub(*min) as i32) < 0 {
                    *min = sample;
                }
            }
            _ => {
                self.buckets.push_back((now, sample));
                while self.buckets.len() > Self::KEEP {
                    self.buckets.pop_front();
                }
            }
        }
    }

    fn base(&self) -> Option<u32> {
        self.buckets
            .iter()
            .map(|(_, m)| *m)
            .reduce(|a, b| if (b.wrapping_sub(a) as i32) < 0 { b } else { a })
    }
}

struct Conn {
    mux: Arc<Mux>,
    remote: SocketAddr,
    recv_id: u16,
    send_id: u16,
    state: State,
    ready: Option<oneshot::Sender<io::Result<()>>>,
    /// Gönderilecek bir sonraki sıra numarası.
    seq_nr: u16,
    /// Sırayla alınmış son paket.
    ack_nr: u16,
    out: VecDeque<Outgoing>,
    /// Sıra dışı gelenler: sıra → (tür, yük).
    ooo: BTreeMap<u16, (u8, Vec<u8>)>,
    ooo_bytes: usize,
    inbox: Vec<u8>,
    /// Uygulamaya yazılmak üzere görevin elinde duran (henüz yazılmamış) bayt.
    app_pending: usize,
    cwnd: f64,
    slow_start: bool,
    peer_wnd: u32,
    rtt: Option<Duration>,
    rtt_var: Duration,
    rto: Duration,
    rto_deadline: Option<Instant>,
    dup_acks: u32,
    last_ack_seen: Option<u16>,
    next_order: u64,
    /// Onaylanan paketlerin en yeni üç gönderim sırası (kayıp tespiti için).
    acked_orders: [u64; 3],
    delays: DelayHistory,
    /// Karşı tarafın son paketinden ölçtüğümüz gecikme (bir sonraki başlıkta geri yollanır).
    reply_micro: u32,
    last_recv: Instant,
    last_send: Instant,
    /// Karşı tarafın FIN sıra numarası.
    remote_fin: Option<u16>,
    remote_eof_delivered: bool,
    local_fin_queued: bool,
    app_gone: bool,
    ack_pending: bool,
    closing_since: Option<Instant>,
}

impl Conn {
    fn new(
        mux: Arc<Mux>,
        remote: SocketAddr,
        recv_id: u16,
        send_id: u16,
        seq_nr: u16,
        ack_nr: u16,
    ) -> Conn {
        let now = Instant::now();
        Conn {
            mux,
            remote,
            recv_id,
            send_id,
            state: State::Connected,
            ready: None,
            seq_nr,
            ack_nr,
            out: VecDeque::new(),
            ooo: BTreeMap::new(),
            ooo_bytes: 0,
            inbox: Vec::new(),
            app_pending: 0,
            cwnd: (3 * MAX_PAYLOAD) as f64,
            slow_start: true,
            peer_wnd: RECV_WINDOW as u32,
            rtt: None,
            rtt_var: Duration::ZERO,
            rto: INITIAL_RTO,
            rto_deadline: None,
            dup_acks: 0,
            last_ack_seen: None,
            next_order: 0,
            acked_orders: [0; 3],
            delays: DelayHistory {
                buckets: VecDeque::new(),
            },
            reply_micro: 0,
            last_recv: now,
            last_send: now,
            remote_fin: None,
            remote_eof_delivered: false,
            local_fin_queued: false,
            app_gone: false,
            ack_pending: false,
            closing_since: None,
        }
    }

    fn queue_packet(&mut self, ty: u8, payload: Vec<u8>) {
        self.out.push_back(Outgoing {
            seq: self.seq_nr,
            ty,
            payload,
            sent_at: None,
            transmits: 0,
            resend: false,
            tx_order: 0,
        });
        self.seq_nr = self.seq_nr.wrapping_add(1);
    }

    fn queued_bytes(&self) -> usize {
        self.out.iter().map(|o| o.payload.len()).sum()
    }

    fn in_flight(&self) -> usize {
        self.out
            .iter()
            .filter(|o| o.sent_at.is_some() && !o.resend)
            .map(|o| o.payload.len())
            .sum()
    }

    fn advertised_window(&self) -> u32 {
        RECV_WINDOW.saturating_sub(self.inbox.len() + self.app_pending + self.ooo_bytes) as u32
    }

    fn header(&self, ty: u8, seq: u16) -> Header {
        Header {
            ty,
            // SYN'de bizim alacağımız kimlik, sonrasında karşının alacağı kimlik yazılır.
            conn_id: if ty == ST_SYN {
                self.recv_id
            } else {
                self.send_id
            },
            ts: self.mux.now_us(),
            ts_diff: self.reply_micro,
            wnd: self.advertised_window(),
            seq,
            ack: self.ack_nr,
        }
    }

    /// Sıra dışı gelenler için seçici onay maskesi (`ack_nr + 2`'den başlar, 4 baytın katı).
    fn sack_mask(&self) -> Option<Vec<u8>> {
        let first = self.ack_nr.wrapping_add(2);
        let max_bit = self
            .ooo
            .keys()
            .map(|s| s.wrapping_sub(first) as usize)
            .filter(|d| *d < SACK_MAX_BYTES * 8)
            .max()?;
        let bytes = (max_bit / 32 + 1) * 4;
        let mut mask = vec![0u8; bytes];
        for s in self.ooo.keys() {
            let d = s.wrapping_sub(first) as usize;
            if d < bytes * 8 {
                mask[d / 8] |= 1 << (d % 8);
            }
        }
        Some(mask)
    }

    async fn send_state(&mut self) {
        let h = self.header(ST_STATE, self.seq_nr);
        let sack = self.sack_mask();
        self.mux
            .send(self.remote, &encode(&h, sack.as_deref(), &[]), false)
            .await;
        self.last_send = Instant::now();
        self.ack_pending = false;
    }

    /// Pencere izin verdikçe bekleyen (ilk kez ya da yeniden) paketleri yollar.
    async fn flush(&mut self) {
        let window = (self.cwnd.min(self.peer_wnd as f64)).max(MAX_PAYLOAD as f64) as usize;
        let mut in_flight = self.in_flight();
        let now = Instant::now();
        let mut sent_any = false;
        let sack = self.sack_mask();
        for i in 0..self.out.len() {
            let (ty, len, needs) = {
                let o = &self.out[i];
                (o.ty, o.payload.len(), o.sent_at.is_none() || o.resend)
            };
            if !needs {
                continue;
            }
            if self.state == State::SynSent && ty != ST_SYN {
                break;
            }
            if in_flight > 0 && in_flight + len > window {
                break;
            }
            let h = self.header(ty, self.out[i].seq);
            let bytes = encode(&h, sack.as_deref(), &self.out[i].payload);
            self.mux.send(self.remote, &bytes, ty == ST_DATA).await;
            let o = &mut self.out[i];
            o.sent_at = Some(now);
            o.transmits += 1;
            o.resend = false;
            self.next_order += 1;
            o.tx_order = self.next_order;
            in_flight += len;
            sent_any = true;
        }
        if sent_any {
            self.last_send = now;
            self.ack_pending = false;
            if self.rto_deadline.is_none() {
                self.rto_deadline = Some(now + self.rto);
            }
        }
        if self.ack_pending {
            self.send_state().await;
        }
    }

    fn on_rtt_sample(&mut self, sample: Duration) {
        match self.rtt {
            None => {
                self.rtt = Some(sample);
                self.rtt_var = sample / 2;
            }
            Some(rtt) => {
                let diff = rtt.abs_diff(sample);
                self.rtt_var = (self.rtt_var * 3 + diff) / 4;
                self.rtt = Some((rtt * 7 + sample) / 8);
            }
        }
        let rto = self.rtt.unwrap_or(INITIAL_RTO) + self.rtt_var * 4;
        self.rto = rto.clamp(MIN_RTO, MAX_RTO);
    }

    /// LEDBAT: kuyruk gecikmesi hedefin altındaysa pencereyi büyüt, üstündeyse küçült.
    fn on_acked_bytes(&mut self, acked: usize, delay_sample: Option<u32>) {
        if acked == 0 {
            return;
        }
        let queuing = match (delay_sample, self.delays.base()) {
            (Some(s), Some(base)) => s.wrapping_sub(base) as f64,
            _ => 0.0,
        };
        let off_target = (TARGET_DELAY_US - queuing) / TARGET_DELAY_US;
        let window_factor = acked as f64 / self.cwnd.max(acked as f64);
        let ledbat = self.cwnd + MAX_CWND_INCREASE_PER_RTT * off_target * window_factor;
        if self.slow_start {
            if queuing > TARGET_DELAY_US * 0.9 {
                self.slow_start = false;
                self.cwnd = ledbat;
            } else {
                self.cwnd = (self.cwnd + acked as f64).max(ledbat);
            }
        } else {
            self.cwnd = ledbat;
        }
        self.cwnd = self.cwnd.clamp(MIN_CWND, MAX_CWND);
    }

    fn note_acked(top: &mut [u64; 3], order: u64) {
        let (i, min) = top
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| **v)
            .map(|(i, v)| (i, *v))
            .unwrap();
        if order > min && !top.contains(&order) {
            top[i] = order;
        }
    }

    fn on_loss(&mut self) {
        self.slow_start = false;
        self.cwnd = (self.cwnd / 2.0).max(MIN_CWND);
    }

    /// Onaylanan paketleri kuyruktan çıkarır; onaylanan bayt sayısını döner.
    fn process_ack(&mut self, p: &Packet, now: Instant) -> usize {
        let ack = p.h.ack;
        let mut acked = 0usize;
        let mut rtt_sample = None;
        let mut newly = false;
        while let Some(front) = self.out.front() {
            if front.sent_at.is_none() || !seq_le(front.seq, ack) {
                break;
            }
            let o = self.out.pop_front().unwrap();
            Self::note_acked(&mut self.acked_orders, o.tx_order);
            if o.transmits == 1
                && let Some(t) = o.sent_at
            {
                rtt_sample = Some(now.duration_since(t));
            }
            acked += o.payload.len();
            newly = true;
        }
        if let Some(mask) = &p.sack {
            let first = ack.wrapping_add(2);
            let before = self.out.len();
            let orders = &mut self.acked_orders;
            self.out.retain(|o| {
                let d = o.seq.wrapping_sub(first) as usize;
                let hit =
                    o.sent_at.is_some() && d < mask.len() * 8 && mask[d / 8] & (1 << (d % 8)) != 0;
                if hit {
                    acked += o.payload.len();
                    Self::note_acked(orders, o.tx_order);
                }
                !hit
            });
            newly |= self.out.len() != before;
        }
        // Kendisinden sonra gönderilen en az üç paket alınmış ama kendisi alınmamış: kayıp.
        // Yeniden gönderilen paket de yeni sırasıyla aynı kurala tabi (zaman aşımı beklenmez).
        let mut sack_loss = false;
        if self.acked_orders.iter().all(|o| *o > 0) {
            let third = *self.acked_orders.iter().min().unwrap();
            for o in self.out.iter_mut() {
                if o.sent_at.is_some() && !o.resend && o.tx_order < third {
                    o.resend = true;
                    sack_loss = true;
                }
            }
        }
        if sack_loss {
            self.on_loss();
        }
        if let Some(s) = rtt_sample {
            self.on_rtt_sample(s);
        }
        let is_dup = !newly
            && p.payload.is_empty()
            && p.h.ty == ST_STATE
            && self.last_ack_seen == Some(ack)
            && self.out.front().is_some_and(|o| o.sent_at.is_some());
        if is_dup && !sack_loss {
            self.dup_acks += 1;
            if self.dup_acks == 3 {
                // Hızlı yeniden gönderim: ilk onaylanmamış paket kaybolmuş.
                if let Some(o) = self.out.front_mut() {
                    o.resend = true;
                }
                self.on_loss();
            }
        } else if newly {
            self.dup_acks = 0;
        }
        self.last_ack_seen = Some(ack);
        if newly {
            self.rto_deadline = if self.out.iter().any(|o| o.sent_at.is_some()) {
                Some(now + self.rto)
            } else {
                None
            };
        }
        acked
    }

    /// Gelen veri ya da FIN'i sıraya koyar.
    fn accept_data(&mut self, ty: u8, seq: u16, payload: Vec<u8>) {
        self.ack_pending = true;
        let expected = self.ack_nr.wrapping_add(1);
        if seq == expected {
            self.deliver(ty, seq, payload);
            while let Some((ty, data)) = self.ooo.remove(&self.ack_nr.wrapping_add(1)) {
                self.ooo_bytes -= data.len();
                let s = self.ack_nr.wrapping_add(1);
                self.deliver(ty, s, data);
            }
        } else if seq_lt(expected, seq)
            && seq.wrapping_sub(expected) < REORDER_LIMIT
            && !self.ooo.contains_key(&seq)
            && self.remote_fin.is_none_or(|f| seq_le(seq, f))
        {
            self.ooo_bytes += payload.len();
            self.ooo.insert(seq, (ty, payload));
        }
    }

    fn deliver(&mut self, ty: u8, seq: u16, payload: Vec<u8>) {
        self.ack_nr = seq;
        if ty == ST_FIN {
            self.remote_fin = Some(seq);
            self.ooo.clear();
            self.ooo_bytes = 0;
        } else if !self.app_gone {
            self.inbox.extend_from_slice(&payload);
        }
    }

    /// Bir paketi işler; bağlantı bitmeliyse `Err` döner.
    fn on_packet(&mut self, p: Packet) -> Result<usize, io::Error> {
        let now = Instant::now();
        self.last_recv = now;
        self.reply_micro = self.mux.now_us().wrapping_sub(p.h.ts);
        self.peer_wnd = p.h.wnd;
        let delay = (p.h.ts_diff != 0).then_some(p.h.ts_diff);
        if let Some(d) = delay {
            self.delays.add(d, now);
        }
        match p.h.ty {
            ST_RESET => {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "uTP: karşı taraf bağlantıyı sıfırladı",
                ));
            }
            ST_SYN => {
                // Yanıtımız kaybolmuş: aynı onayı yeniden gönder.
                self.ack_pending = true;
                return Ok(0);
            }
            _ => {}
        }
        if self.state == State::SynSent {
            if p.h.ty != ST_STATE {
                return Ok(0);
            }
            self.state = State::Connected;
            self.ack_nr = p.h.seq.wrapping_sub(1);
            if let Some(r) = self.ready.take() {
                let _ = r.send(Ok(()));
            }
        }
        let acked = self.process_ack(&p, now);
        self.on_acked_bytes(acked, delay);
        if matches!(p.h.ty, ST_DATA | ST_FIN) {
            self.accept_data(p.h.ty, p.h.seq, p.payload);
        }
        Ok(acked)
    }

    fn on_timeout(&mut self, now: Instant) -> Result<(), io::Error> {
        let Some(front) = self.out.iter().find(|o| o.sent_at.is_some()) else {
            self.rto_deadline = None;
            return Ok(());
        };
        let limit = if front.ty == ST_SYN {
            MAX_SYN_TRANSMITS
        } else {
            MAX_TRANSMITS
        };
        if front.transmits >= limit {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "uTP: karşı taraf yanıt vermiyor",
            ));
        }
        for o in self.out.iter_mut().filter(|o| o.sent_at.is_some()) {
            o.resend = true;
        }
        // TCP gibi: pencere tek pakete iner, yavaş başlangıçla yeniden açılır.
        self.slow_start = true;
        self.cwnd = MIN_CWND;
        self.rto = (self.rto * 2).min(MAX_RTO);
        self.rto_deadline = Some(now + self.rto);
        Ok(())
    }

    fn finished(&self) -> bool {
        let local_done = (self.local_fin_queued || self.app_gone) && self.out.is_empty();
        let remote_done = self.remote_eof_delivered || self.app_gone;
        local_done && remote_done
    }

    async fn run(mut self, mut rx: mpsc::Receiver<Packet>, task_end: DuplexStream) {
        let (mut app_r, mut app_w) = tokio::io::split(task_end);
        let mut read_buf = vec![0u8; MAX_PAYLOAD];
        let mut app_eof = false;
        // Uygulamaya yazılan tampon; `inbox` ile takas edilir (kopyalamadan).
        let mut wbuf: Vec<u8> = Vec::new();
        let mut wpos = 0usize;
        self.flush().await;
        let result: io::Result<()> = loop {
            if wpos == wbuf.len() && !self.inbox.is_empty() {
                wbuf.clear();
                wpos = 0;
                std::mem::swap(&mut wbuf, &mut self.inbox);
            }
            self.app_pending = wbuf.len() - wpos;
            if self.app_pending == 0
                && self.remote_fin.is_some()
                && !self.remote_eof_delivered
                && !self.app_gone
            {
                let _ = app_w.shutdown().await;
                self.remote_eof_delivered = true;
            }
            // Bekleme süresi yalnızca bütün veri onaylanıp geriye FIN kalınca başlar.
            if (self.local_fin_queued || self.app_gone)
                && (self.remote_fin.is_some() || self.app_gone)
                && self.out.iter().all(|o| o.ty == ST_FIN)
            {
                self.closing_since.get_or_insert_with(Instant::now);
            }
            if self.finished() {
                break Ok(());
            }
            let now = Instant::now();
            if now.duration_since(self.last_recv) > IDLE_TIMEOUT {
                break Err(io::Error::new(io::ErrorKind::TimedOut, "uTP: zaman aşımı"));
            }
            if self
                .closing_since
                .is_some_and(|t| now.duration_since(t) > LINGER)
            {
                break Ok(());
            }
            let mut wake = now + KEEPALIVE.saturating_sub(now.duration_since(self.last_send));
            if let Some(d) = self.rto_deadline {
                wake = wake.min(d);
            }
            let can_read_app =
                !app_eof && self.state == State::Connected && self.queued_bytes() < SEND_BUFFER;
            let can_write_app = wpos < wbuf.len() && !self.app_gone;
            tokio::select! {
                p = rx.recv() => {
                    let Some(p) = p else { break Ok(()) };
                    if let Err(e) = self.on_packet(p) {
                        break Err(e);
                    }
                    // Kuyrukta bekleyenleri de işleyip tek onay gönder.
                    let mut failed = None;
                    while let Ok(p) = rx.try_recv() {
                        if let Err(e) = self.on_packet(p) {
                            failed = Some(e);
                            break;
                        }
                    }
                    if let Some(e) = failed {
                        break Err(e);
                    }
                }
                n = app_r.read(&mut read_buf), if can_read_app => {
                    match n {
                        Ok(0) | Err(_) => {
                            app_eof = true;
                            if !self.local_fin_queued {
                                self.local_fin_queued = true;
                                self.queue_packet(ST_FIN, Vec::new());
                            }
                        }
                        Ok(n) => self.queue_packet(ST_DATA, read_buf[..n].to_vec()),
                    }
                }
                w = app_w.write(&wbuf[wpos..]), if can_write_app => {
                    match w {
                        Ok(n) => {
                            wpos += n;
                            // Tampon boşaldı: pencere yeniden tam açık, karşı taraf beklemesin.
                            if wpos == wbuf.len() && self.inbox.is_empty() {
                                self.ack_pending = true;
                            }
                        }
                        Err(_) => {
                            self.app_gone = true;
                            wbuf.clear();
                            wpos = 0;
                            self.inbox.clear();
                        }
                    }
                }
                _ = tokio::time::sleep_until(wake.into()) => {
                    let now = Instant::now();
                    if self.rto_deadline.is_some_and(|d| d <= now)
                        && let Err(e) = self.on_timeout(now)
                    {
                        break Err(e);
                    }
                    if now.duration_since(self.last_send) >= KEEPALIVE {
                        self.ack_pending = true;
                    }
                }
            }
            if self.app_gone && !self.local_fin_queued {
                self.local_fin_queued = true;
                app_eof = true;
                self.queue_packet(ST_FIN, Vec::new());
            }
            self.app_pending = wbuf.len() - wpos;
            self.flush().await;
        };
        if let Err(e) = result {
            if let Some(r) = self.ready.take() {
                let _ = r.send(Err(e));
            } else if self.state == State::Connected && e.kind() != io::ErrorKind::ConnectionReset {
                let h = self.header(ST_RESET, self.seq_nr);
                self.mux
                    .send(self.remote, &encode(&h, None, &[]), false)
                    .await;
            }
        }
        self.mux
            .conns
            .lock()
            .unwrap()
            .remove(&(self.remote, self.recv_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip_with_selective_ack() {
        let h = Header {
            ty: ST_DATA,
            conn_id: 0xBEEF,
            ts: 123_456,
            ts_diff: 789,
            wnd: 1 << 20,
            seq: 65535,
            ack: 7,
        };
        let bytes = encode(&h, Some(&[0b101, 0, 0, 0]), b"merhaba");
        assert!(looks_like_utp(&bytes));
        let p = parse(&bytes).unwrap();
        assert_eq!(p.h, h);
        assert_eq!(p.sack.as_deref(), Some(&[0b101u8, 0, 0, 0][..]));
        assert_eq!(p.payload, b"merhaba");
        // DHT (bencode) uTP sayılmaz; bozuk eklenti reddedilir.
        assert!(!looks_like_utp(
            b"d1:ad2:id20:aaaaaaaaaaaaaaaaaaaae1:q4:ping1:t2:aa1:y1:qe"
        ));
        let mut bad = bytes.clone();
        bad.truncate(HEADER + 1);
        assert!(parse(&bad).is_none());
    }

    #[test]
    fn sequence_numbers_wrap() {
        assert!(seq_lt(65535, 0));
        assert!(seq_lt(1, 2));
        assert!(!seq_lt(2, 1));
        assert!(seq_le(5, 5));
    }

    async fn pair(drop_every: u32) -> (DuplexStream, DuplexStream, UtpSocket, UtpSocket) {
        let a = UtpSocket::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let b = UtpSocket::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        a.set_drop_every(drop_every);
        b.set_drop_every(drop_every);
        let mut incoming = b.listen();
        let to = b.local_addr().unwrap();
        let (client, server) =
            tokio::join!(a.connect(to), async { incoming.recv().await.unwrap() });
        assert_eq!(server.1, a.local_addr().unwrap());
        (client.unwrap(), server.0, a, b)
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    async fn exchange(drop_every: u32, len: usize) {
        let (c, s, a, b) = pair(drop_every).await;
        let up = pattern(len);
        let down: Vec<u8> = pattern(len / 2).into_iter().rev().collect();
        let (up2, down2) = (up.clone(), down.clone());
        let client = tokio::spawn(async move {
            let (mut r, mut w) = tokio::io::split(c);
            let writer = tokio::spawn(async move {
                w.write_all(&up2).await.unwrap();
                w.shutdown().await.unwrap();
            });
            let mut got = Vec::new();
            r.read_to_end(&mut got).await.unwrap();
            writer.await.unwrap();
            got
        });
        let (mut r, mut w) = tokio::io::split(s);
        let writer = tokio::spawn(async move {
            w.write_all(&down2).await.unwrap();
            w.shutdown().await.unwrap();
        });
        let mut got = Vec::new();
        r.read_to_end(&mut got).await.unwrap();
        writer.await.unwrap();
        assert_eq!(got.len(), up.len());
        assert!(got == up, "istemciden gelen veri bozuk");
        let back = client.await.unwrap();
        assert!(back == down, "sunucudan gelen veri bozuk");
        // İki yön de FIN'le kapanınca bağlantı kayıtları temizlenir.
        for _ in 0..100 {
            if a.active_connections() == 0 && b.active_connections() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(a.active_connections(), 0);
        assert_eq!(b.active_connections(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn transfers_both_ways_and_closes() {
        tokio::time::timeout(Duration::from_secs(30), exchange(0, 8 * 1024 * 1024 + 17))
            .await
            .expect("uTP aktarımı bitmedi");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn recovers_from_packet_loss() {
        // Her 7. veri paketi kayboluyor: seçici onay, hızlı yeniden gönderim ve RTO devrede.
        tokio::time::timeout(Duration::from_secs(20), exchange(7, 2 * 1024 * 1024 + 5))
            .await
            .expect("kayıplı uTP aktarımı bitmedi");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn light_loss_stays_fast() {
        // %2 kayıp: 4 MiB + 2 MiB yerelde birkaç saniyenin altında bitmeli.
        tokio::time::timeout(Duration::from_secs(10), exchange(50, 4 * 1024 * 1024))
            .await
            .expect("hafif kayıplı uTP aktarımı yavaş");
    }

    #[tokio::test]
    async fn refused_without_listener_and_times_out_on_silence() {
        let a = UtpSocket::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let b = UtpSocket::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        // Dinlemeyen taraf SYN'e RESET döner: hemen hata.
        let t = Instant::now();
        let err = a.connect(b.local_addr().unwrap()).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionReset);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(a.active_connections(), 0);
        // DHT paketi uTP'ye karışmaz, öteki kanala gider.
        let mut other = b.route_other();
        let raw = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        raw.send_to(b"d1:y1:qe", b.local_addr().unwrap())
            .await
            .unwrap();
        let (data, from) = tokio::time::timeout(Duration::from_secs(2), other.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(data, b"d1:y1:qe");
        assert_eq!(from, raw.local_addr().unwrap());
    }
}
