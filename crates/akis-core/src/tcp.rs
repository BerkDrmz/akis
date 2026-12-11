//! Ham TCP bağlantısı (FTP, A14): ağ ayarındaki proxy (SOCKS4/4a/5/5h, HTTP CONNECT), DNS
//! ve bağdaştırıcı seçimiyle. HTTP istekleri bunu değil reqwest'i kullanır.
//!
//! "Sistem proxy'si" ham bağlantıda kullanılmaz (sistem ayarı FTP için ayrı ve çoğu zaman
//! boştur): doğrudan bağlanılır.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};

use crate::net::{Network, Proxy};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

/// Bağlantının kullandığı yol: doğrudan mı, proxy üzerinden mi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Direct,
    Proxy(String),
}

impl Network {
    /// `host:port`'a bağlanır. Proxy varsa tünel kurulur; ad, `socks5h`/`socks4a`/HTTP'de
    /// proxy'ye bırakılır, diğerlerinde bu ayardaki DNS ile çözülür.
    pub async fn connect_tcp(&self, host: &str, port: u16) -> io::Result<(TcpStream, Route)> {
        let fut = async {
            match self.proxy_for(host) {
                None => Ok((self.direct(host, port).await?, Route::Direct)),
                Some(url) => {
                    let p = url::Url::parse(&url).map_err(|_| err("proxy adresi geçersiz"))?;
                    let (ph, pp) = (
                        p.host_str()
                            .ok_or_else(|| err("proxy adresi eksik"))?
                            .to_string(),
                        p.port_or_known_default().unwrap_or(1080),
                    );
                    let mut s = self.direct(ph.trim_matches(['[', ']']), pp).await?;
                    let user = percent_decode(p.username());
                    let pass = p.password().map(percent_decode);
                    match p.scheme() {
                        "socks5" | "socks5h" => {
                            let ip = if p.scheme() == "socks5" {
                                Some(self.first_ip(host).await?)
                            } else {
                                None
                            };
                            socks5(&mut s, host, ip, port, &user, pass.as_deref()).await?;
                        }
                        "socks4" | "socks4a" => {
                            let ip = if p.scheme() == "socks4" {
                                Some(self.first_ip(host).await?)
                            } else {
                                None
                            };
                            socks4(&mut s, host, ip, port, &user).await?;
                        }
                        "http" => http_connect(&mut s, host, port, &user, pass.as_deref()).await?,
                        other => {
                            return Err(err(format!(
                                "{other}:// proxy üzerinden FTP desteklenmiyor; SOCKS ya da http:// proxy seçin"
                            )));
                        }
                    }
                    Ok((s, Route::Proxy(format!("{}://{ph}:{pp}", p.scheme()))))
                }
            }
        };
        tokio::time::timeout(CONNECT_TIMEOUT, fut)
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "bağlantı 20 saniyede kurulamadı")
            })?
    }

    pub(crate) fn proxy_for(&self, host: &str) -> Option<String> {
        let cfg = self.config();
        match &cfg.proxy {
            Proxy::None => None,
            Proxy::System => crate::manager::pac::system_proxy_for_host(host),
            Proxy::Pac { url } => {
                crate::manager::pac::resolve_pac_for_url(url, &format!("https://{host}/"), host)
            }
            Proxy::Manual { url } => {
                let h = host.to_ascii_lowercase();
                let bypass = cfg.no_proxy.split(',').map(str::trim).any(|e| {
                    let e = e.to_ascii_lowercase();
                    !e.is_empty()
                        && (e == "*"
                            || e == h
                            || (e.starts_with('.') && (h.ends_with(&e) || h == e[1..]))
                            || in_cidr(&h, &e))
                });
                (!bypass).then(|| url.trim().to_string())
            }
        }
    }

    async fn first_ip(&self, host: &str) -> io::Result<IpAddr> {
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
            return Ok(ip);
        }
        self.resolve(host)
            .await
            .map_err(|e| err(format!("ad çözülemedi: {e}")))?
            .into_iter()
            .next()
            .ok_or_else(|| err("ad çözülemedi"))
    }

    async fn direct(&self, host: &str, port: u16) -> io::Result<TcpStream> {
        let ips = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => self
                .resolve(host)
                .await
                .map_err(|e| err(format!("ad çözülemedi: {e}")))?,
        };
        let mut last = err("ad çözülemedi");
        for ip in ips {
            match self.socket_to(SocketAddr::new(ip, port)).await {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    pub(crate) async fn socket_to(&self, addr: SocketAddr) -> io::Result<TcpStream> {
        let sock = if addr.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        if let Some(iface) = &self.config().interface {
            bind_tcp_interface(&sock, iface, addr.is_ipv6())?;
        }
        let s = sock.connect(addr).await?;
        let _ = s.set_nodelay(true);
        Ok(s)
    }
}

#[cfg(target_os = "macos")]
fn bind_fd_macos(fd: std::os::fd::RawFd, iface: &str, v6: bool) -> io::Result<()> {
    let name = std::ffi::CString::new(iface).map_err(|_| err("bağdaştırıcı adı geçersiz"))?;
    // SAFETY: geçerli, NUL ile biten ad.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return Err(err(format!("{iface} bağdaştırıcısı bulunamadı")));
    }
    let (level, opt) = if v6 {
        (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF)
    } else {
        (libc::IPPROTO_IP, libc::IP_BOUND_IF)
    };
    let idx = index as libc::c_int;
    // SAFETY: açık soket, doğru boyutta tamsayı seçeneği.
    let r = unsafe {
        libc::setsockopt(
            fd,
            level,
            opt,
            &idx as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn bind_tcp_interface(sock: &TcpSocket, iface: &str, v6: bool) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    bind_fd_macos(sock.as_raw_fd(), iface, v6)
}

#[cfg(target_os = "macos")]
pub(crate) fn bind_udp_interface(
    sock: &tokio::net::UdpSocket,
    iface: &str,
    v6: bool,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    bind_fd_macos(sock.as_raw_fd(), iface, v6)
}

#[cfg(target_os = "linux")]
pub(crate) fn bind_tcp_interface(sock: &TcpSocket, iface: &str, _v6: bool) -> io::Result<()> {
    sock.bind_device(Some(iface.as_bytes()))
}

#[cfg(target_os = "linux")]
pub(crate) fn bind_udp_interface(
    sock: &tokio::net::UdpSocket,
    iface: &str,
    _v6: bool,
) -> io::Result<()> {
    sock.bind_device(Some(iface.as_bytes()))
}

#[cfg(windows)]
fn bind_raw_socket_windows(
    raw: std::os::windows::io::RawSocket,
    iface: &str,
    v6: bool,
) -> io::Result<()> {
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn if_nametoindex(interface_name: *const std::ffi::c_char) -> u32;
    }
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn setsockopt(
            s: usize,
            level: i32,
            optname: i32,
            optval: *const std::ffi::c_char,
            optlen: i32,
        ) -> i32;
    }
    let index = if let Ok(n) = iface.trim().parse::<u32>() {
        n
    } else {
        let cname =
            std::ffi::CString::new(iface.trim()).map_err(|_| err("bağdaştırıcı adı geçersiz"))?;
        // SAFETY: NUL ile biten geçerli C dizesi.
        unsafe { if_nametoindex(cname.as_ptr()) }
    };
    if index == 0 {
        return Err(err(format!("{iface} bağdaştırıcısı bulunamadı")));
    }
    // Windows IP_UNICAST_IF (31) IPv4'te ağ bayt sırasında (big-endian), IPV6_UNICAST_IF (31) konak sırasında.
    let (level, opt, val): (i32, i32, u32) = if v6 {
        (41, 31, index)
    } else {
        (0, 31, index.to_be())
    };
    // SAFETY: geçerli WinSock tanıtıcısı ve 4 baytlık u32 seçeneği.
    let r = unsafe {
        setsockopt(
            raw as usize,
            level,
            opt,
            &val as *const u32 as *const std::ffi::c_char,
            std::mem::size_of::<u32>() as i32,
        )
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn bind_tcp_interface(sock: &TcpSocket, iface: &str, v6: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    bind_raw_socket_windows(sock.as_raw_socket(), iface, v6)
}

#[cfg(windows)]
pub(crate) fn bind_udp_interface(
    sock: &tokio::net::UdpSocket,
    iface: &str,
    v6: bool,
) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    bind_raw_socket_windows(sock.as_raw_socket(), iface, v6)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub(crate) fn bind_tcp_interface(_sock: &TcpSocket, _iface: &str, _v6: bool) -> io::Result<()> {
    Err(err("bağdaştırıcıya bağlama bu sistemde yok"))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub(crate) fn bind_udp_interface(
    _sock: &tokio::net::UdpSocket,
    _iface: &str,
    _v6: bool,
) -> io::Result<()> {
    Err(err("bağdaştırıcıya bağlama bu sistemde yok"))
}

fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

/// `10.0.0.0/8` biçimindeki girdiye düşen IP mi.
fn in_cidr(host: &str, entry: &str) -> bool {
    let Some((net, bits)) = entry.split_once('/') else {
        return false;
    };
    let (Ok(net), Ok(bits), Ok(ip)) = (
        net.parse::<IpAddr>(),
        bits.parse::<u32>(),
        host.trim_matches(['[', ']']).parse::<IpAddr>(),
    ) else {
        return false;
    };
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) if bits <= 32 => {
            let mask = if bits == 0 {
                0
            } else {
                u32::MAX << (32 - bits)
            };
            u32::from(n) & mask == u32::from(i) & mask
        }
        (IpAddr::V6(n), IpAddr::V6(i)) if bits <= 128 => {
            let mask = if bits == 0 {
                0
            } else {
                u128::MAX << (128 - bits)
            };
            u128::from(n) & mask == u128::from(i) & mask
        }
        _ => false,
    }
}

async fn socks5(
    s: &mut TcpStream,
    host: &str,
    ip: Option<IpAddr>,
    port: u16,
    user: &str,
    pass: Option<&str>,
) -> io::Result<()> {
    let auth = !user.is_empty();
    s.write_all(if auth { &[5, 2, 0, 2] } else { &[5, 1, 0] })
        .await?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r).await?;
    match r {
        [5, 0] => {}
        [5, 2] if auth => {
            let p = pass.unwrap_or("");
            if user.len() > 255 || p.len() > 255 {
                return Err(err("SOCKS kullanıcı adı ya da parolası çok uzun"));
            }
            let mut m = vec![1, user.len() as u8];
            m.extend(user.as_bytes());
            m.push(p.len() as u8);
            m.extend(p.as_bytes());
            s.write_all(&m).await?;
            s.read_exact(&mut r).await?;
            if r[1] != 0 {
                return Err(err(
                    "SOCKS proxy kullanıcı adını ya da parolayı kabul etmedi",
                ));
            }
        }
        _ => return Err(err("SOCKS proxy kimlik doğrulama yöntemini kabul etmedi")),
    }
    let mut m = vec![5, 1, 0];
    match ip {
        Some(IpAddr::V4(v)) => {
            m.push(1);
            m.extend(v.octets());
        }
        Some(IpAddr::V6(v)) => {
            m.push(4);
            m.extend(v.octets());
        }
        None => {
            let h = host.trim_matches(['[', ']']);
            if h.len() > 255 {
                return Err(err("sunucu adı çok uzun"));
            }
            m.push(3);
            m.push(h.len() as u8);
            m.extend(h.as_bytes());
        }
    }
    m.extend(port.to_be_bytes());
    s.write_all(&m).await?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    if head[1] != 0 {
        let why = match head[1] {
            2 => "kurallar izin vermiyor",
            3 => "ağa ulaşılamıyor",
            4 => "sunucuya ulaşılamıyor",
            5 => "bağlantı reddedildi",
            _ => "bağlantı kurulamadı",
        };
        return Err(err(format!("SOCKS proxy: {why}")));
    }
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut n = [0u8; 1];
            s.read_exact(&mut n).await?;
            n[0] as usize
        }
        _ => return Err(err("SOCKS proxy yanıtı anlaşılmadı")),
    };
    let mut rest = vec![0u8; skip + 2];
    s.read_exact(&mut rest).await?;
    Ok(())
}

