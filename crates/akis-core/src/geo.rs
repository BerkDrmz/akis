//! Sunucu konumu (C03): yerel IP → ülke tablosu, gidiş-dönüş süresi (yakın / orta / uzak),
//! yerel ağ, proxy ve CDN.
//!
//! Tablo DB-IP "IP to Country Lite"tan (CC BY 4.0) üretilir ve programa gömülür
//! (`build.rs`, `examples/geo_table.rs`); hiçbir konum isteği dışarı gitmez. Ölçüm yalnızca bir
//! TCP bağlantısı açıp kapatır: sunucuya HTTP isteği gönderilmez (tek kullanımlık bağlantılar
//! bozulmasın). CDN adı gerçek indirmenin yanıt başlıklarından öğrenilir (sunucu profili).

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use reqwest::header::HeaderMap;
use serde::Serialize;

use crate::net::Network;

static SOURCE: &str = include_str!(concat!(env!("OUT_DIR"), "/geo_source.txt"));
static CODES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/geo_codes.bin"));
static V4: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/geo_v4.bin"));
static V4_CODES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/geo_v4c.bin"));
static V6: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/geo_v6.bin"));
static V6_CODES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/geo_v6c.bin"));

/// Tablonun kaynağı, ör. `dbip-country-lite-2026-12`.
pub fn source() -> &'static str {
    SOURCE
}

/// Adresin ülkesi (ISO 3166 iki harf, ör. `DE`). Yerel ağ adresleri ve tabloda ülkesi
/// olmayanlar için `None`.
pub fn country(ip: IpAddr) -> Option<&'static str> {
    let ip = unmapped(ip);
    if is_local(ip) {
        return None;
    }
    let i = match ip {
        IpAddr::V4(a) => V4_CODES[last_start_at_most(V4, 4, u32::from(a) as u64)?],
        IpAddr::V6(a) => V6_CODES[last_start_at_most(V6, 8, (u128::from(a) >> 64) as u64)?],
    } as usize;
    let code = std::str::from_utf8(&CODES[i * 2..i * 2 + 2]).ok()?;
    // DB-IP ayrılmış / bilinmeyen bloklar için `ZZ` yazar.
    (code != "ZZ").then_some(code)
}

/// `starts` içinde `key`'den büyük olmayan son başlangıcın sırası (aralıklar boşluksuz).
fn last_start_at_most(starts: &[u8], width: usize, key: u64) -> Option<usize> {
    let at = |i: usize| {
        let mut b = [0u8; 8];
        b[..width].copy_from_slice(&starts[i * width..(i + 1) * width]);
        u64::from_le_bytes(b)
    };
    let (mut lo, mut hi) = (0usize, starts.len() / width);
    // İlk `at(i) > key` olan i.
    while lo < hi {
        let mid = (lo + hi) / 2;
        if at(mid) <= key {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo.checked_sub(1)
}

fn unmapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(a) => a.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// İnternette yönlendirilmeyen adres: aynı makine, yerel ağ, bağlantı yerel, taşıyıcı NAT.
pub fn is_local(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(a) => {
            let [o1, o2, ..] = a.octets();
            a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                // 100.64.0.0/10 taşıyıcı NAT.
                || (o1 == 100 && (64..128).contains(&o2))
        }
        IpAddr::V6(a) => {
            let s = a.segments()[0];
            a.is_loopback()
                || a.is_unspecified()
                // fc00::/7 benzersiz yerel, fe80::/10 bağlantı yerel.
                || (s & 0xfe00) == 0xfc00
                || (s & 0xffc0) == 0xfe80
        }
    }
}

/// Kendi adres bloklarını yayımlayan, aynı adresi dünyanın her yerinden duyuran (anycast) CDN'ler.
/// Kaynak: <https://www.cloudflare.com/ips/>, <https://api.fastly.com/public-ip-list> (2026-12).
/// Bu adreslerin tablodaki ülkesi şirketin kayıt yeridir, sunucunun yeri değil.
const ANYCAST: &[(&str, &[&str])] = &[
    (
        "Cloudflare",
        &[
            "173.245.48.0/20",
            "103.21.244.0/22",
            "103.22.200.0/22",
            "103.31.4.0/22",
            "141.101.64.0/18",
            "108.162.192.0/18",
            "190.93.240.0/20",
            "188.114.96.0/20",
            "197.234.240.0/22",
            "198.41.128.0/17",
            "162.158.0.0/15",
            "104.16.0.0/13",
            "104.24.0.0/14",
            "172.64.0.0/13",
            "131.0.72.0/22",
            "2400:cb00::/32",
            "2606:4700::/32",
            "2803:f800::/32",
            "2405:b500::/32",
            "2405:8100::/32",
            "2a06:98c0::/29",
            "2c0f:f248::/32",
        ],
    ),
    (
        "Fastly",
        &[
            "23.235.32.0/20",
            "43.249.72.0/22",
            "90.98.0.0/17",
            "90.98.128.0/18",
            "103.244.50.0/24",
            "103.245.222.0/23",
            "103.245.224.0/24",
            "104.156.80.0/20",
            "140.248.64.0/18",
            "140.248.128.0/17",
            "146.75.0.0/17",
            "151.101.0.0/16",
            "157.52.64.0/18",
            "167.82.0.0/17",
            "167.82.128.0/20",
            "167.82.160.0/20",
            "167.82.224.0/20",
            "172.111.64.0/18",
            "185.31.16.0/22",
            "199.27.72.0/21",
            "199.232.0.0/16",
            "2a04:4e40::/32",
            "2a04:4e42::/31",
            "2a04:4e44::/32",
        ],
    ),
];

/// Adres, bloklarını yayımlayan bir CDN'in mi (indirme yapılmadan da bilinir).
pub fn cdn_from_ip(ip: IpAddr) -> Option<&'static str> {
    let ip = unmapped(ip);
    let (bits, width) = match ip {
        IpAddr::V4(a) => (u32::from(a) as u128, 32),
        IpAddr::V6(a) => (u128::from(a), 128),
    };
    ANYCAST.iter().find_map(|(name, blocks)| {
        blocks
            .iter()
            .any(|b| {
                let (net, len) = b.split_once('/').expect("blok");
                let (Ok(net), Ok(len)) = (net.parse::<IpAddr>(), len.parse::<u32>()) else {
                    return false;
                };
                let net = match (net, ip) {
                    (IpAddr::V4(n), IpAddr::V4(_)) => u32::from(n) as u128,
                    (IpAddr::V6(n), IpAddr::V6(_)) => u128::from(n),
                    _ => return false,
                };
                let shift = width - len;
                shift >= width || (bits >> shift) == (net >> shift)
            })
            .then_some(*name)
    })
}

