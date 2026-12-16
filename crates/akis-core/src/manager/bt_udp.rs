//! UDP tracker duyurusu (BEP 15).
//!
//! Akış: adres çözülür ve denetlenir (SSRF), bağlanmış bir UDP soketiyle önce `connect`
//! isteği, ardından `announce` gönderilir. Zaman aşımında istek yeniden gönderilir
//! (taban × 2^n); yanlış işlem kimliği, kısa paket veya başka adresten gelen paket yok sayılır.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom as _, SystemRandom};
use tokio::net::UdpSocket;

use super::bt_tracker::{
    ANNOUNCE_TIMEOUT, AnnounceRequest, AnnounceResponse, DEFAULT_ANNOUNCE_INTERVAL,
    parse_compact_v4, parse_compact_v6,
};

/// BEP 15 sabit protokol kimliği.
const PROTOCOL_ID: u64 = 0x0417_2710_1980;
const ACTION_CONNECT: u32 = 0;
const ACTION_ANNOUNCE: u32 = 1;
const ACTION_ERROR: u32 = 3;
/// Bağlantı kimliği bu süre geçerli (BEP 15: 1 dakika).
const CONNECTION_ID_TTL: Duration = Duration::from_secs(60);
/// Deneme sayısı üst sınırı (çok büyük ayar bekleme süresini taşırmasın).
const MAX_ATTEMPTS_CAP: u32 = 8;
/// Tracker hata metni en çok bu kadar karakter gösterilir.
const MAX_ERROR_CHARS: usize = 200;
/// Aralık üst sınırı (HTTP tracker ile aynı).
const MAX_INTERVAL_SECS: u64 = 24 * 3600;

#[derive(Debug, Clone)]
pub struct UdpAnnounceOptions {
    /// Testler için: yerel / özel / loopback tracker adreslerine izin ver. Gerçek kullanımda false.
    pub allow_private: bool,
    /// BEP 15 yeniden deneme tabanı (gerçekte 15 sn). n. deneme taban × 2^n bekler.
    pub base_timeout: Duration,
    /// Toplam deneme sayısı (connect ve announce zaman aşımları birlikte sayılır).
    pub max_attempts: u32,
    /// Soket yalnızca bu bağdaştırıcıdan çıkar (bağlanamazsa duyuru yapılmaz).
    pub interface: Option<String>,
}

impl Default for UdpAnnounceOptions {
    fn default() -> Self {
        Self {
            allow_private: false,
            base_timeout: Duration::from_secs(15),
            max_attempts: 3,
            interface: None,
        }
    }
}

/// `udp://host:port[/announce]` adresine duyuru yapar. Ad çözülür; `allow_private` değilse
/// yalnızca genel IP'lere paket gönderilir (SSRF). IPv6 tracker'da eşler 18 baytlıktır.
pub async fn announce_udp(
    url: &str,
    req: &AnnounceRequest,
    opts: &UdpAnnounceOptions,
) -> Result<AnnounceResponse, String> {
    let (host, port) = parse_udp_url(url)?;
    let addrs = resolve(&host, port, opts.allow_private).await?;
    let sock = open_socket(&addrs, opts.interface.as_deref()).await?;
    let v6 = sock
        .peer_addr()
        .map(|a| a.is_ipv6())
        .map_err(|e| format!("UDP soketi açılamadı: {e}"))?;
    let rng = SystemRandom::new();
    let mut buf = vec![0u8; 64 * 1024];

    let attempts = opts.max_attempts.clamp(1, MAX_ATTEMPTS_CAP);
    let mut attempt = 0;
    let mut conn: Option<(u64, Instant)> = None;
    while attempt < attempts {
        let wait = opts.base_timeout.saturating_mul(1 << attempt);
        let conn_id = match conn {
            Some((id, at)) if at.elapsed() < CONNECTION_ID_TTL => id,
            _ => match connect_once(&sock, &rng, &mut buf, wait).await? {
                Some(id) => {
                    conn = Some((id, Instant::now()));
                    id
                }
                None => {
                    attempt += 1;
                    continue;
                }
            },
        };
        match announce_once(&sock, &rng, &mut buf, conn_id, req, wait, v6).await? {
            Some(resp) => return Ok(resp),
            None => attempt += 1,
        }
    }
    Err("UDP tracker yanıt vermedi.".into())
}