async fn socks4(
    s: &mut TcpStream,
    host: &str,
    ip: Option<IpAddr>,
    port: u16,
    user: &str,
) -> io::Result<()> {
    let mut m = vec![4, 1];
    m.extend(port.to_be_bytes());
    match ip {
        Some(IpAddr::V4(v)) => m.extend(v.octets()),
        Some(IpAddr::V6(_)) => return Err(err("SOCKS4 IPv6 adresine bağlanamaz")),
        None => m.extend([0, 0, 0, 1]),
    }
    m.extend(user.as_bytes());
    m.push(0);
    if ip.is_none() {
        m.extend(host.as_bytes());
        m.push(0);
    }
    s.write_all(&m).await?;
    let mut r = [0u8; 8];
    s.read_exact(&mut r).await?;
    if r[1] != 0x5a {
        return Err(err("SOCKS4 proxy bağlantıyı reddetti"));
    }
    Ok(())
}

async fn http_connect(
    s: &mut TcpStream,
    host: &str,
    port: u16,
    user: &str,
    pass: Option<&str>,
) -> io::Result<()> {
    let target = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if !user.is_empty() {
        req.push_str(&format!(
            "Proxy-Authorization: {}\r\n",
            crate::secrets::basic_auth(user, pass.unwrap_or(""))
        ));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await?;
    // Yanıt başlığı baytı baytına okunur: tünelin verisine taşmasın.
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 << 10 {
            return Err(err("proxy yanıtı çok uzun"));
        }
        if s.read(&mut b).await? == 0 {
            return Err(err("proxy bağlantıyı kapattı"));
        }
        head.push(b[0]);
    }
    let status = String::from_utf8_lossy(&head)
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .to_string();
    match status.as_str() {
        "200" => Ok(()),
        "407" => Err(err("proxy kullanıcı adı ve parola istiyor (407)")),
        s => Err(err(format!("proxy tünel açmadı (HTTP {s})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_matches() {
        assert!(in_cidr("10.1.2.3", "10.0.0.0/8"));
        assert!(!in_cidr("11.1.2.3", "10.0.0.0/8"));
        assert!(in_cidr("::1", "::1/128"));
        assert!(!in_cidr("ornek.com", "10.0.0.0/8"));
    }
}
