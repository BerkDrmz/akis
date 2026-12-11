//! BitTorrent tracker duyurusu: ortak istek / yanıt türleri ve HTTP(S) tracker (BEP 3, BEP 23
//! sıkışık eş listesi, BEP 7 IPv6 `peers6`). UDP tracker `bt_udp.rs` içinde (BEP 15).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use super::bencode::{BValue, CLIENT_USER_AGENT, decode_bencode};

/// Tracker'ın önerdiği aralık bundan kısa olsa da daha sık duyurulmaz.
pub const MIN_ANNOUNCE_INTERVAL: Duration = Duration::from_secs(60);
/// Tracker aralık söylemezse.
pub const DEFAULT_ANNOUNCE_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Tek bir duyurunun en uzun süresi.
pub const ANNOUNCE_TIMEOUT: Duration = Duration::from_secs(15);
/// Yanıt gövdesi üst sınırı (kötü niyetli tracker belleği şişirmesin).
const MAX_ANNOUNCE_BODY: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnounceEvent {
    None,
    Started,
    Completed,
    Stopped,
}

impl AnnounceEvent {
    /// HTTP tracker'daki `event=` değeri.
    pub fn as_http(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Started => Some("started"),
            Self::Completed => Some("completed"),
            Self::Stopped => Some("stopped"),
        }
    }

    /// UDP tracker'daki olay numarası (BEP 15).
    pub fn as_udp(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Completed => 1,
            Self::Started => 2,
            Self::Stopped => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AnnounceRequest {
    pub info_hash: [u8; 20],
    pub peer_id: [u8; 20],
    /// Gelen bağlantıları dinlediğimiz port (dinlemiyorsak 0 değil, yine de geçerli bir port).
    pub port: u16,
    pub uploaded: u64,
    pub downloaded: u64,
    pub left: u64,
    pub event: AnnounceEvent,
    pub numwant: u32,
    /// Oturum boyunca sabit rastgele anahtar (IP değişse de tracker bizi tanısın).
    pub key: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnnounceResponse {
    pub interval: Duration,
    pub min_interval: Option<Duration>,
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    pub peers: Vec<SocketAddr>,
    pub warning: Option<String>,
}

impl AnnounceResponse {
    /// Bir sonraki duyuruya kadar beklenecek süre (en az `MIN_ANNOUNCE_INTERVAL`).
    pub fn next_after(&self) -> Duration {
        let base = self
            .min_interval
            .unwrap_or(self.interval)
            .max(self.interval);
        base.max(MIN_ANNOUNCE_INTERVAL)
    }
}

/// 6 baytlık sıkışık IPv4 eş listesini çözer (BEP 23).
pub fn parse_compact_v4(raw: &[u8]) -> Vec<SocketAddr> {
    let (chunks, _) = raw.as_chunks::<6>();
    chunks
        .iter()
        .filter_map(|c| {
            let port = u16::from_be_bytes([c[4], c[5]]);
            (port != 0)
                .then(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::new(c[0], c[1], c[2], c[3])), port))
        })
        .collect()
}

/// 18 baytlık sıkışık IPv6 eş listesini çözer (BEP 7).
pub fn parse_compact_v6(raw: &[u8]) -> Vec<SocketAddr> {
    let (chunks, _) = raw.as_chunks::<18>();
    chunks
        .iter()
        .filter_map(|c| {
            let mut ip = [0u8; 16];
            ip.copy_from_slice(&c[..16]);
            let port = u16::from_be_bytes([c[16], c[17]]);
            (port != 0).then(|| SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip)), port))
        })
        .collect()
}