/// `udp://host:port[/yol][?sorgu]` adresinden host ve portu çıkarır.
fn parse_udp_url(url: &str) -> Result<(String, u16), String> {
    let url = url.trim();
    let rest = url
        .get(..6)
        .filter(|s| s.eq_ignore_ascii_case("udp://"))
        .map(|_| &url[6..])
        .ok_or("UDP tracker adresi udp:// ile başlamalı.")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err("UDP tracker adresinde kullanıcı bilgisi olamaz.".into());
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (h, after) = v6.split_once(']').ok_or("UDP tracker adresi geçersiz.")?;
        if h.parse::<Ipv6Addr>().is_err() {
            return Err("UDP tracker adresi geçersiz.".into());
        }
        let p = after
            .strip_prefix(':')
            .ok_or("UDP tracker adresinde port yok.")?;
        (h, p)
    } else {
        let (h, p) = authority
            .rsplit_once(':')
            .ok_or("UDP tracker adresinde port yok.")?;
        if h.contains(':') {
            return Err("UDP tracker adresi geçersiz.".into());
        }
        (h, p)
    };
    if host.is_empty() {
        return Err("UDP tracker adresinde sunucu adı yok.".into());
    }
    let port: u16 = port
        .parse()
        .ok()
        .filter(|p| *p != 0)
        .ok_or("UDP tracker portu geçersiz.")?;
    Ok((host.to_string(), port))
}

/// Adı çözer; izin yoksa özel / yerel adresleri ayıklar.
async fn resolve(host: &str, port: u16, allow_private: bool) -> Result<Vec<SocketAddr>, String> {
    let found: Vec<SocketAddr> =
        match tokio::time::timeout(ANNOUNCE_TIMEOUT, tokio::net::lookup_host((host, port))).await {
            Err(_) => return Err("UDP tracker adı çözülemedi (zaman aşımı).".into()),
            Ok(Err(e)) => return Err(format!("UDP tracker adı çözülemedi: {e}")),
            Ok(Ok(it)) => it.collect(),
        };
    let mut ok: Vec<SocketAddr> = found
        .iter()
        .copied()
        .filter(|a| allow_private || crate::manager::cnl::is_public_ip(a.ip()))
        .collect();
    ok.dedup();
    if ok.is_empty() {
        return Err(if found.is_empty() {
            "UDP tracker adı çözülemedi.".into()
        } else {
            "UDP tracker yerel ağ adresine çıkıyor; izin verilmedi.".into()
        });
    }
    Ok(ok)
}

