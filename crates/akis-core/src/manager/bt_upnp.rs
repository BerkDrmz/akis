//! K06 / #17: UPnP IGD ile yönlendiricide port açma (NAT-PMP / PCP yoksa).
//!
//! SSDP (`M-SEARCH`) ile İnternet ağ geçidi aranır; yalnızca adresi varsayılan ağ geçidi olan
//! cihaz kabul edilir (ağdaki başka bir cihaz kendini yönlendirici diye tanıtamaz). Cihaz tanımı
//! ve SOAP istekleri proxy'siz, yönlendirmesiz, kısa zaman aşımlı ve boyut sınırlı HTTP ile
//! yapılır; denetim adresi de aynı ağ geçidinde olmalıdır.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;

use super::bt_extra::PortProto;

/// SSDP çok noktaya yayın adresi.
pub const SSDP_ADDR: &str = "239.255.255.250:1900";
/// Cihaz tanımı ve SOAP yanıtı için üst sınır.
const MAX_BODY: usize = 64 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
/// SSDP yanıtları için bekleme.
const SSDP_WAIT: Duration = Duration::from_millis(2500);

const SEARCH_TARGETS: [&str; 3] = [
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
];

/// Port eşlemeyi sağlayan WAN bağlantı hizmeti.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpnpService {
    pub control_url: String,
    pub service_type: String,
    /// Bu makinenin yerel ağ adresi (`NewInternalClient`).
    pub lan_ip: IpAddr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpnpError {
    /// 718: dış port başka bir eşlemede.
    Conflict,
    /// 725: yalnızca süresiz eşleme destekleniyor.
    OnlyPermanent,
    Other(String),
}

impl std::fmt::Display for UpnpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => f.write_str("dış port başka bir eşlemede (UPnP 718)"),
            Self::OnlyPermanent => f.write_str("yalnızca süresiz eşleme destekleniyor (UPnP 725)"),
            Self::Other(s) => f.write_str(s),
        }
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

/// Gövdeyi en çok `MAX_BODY` bayta kadar okur.
async fn body_capped(mut resp: reqwest::Response) -> Result<String, String> {
    let mut out = Vec::new();
    while let Some(c) = resp.chunk().await.map_err(|e| e.to_string())? {
        if out.len() + c.len() > MAX_BODY {
            return Err("UPnP yanıtı çok büyük.".into());
        }
        out.extend_from_slice(&c);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// SSDP yanıtındaki `LOCATION` başlığı.
pub fn parse_ssdp_location(resp: &str) -> Option<String> {
    resp.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("location")
            .then(|| v.trim().to_string())
    })
}

/// `<tag>metin</tag>` (ad alanı önekli etiketler de: `<u:tag>`); ilk eşleşme.
pub fn xml_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<') {
        let start = from + i + 1;
        let end = start + xml[start..].find('>')?;
        let name = &xml[start..end];
        let local = name.rsplit(':').next().unwrap_or(name);
        if !name.starts_with('/') && local == tag {
            let body_start = end + 1;
            let close = xml[body_start..].find("</")?;
            return Some(xml[body_start..body_start + close].trim());
        }
        from = end;
    }
    None
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Cihaz tanımından WAN IP / PPP bağlantı hizmetinin türü ve mutlak denetim adresi.
pub fn parse_description(xml: &str, location: &str) -> Option<(String, String)> {
    let loc = url::Url::parse(location).ok()?;
    let base = xml_text(xml, "URLBase")
        .and_then(|b| url::Url::parse(&unescape(b)).ok())
        .unwrap_or(loc);
    let mut rest = xml;
    while let Some(i) = rest.find("<service>") {
        let block_end = rest[i..].find("</service>").map(|e| i + e)?;
        let block = &rest[i..block_end];
        rest = &rest[block_end..];
        let Some(st) = xml_text(block, "serviceType") else {
            continue;
        };
        if !(st.contains(":WANIPConnection:") || st.contains(":WANPPPConnection:")) {
            continue;
        }
        let ctl = xml_text(block, "controlURL")?;
        let url = base.join(&unescape(ctl)).ok()?;
        return Some((st.to_string(), url.to_string()));
    }
    None
}

/// SOAP hata yanıtındaki `errorCode`.
pub fn soap_error_code(xml: &str) -> Option<u16> {
    xml_text(xml, "errorCode").and_then(|c| c.parse().ok())
}

fn host_is(url: &str, ip: IpAddr) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.host_str()
                .map(|h| h.trim_matches(['[', ']']))
                .and_then(|h| h.parse::<IpAddr>().ok())
                == Some(ip)
    })
}