/// Yanıt başlıklarından CDN / kenar ağı adı.
pub fn cdn_from_headers(h: &HeaderMap) -> Option<&'static str> {
    let get = |k: &str| {
        h.get(k)
            .and_then(|v| v.to_str().ok())
            .map(str::to_ascii_lowercase)
    };
    let has = |k: &str| h.contains_key(k);
    let server = get("server").unwrap_or_default();
    let via = get("via").unwrap_or_default();
    let found = if has("cf-ray") || server.starts_with("cloudflare") {
        "Cloudflare"
    } else if has("x-amz-cf-id") || has("x-amz-cf-pop") || via.contains("cloudfront") {
        "Amazon CloudFront"
    } else if has("x-fastly-request-id")
        || has("fastly-debug-digest")
        || (has("x-served-by") && get("x-served-by").is_some_and(|v| v.contains("cache-")))
    {
        "Fastly"
    } else if server.starts_with("akamai")
        || has("x-akamai-transformed")
        || has("akamai-grn")
        || has("x-akamai-request-id")
    {
        "Akamai"
    } else if has("x-azure-ref") || has("x-msedge-ref") {
        "Azure Front Door"
    } else if via.contains("google") || server == "google frontend" {
        "Google Cloud CDN"
    } else if server.starts_with("bunnycdn") || has("cdn-requestid") {
        "Bunny CDN"
    } else if server.starts_with("cdn77") || has("x-77-cache") {
        "CDN77"
    } else if server.starts_with("keycdn") {
        "KeyCDN"
    } else if has("x-iinfo") || get("x-cdn").is_some_and(|v| v.contains("imperva")) {
        "Imperva"
    } else if has("x-sucuri-id") {
        "Sucuri"
    } else if has("x-vercel-id") {
        "Vercel"
    } else if has("x-nf-request-id") || server == "netlify" {
        "Netlify"
    } else {
        return None;
    };
    Some(found)
}

/// Gidiş-dönüş süresine göre uzaklık.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Distance {
    /// Yerel ağ ya da aynı makine.
    Local,
    /// ≤ 40 ms: aynı ülke ya da komşu.
    Near,
    /// ≤ 120 ms: aynı kıta.
    Medium,
    /// Daha uzun: okyanus ötesi ya da uydu.
    Far,
}