/// İlk açılabilen adres için bağlanmış soket döndürür: çekirdek yalnızca o adresten gelen
/// paketleri teslim eder.
async fn open_socket(addrs: &[SocketAddr], iface: Option<&str>) -> Result<UdpSocket, String> {
    let mut last = String::new();
    for addr in addrs {
        let local: SocketAddr = match addr.ip() {
            IpAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
            IpAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
        };
        let sock = match UdpSocket::bind(local).await {
            Ok(s) => s,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        if let Some(i) = iface
            && let Err(e) = crate::tcp::bind_udp_interface(&sock, i, addr.is_ipv6())
        {
            return Err(format!("{i} bağdaştırıcısına bağlanılamadı: {e}"));
        }
        match sock.connect(addr).await {
            Ok(()) => return Ok(sock),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("UDP tracker'a bağlanılamadı: {last}"))
}

fn new_transaction_id(rng: &SystemRandom) -> Result<u32, String> {
    let mut b = [0u8; 4];
    rng.fill(&mut b)
        .map_err(|_| "Rastgele sayı üretilemedi.".to_string())?;
    Ok(u32::from_be_bytes(b))
}

fn be_u32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn be_u64(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_be_bytes(a)
}

/// Tracker hata paketindeki metni Türkçe hataya çevirir.
fn tracker_error(msg: &[u8]) -> String {
    let text: String = String::from_utf8_lossy(msg)
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ERROR_CHARS)
        .collect();
    if text.is_empty() {
        "Tracker reddetti: neden belirtilmedi.".into()
    } else {
        format!("Tracker reddetti: {text}")
    }
}

/// Paketi gönderir, `wait` boyunca eşleşen yanıtı bekler. Eşleşmeyenler yok sayılır.
/// Dönüş: Ok(Some(uzunluk)) eşleşen yanıt, Ok(None) zaman aşımı, Err tracker hatası.
async fn exchange(
    sock: &UdpSocket,
    packet: &[u8],
    buf: &mut [u8],
    tid: u32,
    action: u32,
    min_len: usize,
    wait: Duration,
) -> Result<Option<usize>, String> {
    sock.send(packet)
        .await
        .map_err(|e| format!("UDP tracker'a gönderilemedi: {e}"))?;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let n = match tokio::time::timeout_at(deadline, sock.recv(buf)).await {
            Err(_) => return Ok(None),
            // ICMP "port kapalı" vb. geçici hatalar: beklemeye devam.
            Ok(Err(_)) => continue,
            Ok(Ok(n)) => n,
        };
        if n < 8 || be_u32(buf, 4) != tid {
            continue;
        }
        let got = be_u32(buf, 0);
        if got == ACTION_ERROR {
            return Err(tracker_error(&buf[8..n]));
        }
        if got == action && n >= min_len {
            return Ok(Some(n));
        }
    }
}

async fn connect_once(
    sock: &UdpSocket,
    rng: &SystemRandom,
    buf: &mut [u8],
    wait: Duration,
) -> Result<Option<u64>, String> {
    let tid = new_transaction_id(rng)?;
    let mut p = Vec::with_capacity(16);
    p.extend_from_slice(&PROTOCOL_ID.to_be_bytes());
    p.extend_from_slice(&ACTION_CONNECT.to_be_bytes());
    p.extend_from_slice(&tid.to_be_bytes());
    Ok(exchange(sock, &p, buf, tid, ACTION_CONNECT, 16, wait)
        .await?
        .map(|_| be_u64(buf, 8)))
}

fn announce_packet(conn_id: u64, tid: u32, req: &AnnounceRequest) -> Vec<u8> {
    let mut p = Vec::with_capacity(98);
    p.extend_from_slice(&conn_id.to_be_bytes());
    p.extend_from_slice(&ACTION_ANNOUNCE.to_be_bytes());
    p.extend_from_slice(&tid.to_be_bytes());
    p.extend_from_slice(&req.info_hash);
    p.extend_from_slice(&req.peer_id);
    p.extend_from_slice(&req.downloaded.to_be_bytes());
    p.extend_from_slice(&req.left.to_be_bytes());
    p.extend_from_slice(&req.uploaded.to_be_bytes());
    p.extend_from_slice(&req.event.as_udp().to_be_bytes());
    p.extend_from_slice(&0u32.to_be_bytes()); // IP: kaynak adres kullanılsın
    p.extend_from_slice(&req.key.to_be_bytes());
    let num_want = i32::try_from(req.numwant).unwrap_or(i32::MAX);
    p.extend_from_slice(&num_want.to_be_bytes());
    p.extend_from_slice(&req.port.to_be_bytes());
    p
}