/// SSDP ile ağ geçidindeki IGD'yi bulur ve bağlantı hizmetini döndürür. Önce ağ geçidinin
/// 1900 portuna bağlı (connected) soketle sorulur: yanıtın kaynağını çekirdek denetler ve
/// gelen bağlantı sayılmaz. Yanıt yoksa çok noktaya yayın denenir. `target` verilirse
/// yalnızca oraya bağlı soketle sorulur (testler).
pub async fn discover(
    gateway: IpAddr,
    lan_ip: IpAddr,
    target: Option<SocketAddr>,
) -> Result<UpnpService, String> {
    let http = client()?;
    let mut tried: Vec<String> = Vec::new();
    let unicast = target.unwrap_or(SocketAddr::new(gateway, 1900));
    if let Some(svc) = search(&http, gateway, lan_ip, unicast, true, &mut tried).await? {
        return Ok(svc);
    }
    if target.is_none() {
        let mcast: SocketAddr = SSDP_ADDR.parse().unwrap();
        if let Some(svc) = search(&http, gateway, lan_ip, mcast, false, &mut tried).await? {
            return Ok(svc);
        }
    }
    Err("UPnP ağ geçidi bulunamadı (yönlendiricide UPnP kapalı olabilir).".into())
}

async fn search(
    http: &reqwest::Client,
    gateway: IpAddr,
    lan_ip: IpAddr,
    dest: SocketAddr,
    connected: bool,
    tried: &mut Vec<String>,
) -> Result<Option<UpnpService>, String> {
    let bind = if dest.ip().is_loopback() {
        "127.0.0.1:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind)
        .await
        .map_err(|e| format!("SSDP soketi açılamadı: {e}"))?;
    if connected {
        sock.connect(dest)
            .await
            .map_err(|e| format!("SSDP soketi bağlanamadı: {e}"))?;
    } else {
        let _ = sock.set_multicast_ttl_v4(2);
    }
    for st in SEARCH_TARGETS {
        let msg = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP_ADDR}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
        );
        let sent = if connected {
            sock.send(msg.as_bytes()).await
        } else {
            sock.send_to(msg.as_bytes(), dest).await
        };
        if let Err(e) = sent {
            return if connected {
                Ok(None)
            } else if e.raw_os_error() == Some(65) && cfg!(target_os = "macos") {
                Err(
                    "yerel ağda arama engellendi (macOS Ayarlar > Gizlilik ve Güvenlik > \
                     Yerel Ağ'da Akış'a izin verin)"
                        .into(),
                )
            } else {
                Err(format!("SSDP araması gönderilemedi: {e}"))
            };
        }
    }
    let deadline = tokio::time::Instant::now() + SSDP_WAIT;
    let mut buf = [0u8; 2048];
    loop {
        let got = if connected {
            tokio::time::timeout_at(deadline, sock.recv(&mut buf))
                .await
                .map(|r| r.map(|n| (n, dest)))
        } else {
            tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await
        };
        let Ok(Ok((n, from))) = got else {
            return Ok(None);
        };
        // Yalnızca ağ geçidinden gelen ve ağ geçidini gösteren yanıt.
        if !connected && from.ip() != gateway {
            continue;
        }
        let Some(loc) = parse_ssdp_location(&String::from_utf8_lossy(&buf[..n])) else {
            continue;
        };
        if !host_is(&loc, gateway) || tried.contains(&loc) || tried.len() >= 8 {
            continue;
        }
        tried.push(loc.clone());
        let Ok(resp) = http.get(&loc).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(xml) = body_capped(resp).await else {
            continue;
        };
        if let Some((service_type, control_url)) = parse_description(&xml, &loc)
            && host_is(&control_url, gateway)
        {
            return Ok(Some(UpnpService {
                control_url,
                service_type,
                lan_ip,
            }));
        }
    }
}

async fn soap(svc: &UpnpService, action: &str, args: &str) -> Result<String, UpnpError> {
    let body = format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{st}\">{args}</u:{action}></s:Body></s:Envelope>\r\n",
        st = svc.service_type
    );
    let resp = client()
        .map_err(UpnpError::Other)?
        .post(&svc.control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{}#{action}\"", svc.service_type))
        .body(body)
        .send()
        .await
        .map_err(|e| UpnpError::Other(format!("UPnP isteği başarısız: {e}")))?;
    let ok = resp.status().is_success();
    let code = resp.status().as_u16();
    let text = body_capped(resp).await.map_err(UpnpError::Other)?;
    if ok {
        return Ok(text);
    }
    Err(match soap_error_code(&text) {
        Some(718) => UpnpError::Conflict,
        Some(725) => UpnpError::OnlyPermanent,
        Some(c) => UpnpError::Other(format!("UPnP hatası {c}")),
        None => UpnpError::Other(format!("UPnP HTTP {code}")),
    })
}

