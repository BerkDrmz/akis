//! Yerel eş keşfi (BEP 14, LPD): aynı yerel ağdaki istemciler, çok noktaya yayınla
//! (239.192.152.143:6771) hangi torrentleri hangi portta paylaştıklarını duyurur.
//!
//! İleti HTTP'ye benzer ama yanıtı yoktur:
//!
//! ```text
//! BT-SEARCH * HTTP/1.1\r\n
//! Host: 239.192.152.143:6771\r\n
//! Port: 6881\r\n
//! Infohash: <40 onaltılık>\r\n      (birden çok olabilir)
//! cookie: <rastgele>\r\n            (kendi duyurumuzu tanımak için)
//! \r\n\r\n
//! ```
//!
//! Bu modül yalnızca iletiyi ve soketi kurar; neyin duyurulacağına ve gelen duyurunun
//! hangi torrente eş ekleyeceğine motor (`bt_engine.rs`) karar verir.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

use tokio::net::UdpSocket;

pub const LPD_GROUP: Ipv4Addr = Ipv4Addr::new(239, 192, 152, 143);
pub const LPD_PORT: u16 = 6771;
/// Tek pakette en çok bu kadar torrent (paket ~1 KB'ın altında kalır).
pub const MAX_HASHES_PER_PACKET: usize = 16;
/// Bundan büyük paket LPD değildir, okunmaz.
pub const MAX_PACKET: usize = 1400;

pub fn lpd_addr() -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(LPD_GROUP, LPD_PORT))
}

/// Çözülmüş duyuru.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announce {
    pub port: u16,
    pub info_hashes: Vec<[u8; 20]>,
    pub cookie: Option<String>,
}

pub fn encode_announce(port: u16, info_hashes: &[[u8; 20]], cookie: &str) -> Vec<u8> {
    let mut s = format!("BT-SEARCH * HTTP/1.1\r\nHost: {LPD_GROUP}:{LPD_PORT}\r\nPort: {port}\r\n");
    for h in info_hashes.iter().take(MAX_HASHES_PER_PACKET) {
        s.push_str("Infohash: ");
        for b in h {
            s.push_str(&format!("{b:02x}"));
        }
        s.push_str("\r\n");
    }
    s.push_str(&format!("cookie: {cookie}\r\n\r\n\r\n"));
    s.into_bytes()
}

/// Gelen paketi çözer; biçim bozuksa, port ya da torrent yoksa `None`.
pub fn parse_announce(buf: &[u8]) -> Option<Announce> {
    if buf.len() > MAX_PACKET {
        return None;
    }
    let text = std::str::from_utf8(buf).ok()?;
    let mut lines = text.split("\r\n");
    if !lines.next()?.eq_ignore_ascii_case("BT-SEARCH * HTTP/1.1") {
        return None;
    }
    let mut port = None;
    let mut hashes = Vec::new();
    let mut cookie = None;
    for line in lines {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "port" => port = v.parse::<u16>().ok().filter(|p| *p != 0),
            "infohash" if hashes.len() < MAX_HASHES_PER_PACKET * 4 => {
                if let Some(h) = hex20(v)
                    && !hashes.contains(&h)
                {
                    hashes.push(h);
                }
            }
            "cookie" if v.len() <= 64 => cookie = Some(v.to_string()),
            _ => {}
        }
    }
    (!hashes.is_empty()).then_some(Announce {
        port: port?,
        info_hashes: hashes,
        cookie,
    })
}

fn hex20(s: &str) -> Option<[u8; 20]> {
    if s.len() != 40 {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// LPD soketi. `join` ise 6771'e (başka istemcilerle paylaşarak) bağlanır ve gruba katılır;
/// değilse (testlerde) verilen adrese bağlanır. `iface` verilirse yalnızca o bağdaştırıcı.
pub fn open_socket(bind: SocketAddr, join: bool, iface: Option<&str>) -> io::Result<UdpSocket> {
    let std_sock = bind_shared(bind)?;
    std_sock.set_nonblocking(true)?;
    let sock = UdpSocket::from_std(std_sock)?;
    if let Some(i) = iface {
        crate::tcp::bind_udp_interface(&sock, i, false)?;
    }
    if join {
        let local = iface
            .and_then(interface_ipv4)
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        sock.join_multicast_v4(LPD_GROUP, local)?;
        // Aynı bilgisayardaki başka istemci de duysun; kendi paketimizi çerezle ayırırız.
        sock.set_multicast_loop_v4(true)?;
        sock.set_multicast_ttl_v4(1)?;
    }
    Ok(sock)
}

/// Aynı portu başka LPD istemcileri de dinler: SO_REUSEADDR + SO_REUSEPORT ile bağlanır.
#[cfg(unix)]
fn bind_shared(bind: SocketAddr) -> io::Result<std::net::UdpSocket> {
    use std::os::fd::FromRawFd;
    let SocketAddr::V4(v4) = bind else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "LPD yalnızca IPv4",
        ));
    };
    // SAFETY: yeni soket; hata olursa kapatılır, olmazsa sahipliği std soketine geçer.
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let one: libc::c_int = 1;
        for opt in [libc::SO_REUSEADDR, libc::SO_REUSEPORT] {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                opt,
                &one as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        let mut sa: libc::sockaddr_in = std::mem::zeroed();
        #[cfg(target_os = "macos")]
        {
            sa.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        }
        sa.sin_family = libc::AF_INET as libc::sa_family_t;
        sa.sin_port = v4.port().to_be();
        sa.sin_addr = libc::in_addr {
            s_addr: u32::from(*v4.ip()).to_be(),
        };
        if libc::bind(
            fd,
            &sa as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) != 0
        {
            let e = io::Error::last_os_error();
            libc::close(fd);
            return Err(e);
        }
        Ok(std::net::UdpSocket::from_raw_fd(fd))
    }
}

