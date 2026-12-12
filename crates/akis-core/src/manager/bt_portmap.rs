//! K06 / #17: Yönlendiricide port açma: NAT-PMP (RFC 6886), olmazsa PCP (RFC 6887).
//!
//! Ağ geçidi işletim sisteminin varsayılan yolundan bulunur (yalnızca özel ağ adresi: NAT
//! yoksa istek gönderilmez). İstekler bağlı (`connect`) UDP soketinden gider: çekirdek yalnızca
//! ağ geçidinden gelen yanıtı verir, ağdaki başka bir cihaz sahte yanıt veremez. Kayıp pakete
//! karşı 250 ms'den başlayıp ikiye katlanarak dört kez gönderilir (RFC 6886 §3.1).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;

use super::bt_extra::{
    PortProto, decode_natpmp_map_resp, decode_natpmp_public_addr_resp, decode_pcp_map_resp,
    encode_natpmp_map_req, encode_natpmp_public_addr_req, encode_pcp_map_req,
};

/// NAT-PMP ve PCP sunucu kapısı.
pub const PORTMAP_SERVER_PORT: u16 = 5351;
/// İstenen eşleme ömrü (sn); yarısında yenilenir.
pub const MAP_LIFETIME_SECS: u32 = 7200;

/// Arayüzde gösterilen port açma durumu.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortMapStatus {
    /// Ayar açık ve koşullar uygun (gelen bağlantı açık, proxy yok, motor dinliyor).
    pub enabled: bool,
    /// Eşleme şu an geçerli.
    pub active: bool,
    /// "NAT-PMP" ya da "PCP".
    pub protocol: Option<String>,
    pub gateway: Option<String>,
    pub internal_port: u16,
    pub external_port: Option<u16>,
    pub external_ip: Option<String>,
    /// UDP (DHT) de eşlendi.
    pub udp: bool,
    pub error: Option<String>,
}

/// Silinebilmesi için saklanan bir eşleme.
#[derive(Debug, Clone, Copy)]
pub struct Mapping {
    pub gateway: SocketAddr,
    pub pcp: bool,
    pub proto: PortProto,
    pub internal_port: u16,
    pub external_port: u16,
    pub lifetime_secs: u32,
    pub external_ip: Option<IpAddr>,
    nonce: [u8; 12],
    client_ip: IpAddr,
}

/// NAT arkasındaki ağ geçidi adresi mi (RFC 1918 ya da RFC 6598 paylaşılan alan)?
pub fn is_nat_gateway(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || (o[0] == 100 && (o[1] & 0xC0) == 64)
}

/// İşletim sisteminin varsayılan IPv4 ağ geçidi (yalnızca NAT arkasındaysa).
pub fn default_gateway() -> Option<Ipv4Addr> {
    platform_gateway().filter(|g| is_nat_gateway(*g))
}

#[cfg(target_os = "macos")]
fn platform_gateway() -> Option<Ipv4Addr> {
    let out = std::process::Command::new("/sbin/route")
        .args(["-n", "get", "default"])
        .output()
        .ok()?;
    parse_route_get(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(target_os = "linux")]
fn platform_gateway() -> Option<Ipv4Addr> {
    parse_proc_net_route(&std::fs::read_to_string("/proc/net/route").ok()?)
}

#[cfg(windows)]
fn platform_gateway() -> Option<Ipv4Addr> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("route")
        .args(["print", "-4", "0.0.0.0"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    parse_route_print(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn platform_gateway() -> Option<Ipv4Addr> {
    None
}

/// macOS `route -n get default` çıktısındaki `gateway:` satırı.
pub fn parse_route_get(text: &str) -> Option<Ipv4Addr> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("gateway:"))
        .find_map(|g| g.trim().parse().ok())
}

/// Linux `/proc/net/route`: hedefi `00000000` olan satırın ağ geçidi (küçük uçlu onaltılık).
pub fn parse_proc_net_route(text: &str) -> Option<Ipv4Addr> {
    text.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 3 || f[1] != "00000000" {
            return None;
        }
        let g = u32::from_str_radix(f[2], 16).ok().filter(|g| *g != 0)?;
        Some(Ipv4Addr::from(g.to_le_bytes()))
    })
}

/// Windows `route print -4 0.0.0.0`: `0.0.0.0 0.0.0.0 <ağ geçidi> <arabirim> <ölçü>` satırı.
pub fn parse_route_print(text: &str) -> Option<Ipv4Addr> {
    text.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 4 && f[0] == "0.0.0.0" && f[1] == "0.0.0.0" {
            f[2].parse().ok()
        } else {
            None
        }
    })
}