fn proto_name(p: PortProto) -> &'static str {
    match p {
        PortProto::Tcp => "TCP",
        PortProto::Udp => "UDP",
    }
}

/// `AddPortMapping`. Yalnızca süresiz eşleme destekleniyorsa süresiz dener; kullanılan süreyi
/// döndürür (0 = süresiz).
pub async fn add_mapping(
    svc: &UpnpService,
    proto: PortProto,
    internal: u16,
    external: u16,
    lease: u32,
) -> Result<u32, UpnpError> {
    let args = |lease: u32| {
        format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{external}</NewExternalPort>\
             <NewProtocol>{}</NewProtocol><NewInternalPort>{internal}</NewInternalPort>\
             <NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled>\
             <NewPortMappingDescription>Akis</NewPortMappingDescription>\
             <NewLeaseDuration>{lease}</NewLeaseDuration>",
            proto_name(proto),
            svc.lan_ip
        )
    };
    match soap(svc, "AddPortMapping", &args(lease)).await {
        Ok(_) => Ok(lease),
        Err(UpnpError::OnlyPermanent) if lease != 0 => {
            soap(svc, "AddPortMapping", &args(0)).await.map(|_| 0)
        }
        Err(e) => Err(e),
    }
}

/// `DeletePortMapping`; hata yok sayılır.
pub async fn delete_mapping(svc: &UpnpService, proto: PortProto, external: u16) {
    let args = format!(
        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{external}</NewExternalPort>\
         <NewProtocol>{}</NewProtocol>",
        proto_name(proto)
    );
    let _ = soap(svc, "DeletePortMapping", &args).await;
}

/// `GetExternalIPAddress`.
pub async fn external_ip(svc: &UpnpService) -> Option<IpAddr> {
    let xml = soap(svc, "GetExternalIPAddress", "").await.ok()?;
    xml_text(&xml, "NewExternalIPAddress")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssdp_and_description_parsing() {
        let r = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nLocation: http://192.168.1.1:5000/rootDesc.xml\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\n\r\n";
        assert_eq!(
            parse_ssdp_location(r).as_deref(),
            Some("http://192.168.1.1:5000/rootDesc.xml")
        );
        let xml = r#"<?xml version="1.0"?><root><device><serviceList>
            <service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType><controlURL>/ctl/L3F</controlURL></service>
            </serviceList><deviceList><device><serviceList>
            <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
            <controlURL>/ctl/IPConn?a=1&amp;b=2</controlURL></service></serviceList></device></deviceList></device></root>"#;
        let (st, ctl) = parse_description(xml, "http://192.168.1.1:5000/rootDesc.xml").unwrap();
        assert_eq!(st, "urn:schemas-upnp-org:service:WANIPConnection:1");
        assert_eq!(ctl, "http://192.168.1.1:5000/ctl/IPConn?a=1&b=2");
        let with_base = "<root><URLBase>http://192.168.1.1:49152/</URLBase><service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType><controlURL>upnp/control/WANPPPConn1</controlURL></service></root>";
        let (_, ctl) = parse_description(with_base, "http://192.168.1.1:5000/d.xml").unwrap();
        assert_eq!(ctl, "http://192.168.1.1:49152/upnp/control/WANPPPConn1");
        let fault = "<s:Envelope><s:Body><s:Fault><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>725</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>";
        assert_eq!(soap_error_code(fault), Some(725));
        let ip = "<u:GetExternalIPAddressResponse xmlns:u=\"x\"><NewExternalIPAddress>203.0.113.5</NewExternalIPAddress></u:GetExternalIPAddressResponse>";
        assert_eq!(xml_text(ip, "NewExternalIPAddress"), Some("203.0.113.5"));
    }

    #[test]
    fn control_url_must_stay_on_gateway() {
        let gw: IpAddr = "192.168.1.1".parse().unwrap();
        assert!(host_is("http://192.168.1.1:5000/ctl", gw));
        assert!(!host_is("http://192.168.1.50:5000/ctl", gw));
        assert!(!host_is("http://evil.example/ctl", gw));
        assert!(!host_is("file:///etc/passwd", gw));
    }
}