/// 20 baytlık başlıktan sonra sıkışık eş listesi gelen announce yanıtını çözer.
fn parse_announce_response(b: &[u8], v6: bool) -> AnnounceResponse {
    let secs = u64::from(be_u32(b, 8)).min(MAX_INTERVAL_SECS);
    let interval = if secs == 0 {
        DEFAULT_ANNOUNCE_INTERVAL
    } else {
        Duration::from_secs(secs)
    };
    let mut peers = if v6 {
        parse_compact_v6(&b[20..])
    } else {
        parse_compact_v4(&b[20..])
    };
    peers.sort();
    peers.dedup();
    AnnounceResponse {
        interval,
        min_interval: None,
        seeders: Some(be_u32(b, 16)),
        leechers: Some(be_u32(b, 12)),
        peers,
        warning: None,
    }
}

async fn announce_once(
    sock: &UdpSocket,
    rng: &SystemRandom,
    buf: &mut [u8],
    conn_id: u64,
    req: &AnnounceRequest,
    wait: Duration,
    v6: bool,
) -> Result<Option<AnnounceResponse>, String> {
    let tid = new_transaction_id(rng)?;
    let p = announce_packet(conn_id, tid, req);
    Ok(exchange(sock, &p, buf, tid, ACTION_ANNOUNCE, 20, wait)
        .await?
        .map(|n| parse_announce_response(&buf[..n], v6)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::bt_tracker::AnnounceEvent;

    const CONN_ID: u64 = 0x1122_3344_5566_7788;

    fn req() -> AnnounceRequest {
        AnnounceRequest {
            info_hash: [0xAB; 20],
            peer_id: *b"-AK0001-123456789012",
            port: 6881,
            uploaded: 11,
            downloaded: 22,
            left: 33,
            event: AnnounceEvent::Started,
            numwant: 50,
            key: 0xDEAD_BEEF,
        }
    }

    fn test_opts() -> UdpAnnounceOptions {
        UdpAnnounceOptions {
            allow_private: true,
            base_timeout: Duration::from_millis(100),
            max_attempts: 3,
            interface: None,
        }
    }

    async fn tracker() -> (UdpSocket, String) {
        let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let url = format!("udp://{}/announce", s.local_addr().unwrap());
        (s, url)
    }

    /// Connect isteğini doğrular, işlem kimliğini döndürür.
    fn check_connect(p: &[u8]) -> u32 {
        assert_eq!(p.len(), 16);
        assert_eq!(be_u64(p, 0), PROTOCOL_ID);
        assert_eq!(be_u32(p, 8), ACTION_CONNECT);
        be_u32(p, 12)
    }

    fn connect_reply(tid: u32, conn_id: u64) -> Vec<u8> {
        let mut r = Vec::new();
        r.extend_from_slice(&ACTION_CONNECT.to_be_bytes());
        r.extend_from_slice(&tid.to_be_bytes());
        r.extend_from_slice(&conn_id.to_be_bytes());
        r
    }

    fn announce_reply(tid: u32, peers: &[u8]) -> Vec<u8> {
        let mut r = Vec::new();
        r.extend_from_slice(&ACTION_ANNOUNCE.to_be_bytes());
        r.extend_from_slice(&tid.to_be_bytes());
        r.extend_from_slice(&900u32.to_be_bytes());
        r.extend_from_slice(&5u32.to_be_bytes()); // leechers
        r.extend_from_slice(&3u32.to_be_bytes()); // seeders
        r.extend_from_slice(peers);
        r
    }

    async fn recv(s: &UdpSocket) -> (Vec<u8>, SocketAddr) {
        let mut b = vec![0u8; 2048];
        let (n, from) = s.recv_from(&mut b).await.unwrap();
        b.truncate(n);
        (b, from)
    }

    /// Connect'e doğru yanıt verir, ardından gelen announce paketini döndürür.
    async fn serve_connect(s: &UdpSocket) -> (Vec<u8>, SocketAddr) {
        let (p, from) = recv(s).await;
        let tid = check_connect(&p);
        s.send_to(&connect_reply(tid, CONN_ID), from).await.unwrap();
        recv(s).await
    }

    const TWO_PEERS: [u8; 24] = [
        10, 0, 0, 1, 0x1A, 0xE1, // 10.0.0.1:6881
        10, 0, 0, 2, 0x1A, 0xE2, // 10.0.0.2:6882
        10, 0, 0, 3, 0, 0, // port 0: atılır
        10, 0, 0, 1, 0x1A, 0xE1, // tekrar: ayıklanır
    ];

    #[tokio::test]
    async fn connect_and_announce_succeeds() {
        let (s, url) = tracker().await;
        let server = tokio::spawn(async move {
            let (p, from) = serve_connect(&s).await;
            let r = req();
            assert_eq!(p.len(), 98);
            assert_eq!(be_u64(&p, 0), CONN_ID);
            assert_eq!(be_u32(&p, 8), ACTION_ANNOUNCE);
            let tid = be_u32(&p, 12);
            assert_eq!(&p[16..36], &r.info_hash);
            assert_eq!(&p[36..56], &r.peer_id);
            assert_eq!(be_u64(&p, 56), 22); // downloaded
            assert_eq!(be_u64(&p, 64), 33); // left
            assert_eq!(be_u64(&p, 72), 11); // uploaded
            assert_eq!(be_u32(&p, 80), 2); // started
            assert_eq!(be_u32(&p, 84), 0); // IP
            assert_eq!(be_u32(&p, 88), 0xDEAD_BEEF); // key
            assert_eq!(be_u32(&p, 92) as i32, 50); // num_want
            assert_eq!(u16::from_be_bytes([p[96], p[97]]), 6881);
            s.send_to(&announce_reply(tid, &TWO_PEERS), from)
                .await
                .unwrap();
        });
        let r = announce_udp(&url, &req(), &test_opts()).await.unwrap();
        server.await.unwrap();
        assert_eq!(r.interval, Duration::from_secs(900));
        assert_eq!(r.min_interval, None);
        assert_eq!(r.seeders, Some(3));
        assert_eq!(r.leechers, Some(5));
        assert_eq!(r.warning, None);
        assert_eq!(
            r.peers,
            vec![
                "10.0.0.1:6881".parse::<SocketAddr>().unwrap(),
                "10.0.0.2:6882".parse().unwrap(),
            ]
        );
    }

    #[tokio::test]
    async fn retries_after_ignored_connect() {
        let (s, url) = tracker().await;
        let server = tokio::spawn(async move {
            let (first, _) = recv(&s).await;
            check_connect(&first);
            let (p, from) = serve_connect(&s).await;
            let tid = be_u32(&p, 12);
            s.send_to(&announce_reply(tid, &TWO_PEERS[..6]), from)
                .await
                .unwrap();
        });
        let started = Instant::now();
        let r = announce_udp(&url, &req(), &test_opts()).await.unwrap();
        server.await.unwrap();
        assert!(started.elapsed() >= Duration::from_millis(100));
        assert_eq!(r.peers.len(), 1);
    }

    #[tokio::test]
    async fn ignores_wrong_transaction_and_foreign_source() {
        let (s, url) = tracker().await;
        let stranger = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server = tokio::spawn(async move {
            let (p, from) = recv(&s).await;
            let tid = check_connect(&p);
            // Başka kaynaktan doğru kimlikli ama sahte bağlantı kimliği: yok sayılmalı.
            stranger
                .send_to(&connect_reply(tid, 0xBAD), from)
                .await
                .unwrap();
            // Yanlış işlem kimliği ve kısa paket: yok sayılmalı.
            s.send_to(&connect_reply(tid ^ 1, 0xBAD), from)
                .await
                .unwrap();
            s.send_to(&[0, 0, 0], from).await.unwrap();
            s.send_to(&connect_reply(tid, CONN_ID), from).await.unwrap();
            let (p, from) = recv(&s).await;
            assert_eq!(be_u64(&p, 0), CONN_ID);
            let tid = be_u32(&p, 12);
            s.send_to(&announce_reply(tid ^ 1, &TWO_PEERS), from)
                .await
                .unwrap();
            s.send_to(&announce_reply(tid, &TWO_PEERS[..12]), from)
                .await
                .unwrap();
        });
        let r = announce_udp(&url, &req(), &test_opts()).await.unwrap();
        server.await.unwrap();
        assert_eq!(r.peers.len(), 2);
    }

    #[tokio::test]
    async fn error_action_is_reported() {
        let (s, url) = tracker().await;
        let server = tokio::spawn(async move {
            let (p, from) = serve_connect(&s).await;
            let tid = be_u32(&p, 12);
            let mut r = Vec::new();
            r.extend_from_slice(&ACTION_ERROR.to_be_bytes());
            r.extend_from_slice(&tid.to_be_bytes());
            r.extend_from_slice("torrent kayıtlı değil".as_bytes());
            s.send_to(&r, from).await.unwrap();
        });
        let err = announce_udp(&url, &req(), &test_opts()).await.unwrap_err();
        server.await.unwrap();
        assert_eq!(err, "Tracker reddetti: torrent kayıtlı değil");
    }

    #[tokio::test]
    async fn silent_tracker_gives_up_after_max_attempts() {
        let (s, url) = tracker().await;
        let opts = UdpAnnounceOptions {
            base_timeout: Duration::from_millis(50),
            ..test_opts()
        };
        let started = Instant::now();
        let err = announce_udp(&url, &req(), &opts).await.unwrap_err();
        let took = started.elapsed();
        assert_eq!(err, "UDP tracker yanıt vermedi.");
        // 50 + 100 + 200 ms.
        assert!(took >= Duration::from_millis(350), "{took:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
        let mut count = 0;
        let mut b = [0u8; 64];
        while let Ok((n, _)) = s.try_recv_from(&mut b) {
            assert_eq!(n, 16);
            count += 1;
        }
        assert_eq!(count, 3);
    }

    #[tokio::test]
    async fn private_tracker_rejected_without_sending() {
        let (s, url) = tracker().await;
        let opts = UdpAnnounceOptions {
            allow_private: false,
            ..test_opts()
        };
        let err = announce_udp(&url, &req(), &opts).await.unwrap_err();
        assert!(err.contains("yerel ağ"), "{err}");
        let mut b = [0u8; 64];
        let got = tokio::time::timeout(Duration::from_millis(200), s.recv_from(&mut b)).await;
        assert!(got.is_err(), "tracker'a paket gitmemeli");
    }

    #[tokio::test]
    async fn invalid_urls_rejected() {
        for url in [
            "http://127.0.0.1:6969/announce",
            "udp://127.0.0.1/announce",
            "udp://127.0.0.1:0/announce",
            "udp://127.0.0.1:abc",
            "udp://:6969",
            "udp://[::1]/announce",
            "udp://::1:6969",
            "udp://u@127.0.0.1:6969",
        ] {
            assert!(
                announce_udp(url, &req(), &test_opts()).await.is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn parses_url_parts() {
        assert_eq!(
            parse_udp_url("UDP://tracker.example:6969/announce?x=1").unwrap(),
            ("tracker.example".to_string(), 6969)
        );
        assert_eq!(
            parse_udp_url("udp://[::1]:80").unwrap(),
            ("::1".to_string(), 80)
        );
    }

    #[test]
    fn parses_v6_peers_and_zero_interval() {
        let mut b = announce_reply(1, &[]);
        b[8..12].copy_from_slice(&0u32.to_be_bytes());
        let mut peer = [0u8; 18];
        peer[15] = 1;
        peer[16] = 0x1A;
        peer[17] = 0xE1;
        b.extend_from_slice(&peer);
        let r = parse_announce_response(&b, true);
        assert_eq!(r.interval, DEFAULT_ANNOUNCE_INTERVAL);
        assert_eq!(r.peers, vec!["[::1]:6881".parse::<SocketAddr>().unwrap()]);
    }
}