/// Tek istek-yanıt: bağlı soket, yeniden gönderme, yalnızca `accept`ten geçen yanıt.
async fn transact(
    gateway: SocketAddr,
    req: &[u8],
    accept: impl Fn(&[u8]) -> bool,
) -> Result<Vec<u8>, String> {
    let bind = if gateway.ip().is_loopback() {
        "127.0.0.1:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind)
        .await
        .map_err(|e| format!("UDP soketi açılamadı: {e}"))?;
    sock.connect(gateway)
        .await
        .map_err(|e| format!("ağ geçidine bağlanılamadı: {e}"))?;
    let mut wait = Duration::from_millis(250);
    let mut buf = [0u8; 128];
    for _ in 0..4 {
        sock.send(req)
            .await
            .map_err(|e| format!("istek gönderilemedi: {e}"))?;
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            match tokio::time::timeout_at(deadline, sock.recv(&mut buf)).await {
                Ok(Ok(n)) if accept(&buf[..n]) => return Ok(buf[..n].to_vec()),
                // İlgisiz paket: aynı süre içinde beklemeyi sürdür.
                Ok(Ok(_)) => continue,
                // Ağ geçidi kapıyı kapalı bildirdi (ICMP): sunucu yok.
                Ok(Err(e)) => return Err(format!("ağ geçidi port açmayı desteklemiyor ({e})")),
                Err(_) => break,
            }
        }
        wait *= 2;
    }
    Err("ağ geçidi yanıt vermedi".into())
}

fn random_nonce() -> [u8; 12] {
    let mut n = [0u8; 12];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut n);
    n
}