impl Distance {
    pub fn of(rtt_ms: u64) -> Self {
        match rtt_ms {
            0..=40 => Distance::Near,
            41..=120 => Distance::Medium,
            _ => Distance::Far,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Distance::Local => "yerel ağ",
            Distance::Near => "yakın",
            Distance::Medium => "orta",
            Distance::Far => "uzak",
        }
    }
}

/// Bir sunucunun yeri.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerLocation {
    /// Adresteki sunucu adı.
    pub host: String,
    /// Ölçülen adres (proxy varsa proxy'nin adresi).
    pub ip: Option<String>,
    /// ISO 3166 iki harf; yerel ağda ve bilinmeyende `None`.
    pub country: Option<String>,
    pub rtt_ms: Option<u64>,
    pub distance: Option<Distance>,
    /// Bağlantı bu proxy üzerinden gider (parolasız `şema://ad:port`); konum ve süre proxy'nin.
    pub proxy: Option<String>,
    /// CDN: gerçek indirmenin yanıt başlıklarından ya da yayımlanmış CDN adres bloklarından.
    /// Varken ülke sunucunun değil şirketin kayıt yeridir; süre daha doğru bir göstergedir.
    pub cdn: Option<String>,
    /// Tablonun kaynağı (atıf için).
    pub source: String,
}