/// HTTP tracker yanıtını çözer: sıkışık veya sözlük biçimli eş listesi, `peers6`, hata ve uyarı.
pub fn parse_http_announce(body: &[u8]) -> Result<AnnounceResponse, String> {
    let bv = decode_bencode(body).map_err(|e| format!("Tracker yanıtı okunamadı: {e}"))?;
    if bv.as_dict().is_none() {
        return Err("Tracker yanıtı sözlük değil.".into());
    }
    if let Some(fail) = bv.get("failure reason").and_then(BValue::as_str) {
        return Err(format!("Tracker reddetti: {fail}"));
    }
    let secs = |k: &str| {
        bv.get(k)
            .and_then(BValue::as_i64)
            .filter(|n| *n > 0)
            .map(|n| Duration::from_secs(n.min(24 * 3600) as u64))
    };
    let count = |k: &str| {
        bv.get(k)
            .and_then(BValue::as_i64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let mut peers = Vec::new();
    match bv.get("peers") {
        Some(BValue::Bytes(raw)) => peers.extend(parse_compact_v4(raw)),
        Some(BValue::List(items)) => {
            for it in items {
                let ip = it
                    .get("ip")
                    .and_then(BValue::as_str)
                    .and_then(|s| s.parse::<IpAddr>().ok());
                let port = it
                    .get("port")
                    .and_then(BValue::as_i64)
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|p| *p != 0);
                if let (Some(ip), Some(port)) = (ip, port) {
                    peers.push(SocketAddr::new(ip, port));
                }
            }
        }
        _ => {}
    }
    if let Some(raw) = bv.get("peers6").and_then(BValue::as_bytes) {
        peers.extend(parse_compact_v6(raw));
    }
    peers.sort();
    peers.dedup();
    Ok(AnnounceResponse {
        interval: secs("interval").unwrap_or(DEFAULT_ANNOUNCE_INTERVAL),
        min_interval: secs("min interval"),
        seeders: count("complete"),
        leechers: count("incomplete"),
        peers,
        warning: bv.get("warning message").and_then(BValue::as_str),
    })
}

/// Baytları URL sorgusu için yüzde kodlar (`info_hash`, `peer_id`).
fn url_bytes(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len() * 3);
    for &c in b {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// HTTP(S) tracker'a duyuru yapar. Adres denetimi (SSRF) çağıranın işidir.
pub async fn announce_http(
    client: &reqwest::Client,
    url: &str,
    req: &AnnounceRequest,
) -> Result<AnnounceResponse, String> {
    let sep = if url.contains('?') { '&' } else { '?' };
    let mut ann = format!(
        "{url}{sep}info_hash={}&peer_id={}&port={}&uploaded={}&downloaded={}&left={}&compact=1&numwant={}&key={:08x}",
        url_bytes(&req.info_hash),
        url_bytes(&req.peer_id),
        req.port,
        req.uploaded,
        req.downloaded,
        req.left,
        req.numwant,
        req.key,
    );
    if let Some(ev) = req.event.as_http() {
        ann.push_str("&event=");
        ann.push_str(ev);
    }
    let send = client
        .get(&ann)
        .header(reqwest::header::USER_AGENT, CLIENT_USER_AGENT)
        .send();
    let resp = match tokio::time::timeout(ANNOUNCE_TIMEOUT, send).await {
        Err(_) => return Err("Tracker zaman aşımına uğradı.".into()),
        Ok(Err(e)) => return Err(format!("Tracker'a ulaşılamadı: {e}")),
        Ok(Ok(r)) => r,
    };
    if !resp.status().is_success() {
        return Err(format!("Tracker HTTP {} döndürdü.", resp.status().as_u16()));
    }
    let mut body = Vec::new();
    let mut resp = resp;
    loop {
        let chunk = match tokio::time::timeout(ANNOUNCE_TIMEOUT, resp.chunk()).await {
            Err(_) => return Err("Tracker yanıtı yarıda kaldı.".into()),
            Ok(Err(e)) => return Err(format!("Tracker yanıtı okunamadı: {e}")),
            Ok(Ok(c)) => c,
        };
        let Some(chunk) = chunk else { break };
        if body.len() + chunk.len() > MAX_ANNOUNCE_BODY {
            return Err("Tracker yanıtı çok büyük.".into());
        }
        body.extend_from_slice(&chunk);
    }
    parse_http_announce(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compact_dict_and_v6_peers() {
        let mut body =
            b"d8:completei3e10:incompletei7e8:intervali900e12:min intervali120e5:peers12:".to_vec();
        body.extend_from_slice(&[1, 2, 3, 4, 0x1A, 0xE1, 5, 6, 7, 8, 0, 0]);
        body.extend_from_slice(b"6:peers618:");
        let mut v6 = [0u8; 18];
        v6[15] = 1;
        v6[16] = 0x1A;
        v6[17] = 0xE2;
        body.extend_from_slice(&v6);
        body.push(b'e');
        let r = parse_http_announce(&body).unwrap();
        assert_eq!(r.seeders, Some(3));
        assert_eq!(r.leechers, Some(7));
        assert_eq!(r.interval, Duration::from_secs(900));
        assert_eq!(r.next_after(), Duration::from_secs(900));
        // Port 0 olan eş atılır.
        assert_eq!(r.peers.len(), 2);
        assert!(r.peers.contains(&"1.2.3.4:6881".parse().unwrap()));
        assert!(r.peers.contains(&"[::1]:6882".parse().unwrap()));

        let dict = b"d8:intervali30e5:peersld2:ip7:9.9.9.94:porti51413eeee";
        let r = parse_http_announce(dict).unwrap();
        assert_eq!(r.peers, vec!["9.9.9.9:51413".parse().unwrap()]);
        // Çok kısa aralık en az bir dakikaya çekilir.
        assert_eq!(r.next_after(), MIN_ANNOUNCE_INTERVAL);

        let err = parse_http_announce(b"d14:failure reason5:yasake").unwrap_err();
        assert!(err.contains("yasak"), "{err}");
        assert_eq!(url_bytes(&[0x12, b'a', b' ']), "%12a%20");
    }
}