/// Ağ geçidine giden yolda bu makinenin adresi (paket gönderilmez).
async fn local_ip_towards(gateway: SocketAddr) -> Option<IpAddr> {
    let bind = if gateway.ip().is_loopback() {
        "127.0.0.1:0"
    } else {
        "0.0.0.0:0"
    };
    let s = UdpSocket::bind(bind).await.ok()?;
    s.connect(gateway).await.ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

async fn natpmp_map(
    gateway: SocketAddr,
    proto: PortProto,
    internal: u16,
    external: u16,
    lifetime: u32,
) -> Result<Mapping, String> {
    let op = match proto {
        PortProto::Udp => 1u8,
        PortProto::Tcp => 2u8,
    };
    let req = encode_natpmp_map_req(proto, internal, external, lifetime);
    let resp = transact(gateway, &req, |b| {
        b.len() >= 4 && b[0] == 0 && b[1] == 128 + op
    })
    .await?;
    let r = decode_natpmp_map_resp(&resp)?;
    if r.internal_port != internal {
        return Err("NAT-PMP yanıtı başka bir porta ait.".into());
    }
    Ok(Mapping {
        gateway,
        pcp: false,
        proto,
        internal_port: internal,
        external_port: r.external_port,
        lifetime_secs: r.lifetime_secs,
        external_ip: None,
        nonce: [0; 12],
        client_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    })
}

async fn natpmp_public_ip(gateway: SocketAddr) -> Option<Ipv4Addr> {
    let resp = transact(gateway, &encode_natpmp_public_addr_req(), |b| {
        b.len() >= 12 && b[0] == 0 && b[1] == 128
    })
    .await
    .ok()?;
    decode_natpmp_public_addr_resp(&resp).ok()
}

async fn pcp_map(
    gateway: SocketAddr,
    proto: PortProto,
    internal: u16,
    external: u16,
    lifetime: u32,
    nonce: [u8; 12],
) -> Result<Mapping, String> {
    let client_ip = local_ip_towards(gateway)
        .await
        .ok_or("Yerel adres bulunamadı.")?;
    let req = encode_pcp_map_req(client_ip, proto, internal, external, lifetime, nonce);
    let resp = transact(gateway, &req, |b| {
        b.len() >= 60 && b[0] == 2 && b[1] == 0x81 && b[24..36] == nonce
    })
    .await?;
    let r = decode_pcp_map_resp(&resp, Some(nonce))?;
    if r.internal_port != internal {
        return Err("PCP yanıtı başka bir porta ait.".into());
    }
    Ok(Mapping {
        gateway,
        pcp: true,
        proto,
        internal_port: internal,
        external_port: r.external_port,
        lifetime_secs: r.lifetime_secs,
        external_ip: r.external_ip,
        nonce,
        client_ip,
    })
}

/// Port eşler ya da yeniler. `prev` verilirse aynı protokol ve (PCP'de) aynı nonce kullanılır;
/// yoksa önce NAT-PMP, olmazsa PCP denenir.
pub async fn map_port(
    gateway: SocketAddr,
    proto: PortProto,
    port: u16,
    prev: Option<&Mapping>,
) -> Result<Mapping, String> {
    map_port_for(gateway, proto, port, prev, MAP_LIFETIME_SECS).await
}

/// `map_port`, istenen ömürle.
pub async fn map_port_for(
    gateway: SocketAddr,
    proto: PortProto,
    port: u16,
    prev: Option<&Mapping>,
    lifetime: u32,
) -> Result<Mapping, String> {
    let external = prev.map_or(port, |m| m.external_port);
    match prev {
        Some(m) if m.pcp => {
            return pcp_map(gateway, proto, port, external, lifetime, m.nonce).await;
        }
        Some(_) => return natpmp_map(gateway, proto, port, external, lifetime).await,
        None => {}
    }
    match natpmp_map(gateway, proto, port, external, lifetime).await {
        Ok(mut m) => {
            m.external_ip = natpmp_public_ip(gateway).await.map(IpAddr::V4);
            Ok(m)
        }
        Err(e1) => pcp_map(gateway, proto, port, external, lifetime, random_nonce())
            .await
            .map_err(|e2| format!("NAT-PMP: {e1}; PCP: {e2}")),
    }
}

/// Eşlemeyi siler (ömür 0). Hata yok sayılır: eşleme zaten süresi dolunca kalkar.
pub async fn unmap_port(m: &Mapping) {
    let req: Vec<u8> = if m.pcp {
        encode_pcp_map_req(m.client_ip, m.proto, m.internal_port, 0, 0, m.nonce).to_vec()
    } else {
        encode_natpmp_map_req(m.proto, m.internal_port, 0, 0).to_vec()
    };
    let pcp = m.pcp;
    let _ = transact(m.gateway, &req, |b| {
        if pcp {
            b.len() >= 4 && b[0] == 2 && b[1] == 0x81
        } else {
            b.len() >= 4 && b[0] == 0 && b[1] >= 128
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_parsers() {
        let mac = "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.168.1.1\n  interface: en0\n";
        assert_eq!(parse_route_get(mac), Some(Ipv4Addr::new(192, 168, 1, 1)));
        let linux = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\nwlan0\t0000A8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\nwlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\n";
        assert_eq!(
            parse_proc_net_route(linux),
            Some(Ipv4Addr::new(192, 168, 1, 1))
        );
        let win = "IPv4 Route Table\n===\nActive Routes:\nNetwork Destination        Netmask          Gateway       Interface  Metric\n          0.0.0.0          0.0.0.0      10.0.0.138      10.0.0.23     35\n===\n";
        assert_eq!(parse_route_print(win), Some(Ipv4Addr::new(10, 0, 0, 138)));
        assert_eq!(parse_route_get("gateway: link#5"), None);
    }

    /// Gerçek yönlendiricide kısa ömürlü eşleme ve silme (yalnızca elle:
    /// `AKIS_LIVE_PORTMAP=1 cargo test -p akis-core --lib live_router -- --ignored --nocapture`).
    /// Port dinlenmez; dış adres yazdırılmaz.
    #[tokio::test]
    #[ignore]
    async fn live_router_map_and_unmap() {
        if std::env::var("AKIS_LIVE_PORTMAP").as_deref() != Ok("1") {
            return;
        }
        let gw = default_gateway().expect("NAT arkasında varsayılan ağ geçidi yok");
        let gw = SocketAddr::new(gw.into(), PORTMAP_SERVER_PORT);
        let port = 46881;
        let t0 = std::time::Instant::now();
        let m = map_port_for(gw, PortProto::Tcp, port, None, 120).await;
        match &m {
            Ok(m) => println!(
                "eşlendi: {} {} -> dış {}, ömür {} sn, dış adres {}, {} ms",
                if m.pcp { "PCP" } else { "NAT-PMP" },
                m.internal_port,
                m.external_port,
                m.lifetime_secs,
                if m.external_ip.is_some() {
                    "alındı"
                } else {
                    "yok"
                },
                t0.elapsed().as_millis()
            ),
            Err(e) => println!("eşlenemedi: {e} ({} ms)", t0.elapsed().as_millis()),
        }
        if let Ok(m) = m {
            let u = map_port_for(gw, PortProto::Udp, port, None, 120).await;
            println!(
                "UDP: {}",
                u.as_ref()
                    .map_or_else(|e| e.clone(), |u| format!("dış {}", u.external_port))
            );
            unmap_port(&m).await;
            if let Ok(u) = u {
                unmap_port(&u).await;
            }
            println!("silindi");
        }
    }

    #[test]
    fn only_private_gateways_count_as_nat() {
        assert!(is_nat_gateway(Ipv4Addr::new(192, 168, 0, 1)));
        assert!(is_nat_gateway(Ipv4Addr::new(10, 1, 2, 3)));
        assert!(is_nat_gateway(Ipv4Addr::new(172, 16, 0, 1)));
        assert!(is_nat_gateway(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_nat_gateway(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_nat_gateway(Ipv4Addr::new(8, 8, 8, 8)));
    }
}