/// Gidiş-dönüş ölçümünde bir deneme en çok bu kadar bekler.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Adresin sunucusunu (ya da arada proxy varsa proxy'yi) bulur: ad bu ağ ayarındaki DNS ile
/// çözülür, ülke tablodan okunur, gidiş-dönüş üç TCP bağlantısının en kısasıdır.
pub async fn locate(network: &Network, url: &str) -> Result<ServerLocation, String> {
    let u = url::Url::parse(url).map_err(|_| "Geçersiz bağlantı.".to_string())?;
    let host = u
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or("Bağlantıda sunucu adı yok.")?
        .trim_matches(['[', ']'])
        .to_string();
    let port = u.port_or_known_default().unwrap_or(match u.scheme() {
        "ftps" => 990,
        _ => 21,
    });
    let proxy = network
        .proxy_for(&host)
        .and_then(|p| url::Url::parse(&p).ok());
    let (target, target_port) = match &proxy {
        Some(p) => (
            p.host_str()
                .ok_or("Proxy adresi eksik.")?
                .trim_matches(['[', ']'])
                .to_string(),
            p.port_or_known_default().unwrap_or(1080),
        ),
        None => (host.clone(), port),
    };
    let ip = match target.parse::<IpAddr>() {
        Ok(ip) => ip,
        Err(_) => network
            .resolve(&target)
            .await
            .map_err(|e| format!("Sunucunun adı çözülemedi: {e}"))?
            .into_iter()
            .next()
            .ok_or("Sunucunun adı çözülemedi.")?,
    };
    let mut best: Option<Duration> = None;
    for _ in 0..3 {
        let t0 = Instant::now();
        if let Ok(Ok(_s)) = tokio::time::timeout(
            PROBE_TIMEOUT,
            network.socket_to(SocketAddr::new(ip, target_port)),
        )
        .await
        {
            let d = t0.elapsed();
            best = Some(best.map_or(d, |b| b.min(d)));
        }
    }
    let rtt_ms = best.map(|d| d.as_millis() as u64);
    let local = is_local(ip);
    Ok(ServerLocation {
        host,
        ip: Some(unmapped(ip).to_string()),
        country: country(ip).map(str::to_string),
        rtt_ms,
        distance: if local {
            Some(Distance::Local)
        } else {
            rtt_ms.map(Distance::of)
        },
        cdn: if proxy.is_none() {
            cdn_from_ip(ip).map(str::to_string)
        } else {
            None
        },
        proxy: proxy.map(|p| {
            format!(
                "{}://{}:{}",
                p.scheme(),
                p.host_str().unwrap_or_default(),
                p.port_or_known_default().unwrap_or(1080)
            )
        }),
        source: SOURCE.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn table_finds_well_known_blocks() {
        assert!(source().starts_with("dbip-country-lite-"));
        // Tablonun ilk ve son aralıkları, sınırlar.
        assert_eq!(country(ip("0.0.0.0")), None);
        // APNIC'in 1.0.0.0/24'ü Avustralya, 1.0.1.0/24'ü Çin (tablonun ilk satırları).
        assert_eq!(country(ip("1.0.0.1")), Some("AU"));
        assert_eq!(country(ip("1.0.1.1")), Some("CN"));
        // Eşlenmiş IPv6 IPv4 gibi bakılır.
        assert_eq!(country(ip("::ffff:1.0.0.1")), Some("AU"));
        // Her ülke kodu iki büyük harf.
        for c in CODES.chunks(2) {
            assert!(c.iter().all(u8::is_ascii_uppercase), "{c:?}");
        }
        // Başlangıçlar sıralı, ilk aralık sıfırdan başlar.
        for (starts, w) in [(V4, 4), (V6, 8)] {
            assert_eq!(starts.len() % w, 0);
            let at = |i: usize| {
                let mut b = [0u8; 8];
                b[..w].copy_from_slice(&starts[i * w..(i + 1) * w]);
                u64::from_le_bytes(b)
            };
            assert_eq!(at(0), 0);
            assert!((1..starts.len() / w).all(|i| at(i - 1) < at(i)));
        }
        assert_eq!(V4.len() / 4, V4_CODES.len());
        assert_eq!(V6.len() / 8, V6_CODES.len());
    }

    #[test]
    fn local_addresses_have_no_country() {
        for a in [
            "127.0.0.1",
            "10.1.2.3",
            "172.20.0.1",
            "192.168.1.10",
            "169.254.3.4",
            "100.100.0.1",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:192.168.0.1",
        ] {
            assert!(is_local(ip(a)), "{a}");
            assert_eq!(country(ip(a)), None, "{a}");
        }
        for a in ["1.1.1.1", "8.8.8.8", "2606:4700::1111", "100.128.0.1"] {
            assert!(!is_local(ip(a)), "{a}");
        }
    }

    #[test]
    fn anycast_cdn_blocks() {
        assert_eq!(cdn_from_ip(ip("104.16.1.1")), Some("Cloudflare"));
        assert_eq!(cdn_from_ip(ip("2606:4700::1111")), Some("Cloudflare"));
        assert_eq!(cdn_from_ip(ip("151.101.129.176")), Some("Fastly"));
        assert_eq!(cdn_from_ip(ip("2a04:4e43::1")), Some("Fastly"));
        assert_eq!(cdn_from_ip(ip("::ffff:151.101.1.1")), Some("Fastly"));
        assert_eq!(cdn_from_ip(ip("8.8.8.8")), None);
        assert_eq!(cdn_from_ip(ip("104.32.0.1")), None);
    }

    #[test]
    fn distance_classes() {
        assert_eq!(Distance::of(3), Distance::Near);
        assert_eq!(Distance::of(40), Distance::Near);
        assert_eq!(Distance::of(41), Distance::Medium);
        assert_eq!(Distance::of(120), Distance::Medium);
        assert_eq!(Distance::of(250), Distance::Far);
    }

    #[test]
    fn cdn_is_read_from_headers() {
        let h = |pairs: &[(&'static str, &'static str)]| {
            let mut m = HeaderMap::new();
            for (k, v) in pairs {
                m.insert(*k, v.parse().unwrap());
            }
            cdn_from_headers(&m)
        };
        assert_eq!(h(&[("cf-ray", "8a1b2c-IST")]), Some("Cloudflare"));
        assert_eq!(h(&[("server", "cloudflare")]), Some("Cloudflare"));
        assert_eq!(
            h(&[("via", "1.1 abc.cloudfront.net (CloudFront)")]),
            Some("Amazon CloudFront")
        );
        assert_eq!(
            h(&[("x-served-by", "cache-fra-etou8220123-FRA")]),
            Some("Fastly")
        );
        assert_eq!(h(&[("server", "AkamaiGHost")]), Some("Akamai"));
        assert_eq!(h(&[("server", "BunnyCDN-DE1-1042")]), Some("Bunny CDN"));
        assert_eq!(h(&[("server", "nginx"), ("x-served-by", "web-3")]), None);
        assert_eq!(h(&[]), None);
    }

    #[tokio::test]
    async fn locates_a_local_server() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                drop(s);
            }
        });
        let loc = locate(
            &Network::default(),
            &format!("http://127.0.0.1:{port}/a.bin"),
        )
        .await
        .unwrap();
        assert_eq!(loc.host, "127.0.0.1");
        assert_eq!(loc.ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(loc.country, None);
        assert_eq!(loc.distance, Some(Distance::Local));
        assert!(loc.rtt_ms.is_some());
        assert_eq!(loc.proxy, None);
        // Kapalı kapı: süre ölçülemez ama yer yine yerel ağ.
        let closed = locate(&Network::default(), "http://127.0.0.1:9/a.bin")
            .await
            .unwrap();
        assert_eq!(closed.rtt_ms, None);
        assert_eq!(closed.distance, Some(Distance::Local));
    }
}