#[cfg(not(unix))]
fn bind_shared(bind: SocketAddr) -> io::Result<std::net::UdpSocket> {
    std::net::UdpSocket::bind(bind)
}

/// Bağdaştırıcının ilk IPv4 adresi (gruba o bağdaştırıcıda katılmak için).
#[cfg(unix)]
fn interface_ipv4(name: &str) -> Option<Ipv4Addr> {
    // SAFETY: getifaddrs listesi yalnızca okunur ve freeifaddrs ile bırakılır.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return None;
        }
        let mut p = list;
        let mut found = None;
        while !p.is_null() {
            let a = (*p).ifa_addr;
            if !a.is_null()
                && i32::from((*a).sa_family) == libc::AF_INET
                && std::ffi::CStr::from_ptr((*p).ifa_name).to_bytes() == name.as_bytes()
            {
                let sin = &*(a as *const libc::sockaddr_in);
                found = Some(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
                break;
            }
            p = (*p).ifa_next;
        }
        libc::freeifaddrs(list);
        found
    }
}

#[cfg(not(unix))]
fn interface_ipv4(_name: &str) -> Option<Ipv4Addr> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const H1: [u8; 20] = [0xab; 20];
    const H2: [u8; 20] = [0x01; 20];

    #[test]
    fn announce_roundtrip() {
        let b = encode_announce(6881, &[H1, H2], "akis1234");
        let text = String::from_utf8(b.clone()).unwrap();
        assert!(text.starts_with("BT-SEARCH * HTTP/1.1\r\nHost: 239.192.152.143:6771\r\n"));
        assert!(text.ends_with("\r\n\r\n\r\n"));
        let a = parse_announce(&b).unwrap();
        assert_eq!(a.port, 6881);
        assert_eq!(a.info_hashes, vec![H1, H2]);
        assert_eq!(a.cookie.as_deref(), Some("akis1234"));
    }

    #[test]
    fn other_clients_spelling_is_accepted() {
        // libtorrent büyük harfli onaltılık ve farklı başlık yazımı gönderebilir.
        let raw = format!(
            "BT-SEARCH * HTTP/1.1\r\nHost: 239.192.152.143:6771\r\nport: 51413\r\nINFOHASH: {}\r\n\r\n\r\n",
            "AB".repeat(20)
        );
        let a = parse_announce(raw.as_bytes()).unwrap();
        assert_eq!(a.port, 51413);
        assert_eq!(a.info_hashes, vec![H1]);
        assert_eq!(a.cookie, None);
    }

    #[test]
    fn junk_is_rejected() {
        let ok = String::from_utf8(encode_announce(1, &[H1], "c")).unwrap();
        for bad in [
            ok.replace("BT-SEARCH", "M-SEARCH"),
            ok.replace("Port: 1", "Port: 0"),
            ok.replace("Port: 1", "Port: 70000"),
            ok.replace("Port: 1\r\n", ""),
            ok.replace(&"ab".repeat(20), &"zz".repeat(20)),
            ok.replace(&"ab".repeat(20), "abcd"),
        ] {
            assert!(parse_announce(bad.as_bytes()).is_none(), "{bad:?}");
        }
        assert!(parse_announce(&vec![b'a'; MAX_PACKET + 1]).is_none());
        assert!(parse_announce(&[0xff, 0xfe]).is_none());
    }

    #[test]
    fn many_hashes_are_capped() {
        let hashes: Vec<[u8; 20]> = (0..40u8).map(|i| [i; 20]).collect();
        let a = parse_announce(&encode_announce(9, &hashes, "c")).unwrap();
        assert_eq!(a.info_hashes.len(), MAX_HASHES_PER_PACKET);
    }

    #[tokio::test]
    async fn two_sockets_share_a_port_on_loopback() {
        let a = open_socket("127.0.0.1:0".parse().unwrap(), false, None).unwrap();
        let port = a.local_addr().unwrap().port();
        // Aynı porta ikinci istemci de bağlanabilir (gerçekte 6771'i başka istemcilerle paylaşırız).
        let b = open_socket(SocketAddr::from(([127, 0, 0, 1], port)), false, None).unwrap();
        assert_eq!(b.local_addr().unwrap().port(), port);
        assert!(open_socket("127.0.0.1:0".parse().unwrap(), false, Some("akisyok0")).is_err());
    }
}
