//! Ağ ayarları: proxy (yok / sistem / elle HTTP, HTTPS, SOCKS4, SOCKS5), DNS (sistem / DoH / DoT)
//! ve bir ağ bağdaştırıcısına bağlama. MDM eşdeğerleri: D01, D03, D04.
//!
//! `Network` bir kez kurulur ve paylaşılır: DoH/DoT bağlantısı ve DNS önbelleği tektir.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hickory_resolver::Resolver;
use hickory_resolver::config::{
    CLOUDFLARE, GOOGLE, NameServerConfig, QUAD9, ResolverConfig, ServerGroup,
};
use hickory_resolver::net::runtime::iocompat::AsyncIoTokioAsStd;
use hickory_resolver::net::runtime::{
    RuntimeProvider, TokioHandle, TokioRuntimeProvider, TokioTime,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum Proxy {
    /// Hiçbir proxy kullanılmaz (ortam değişkenleri dahil).
    None,
    /// İşletim sisteminin ayarı: macOS Ağ ayarları, Windows kayıt defteri, `HTTP(S)_PROXY`/`ALL_PROXY`.
    #[default]
    System,
    /// PAC (Proxy Auto-Config) adresi veya yerel dosya yolu (`http(s)://` ya da dosya yolu).
    Pac { url: String },
    /// `http://`, `https://`, `socks4://`, `socks4a://`, `socks5://` veya `socks5h://` adresi.
    /// `socks5h` ve `socks4a` ad çözümlemesini proxy'ye bırakır.
    Manual { url: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DnsServer {
    Cloudflare,
    Google,
    Quad9,
    /// `name` TLS sertifikasındaki ad (ör. `dns.example`); DoH için `path` varsayılanı `/dns-query`.
    Custom {
        ip: IpAddr,
        name: String,
        #[serde(default)]
        path: Option<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum Dns {
    #[default]
    System,
    /// DNS over HTTPS.
    Doh { server: DnsServer },
    /// DNS over TLS.
    Dot { server: DnsServer },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkConfig {
    #[serde(default)]
    pub proxy: Proxy,
    /// Proxy'siz gidilecek adresler, virgülle: `localhost,.sirket.local,10.0.0.0/8`.
    #[serde(default)]
    pub no_proxy: String,
    #[serde(default)]
    pub dns: Dns,
    /// İndirme bağlantıları yalnızca bu bağdaştırıcıdan çıkar (ör. `en0`, `utun3`). Bağdaştırıcı
    /// düşerse bağlantı kurulamaz; başka yoldan veri akmaz. macOS ve Linux'ta.
    #[serde(default)]
    pub interface: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("proxy adresi geçersiz: {0}")]
    BadProxy(String),
    #[error("DNS ayarı geçersiz: {0}")]
    BadDns(String),
    #[error("bağdaştırıcıya bağlama bu işletim sisteminde desteklenmiyor")]
    InterfaceUnsupported,
    #[error("ağ istemcisi kurulamadı: {0}")]
    Client(String),
}

const PROXY_SCHEMES: [&str; 6] = ["http", "https", "socks4", "socks4a", "socks5", "socks5h"];

impl NetworkConfig {
    /// Kaydetmeden önce denetim; hatalar kullanıcıya gösterilecek Türkçe metindir.
    pub fn validate(&self) -> Result<(), NetError> {
        if let Proxy::Pac { url } = &self.proxy {
            let trimmed = url.trim();
            if trimmed.is_empty() {
                return Err(NetError::BadProxy("PAC adresi veya dosya yolu boş".into()));
            }
        }
        if let Proxy::Manual { url } = &self.proxy {
            let u = url::Url::parse(url.trim()).map_err(|_| NetError::BadProxy(url.clone()))?;
            if !PROXY_SCHEMES.contains(&u.scheme()) {
                return Err(NetError::BadProxy(format!(
                    "desteklenen şemalar: {}",
                    PROXY_SCHEMES.join(", ")
                )));
            }
            if u.host_str().is_none_or(str::is_empty) {
                return Err(NetError::BadProxy("sunucu adı eksik".into()));
            }
        }
        if let Dns::Doh {
            server: DnsServer::Custom { name, .. },
        }
        | Dns::Dot {
            server: DnsServer::Custom { name, .. },
        } = &self.dns
            && name.trim().is_empty()
        {
            return Err(NetError::BadDns(
                "sunucu adı (sertifikadaki ad) gerekli".into(),
            ));
        }
        if let Some(i) = &self.interface {
            if i.trim().is_empty() {
                return Err(NetError::BadProxy("bağdaştırıcı adı boş".into()));
            }
            if !cfg!(any(target_os = "macos", target_os = "linux")) {
                return Err(NetError::InterfaceUnsupported);
            }
        }
        Ok(())
    }
}

fn group(s: &DnsServer) -> Option<&'static ServerGroup<'static>> {
    match s {
        DnsServer::Cloudflare => Some(&CLOUDFLARE),
        DnsServer::Google => Some(&GOOGLE),
        DnsServer::Quad9 => Some(&QUAD9),
        DnsServer::Custom { .. } => None,
    }
}

fn resolver_config(dns: &Dns) -> Option<ResolverConfig> {
    match dns {
        Dns::System => None,
        Dns::Doh { server } => Some(match (group(server), server) {
            (Some(g), _) => ResolverConfig::https(g),
            (None, DnsServer::Custom { ip, name, path }) => {
                ResolverConfig::from_name_servers(vec![NameServerConfig::https(
                    *ip,
                    name.as_str().into(),
                    Some(path.as_deref().unwrap_or("/dns-query").into()),
                )])
            }
            _ => unreachable!(),
        }),
        Dns::Dot { server } => {
            Some(match (group(server), server) {
                (Some(g), _) => ResolverConfig::tls(g),
                (None, DnsServer::Custom { ip, name, .. }) => ResolverConfig::from_name_servers(
                    vec![NameServerConfig::tls(*ip, name.as_str().into())],
                ),
                _ => unreachable!(),
            })
        }
    }
}

/// D03: DNS soketlerini (UDP/TCP/DoH/DoT) seçili ağ bağdaştırıcısına bağlayan çalışma zamanı.
/// Bağdaştırıcı yoksa ya da düştüyse DNS sorgusu da kill switch gibi hemen reddedilir.
#[derive(Clone)]
struct BoundRuntimeProvider {
    inner: TokioRuntimeProvider,
    iface: Option<String>,
}

impl BoundRuntimeProvider {
    fn new(iface: Option<String>) -> Self {
        Self {
            inner: TokioRuntimeProvider::default(),
            iface,
        }
    }
}

impl RuntimeProvider for BoundRuntimeProvider {
    type Handle = TokioHandle;
    type Timer = TokioTime;
    type Udp = tokio::net::UdpSocket;
    type Tcp = AsyncIoTokioAsStd<tokio::net::TcpStream>;

    fn create_handle(&self) -> Self::Handle {
        self.inner.create_handle()
    }

    fn connect_tcp(
        &self,
        server_addr: SocketAddr,
        bind_addr: Option<SocketAddr>,
        wait_for: Option<Duration>,
    ) -> Pin<Box<dyn Send + Future<Output = Result<Self::Tcp, io::Error>>>> {
        let Some(iface) = self.iface.clone() else {
            return self.inner.connect_tcp(server_addr, bind_addr, wait_for);
        };
        Box::pin(async move {
            let sock = if server_addr.is_ipv4() {
                tokio::net::TcpSocket::new_v4()?
            } else {
                tokio::net::TcpSocket::new_v6()?
            };
            crate::tcp::bind_tcp_interface(&sock, &iface, server_addr.is_ipv6())?;
            if let Some(local) = bind_addr {
                sock.bind(local)?;
            }
            let _ = sock.set_nodelay(true);
            let timeout = wait_for.unwrap_or(Duration::from_secs(5));
            let stream = tokio::time::timeout(timeout, sock.connect(server_addr))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "DNS TCP zaman aşımı"))??;
            Ok(AsyncIoTokioAsStd(stream))
        })
    }

    fn bind_udp(
        &self,
        local_addr: SocketAddr,
        server_addr: SocketAddr,
    ) -> Pin<Box<dyn Send + Future<Output = Result<Self::Udp, io::Error>>>> {
        let Some(iface) = self.iface.clone() else {
            return self.inner.bind_udp(local_addr, server_addr);
        };
        Box::pin(async move {
            let sock = tokio::net::UdpSocket::bind(local_addr).await?;
            crate::tcp::bind_udp_interface(&sock, &iface, server_addr.is_ipv6())?;
            Ok(sock)
        })
    }
}

type BoundResolver = Resolver<BoundRuntimeProvider>;

/// reqwest'in ad çözümleyicisi olarak hickory (DoH/DoT ve bağdaştırıcıya bağlı DNS).
struct Hickory(Arc<BoundResolver>);

impl reqwest::dns::Resolve for Hickory {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let r = self.0.clone();
        Box::pin(async move {
            let ips = r
                .lookup_ip(name.as_str())
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?;
            let addrs: Vec<SocketAddr> = ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect();
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[derive(Clone, Default)]
pub struct Network {
    cfg: NetworkConfig,
    resolver: Option<Arc<BoundResolver>>,
}

impl std::fmt::Debug for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Network")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

/// Hiç veri gelmeyen istek en çok bu kadar bekler; işlerin kendi (daha kısa) sınırları ayrıdır.
/// Bu sınır yokken yarıda susan bir sunucu sınırı unutulmuş her okumayı sonsuza dek asıyordu.
const READ_LIMIT: Duration = Duration::from_secs(90);
/// Eşleşmiş cihaz son parçadan sonra bütün dosyanın özetini hesaplar; büyük dosyada dakikalar.
const PEER_READ_LIMIT: Duration = Duration::from_secs(30 * 60);

impl Network {
    pub fn new(cfg: NetworkConfig) -> Result<Self, NetError> {
        cfg.validate()?;
        let provider = BoundRuntimeProvider::new(cfg.interface.clone());
        let resolver = match resolver_config(&cfg.dns) {
            Some(rc) => Some(Arc::new(
                BoundResolver::builder_with_config(rc, provider)
                    .build()
                    .map_err(|e| NetError::BadDns(e.to_string()))?,
            )),
            // Bağdaştırıcı seçiliyse sistem DNS sorguları da o bağdaştırıcıya bağlanır (D03 kill switch).
            None if cfg.interface.is_some() => {
                let (rc, opts) = hickory_resolver::system_conf::read_system_conf()
                    .map_err(|e| NetError::BadDns(e.to_string()))?;
                let mut b = BoundResolver::builder_with_config(rc, provider);
                *b.options_mut() = opts;
                Some(Arc::new(
                    b.build().map_err(|e| NetError::BadDns(e.to_string()))?,
                ))
            }
            None => None,
        };
        Ok(Self { cfg, resolver })
    }

    pub fn config(&self) -> &NetworkConfig {
        &self.cfg
    }

    /// Adı bu ayardaki DNS ile çözer (şifreli DNS seçiliyse onunla, değilse sistemle).
    pub async fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        match &self.resolver {
            Some(r) => r
                .lookup_ip(host)
                .await
                .map(|ips| ips.into_iter().collect())
                .map_err(|e| e.to_string()),
            None => tokio::net::lookup_host((host, 0))
                .await
                .map(|a| a.map(|s| s.ip()).collect())
                .map_err(|e| e.to_string()),
        }
    }

    /// Aynı DNS ve bağdaştırıcıyla, başka proxy seçimiyle (site kuralı veya indirmenin kendi
    /// ayarı). Genel "proxy'siz adresler" listesi burada uygulanmaz: seçim zaten siteye özeldir.
    pub fn with_proxy(&self, proxy: Proxy) -> Network {
        let mut n = self.clone();
        n.cfg.proxy = proxy;
        n.cfg.no_proxy.clear();
        n
    }

    /// Aynı ayarlarla, başka bir çıkış bağdaştırıcısıyla (ör. torrent'e özel bağdaştırıcı).
    pub fn with_interface(&self, interface: Option<String>) -> Network {
        let mut n = self.clone();
        n.cfg.interface = interface;
        n
    }

    /// Akış'ın tüm istekleri için istemci. Her çağrı yeni bağlantı havuzu (yeni TCP) demektir;
    /// çözümleyici paylaşılır.
    pub fn client(&self, allow_insecure_http: bool) -> Result<reqwest::Client, NetError> {
        self.client_with(allow_insecure_http, &[], None)
    }

    /// `trusted`: kullanıcının bu site için onayladığı sertifika parmak izleri; doğrulama
    /// başarısız olursa yalnızca bunlar kabul edilir. `seen`: sunucunun gösterdiği uç
    /// sertifika (DER) buraya yazılır (onay penceresi ve teşhis için).
    pub fn client_with(
        &self,
        allow_insecure_http: bool,
        trusted: &[String],
        seen: Option<Seen>,
    ) -> Result<reqwest::Client, NetError> {
        self.build_client(allow_insecure_http, trusted, seen, None, READ_LIMIT)
    }

    /// Yönlendirmeyi kendisi izlemeyen istemci: indirme adım adım izler ve aradaki sunucuların
    /// verdiği çerezleri taşır (`download::Req`).
    pub(crate) fn client_stepwise(&self, trusted: &[String]) -> Result<reqwest::Client, NetError> {
        let none = reqwest::redirect::Policy::none();
        self.build_with(none, trusted, None, READ_LIMIT)
    }

    /// Eşleşmiş cihaza dosya gönderen istemci: yanıtı uzun sürebilir.
    pub fn client_for_peer(&self, pinned: &[String]) -> Result<reqwest::Client, NetError> {
        self.build_client(false, pinned, None, None, PEER_READ_LIMIT)
    }

    /// Yönlendirme hedefi `guard`dan geçmezse izlenmez (güvenilmeyen kaynaktan gelen adresler
    /// için, ör. torrent WebSeed'i: yerel ağa yönlendirilemesin).
    pub fn client_guarded(
        &self,
        allow_insecure_http: bool,
        guard: RedirectGuard,
    ) -> Result<reqwest::Client, NetError> {
        self.build_client(allow_insecure_http, &[], None, Some(guard), READ_LIMIT)
    }

    fn build_client(
        &self,
        allow_insecure_http: bool,
        trusted: &[String],
        seen: Option<Seen>,
        guard: Option<RedirectGuard>,
        read_limit: Duration,
    ) -> Result<reqwest::Client, NetError> {
        let policy = reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() >= 10 {
                a.error("çok fazla yönlendirme")
            } else if !allow_insecure_http && a.url().scheme() != "https" {
                a.error("HTTPS dışına yönlendirme reddedildi")
            } else if guard.as_ref().is_some_and(|g| !g(a.url())) {
                a.error("yerel / özel ağa yönlendirme reddedildi")
            } else {
                a.follow()
            }
        });
        self.build_with(policy, trusted, seen, read_limit)
    }

    fn build_with(
        &self,
        policy: reqwest::redirect::Policy,
        trusted: &[String],
        seen: Option<Seen>,
        read_limit: Duration,
    ) -> Result<reqwest::Client, NetError> {
        let mut b = reqwest::Client::builder()
            .redirect(policy)
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(read_limit)
            // HTTP/2 akış penceresi bağlantının hızına ve gecikmesine göre büyür (BDP tahmini);
            // sabit 2 MB pencere uzak ve hızlı sunucuda bağlantı başına hızı kısıyordu.
            .http2_adaptive_window(true);
        b = match &self.cfg.proxy {
            Proxy::None => b.no_proxy(),
            // reqwest varsayılanı: sistem ayarı ve ortam değişkenleri.
            Proxy::System => b,
            Proxy::Pac { url } => {
                let pac_src = url.trim().to_string();
                let p = reqwest::Proxy::custom(move |target| {
                    let host = target.host_str().unwrap_or("");
                    crate::manager::pac::resolve_pac_for_url(&pac_src, target.as_str(), host)
                });
                b.no_proxy().proxy(p)
            }
            Proxy::Manual { url } => {
                let p = reqwest::Proxy::all(url.trim())
                    .map_err(|e| NetError::BadProxy(e.to_string()))?;
                let p = p.no_proxy(reqwest::NoProxy::from_string(&self.cfg.no_proxy));
                b.no_proxy().proxy(p)
            }
        };
        if let Some(r) = &self.resolver {
            b = b.dns_resolver(Arc::new(Hickory(r.clone())));
        }
        // Her zaman kendi TLS ayarımız: reqwest'in kendisi her istemcide sistem anahtar zincirini
        // yeniden okur (macOS'ta ~80 ms; 8 bağlantıda indirme başına ~0,6 sn ve iş parçacığı
        // bloke). Kökler bir kez yüklenir.
        b = if trusted.is_empty() && seen.is_none() {
            b.use_preconfigured_tls(tls::standard())
        } else {
            b.use_preconfigured_tls(tls::config(trusted, seen)?)
        };
        if let Some(iface) = &self.cfg.interface {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                b = b.interface(iface);
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            {
                let _ = iface;
                return Err(NetError::InterfaceUnsupported);
            }
        }
        b.build().map_err(|e| NetError::Client(e.to_string()))
    }
}

/// Yönlendirme hedefi denetimi (`true`: izlenebilir).
pub type RedirectGuard = Arc<dyn Fn(&url::Url) -> bool + Send + Sync>;

/// FTPS için TLS ayarı (A14): HTTP ile aynı kökler ve sertifika sabitleme, ALPN yok. Aynı
/// ayar denetim ve veri bağlantısında kullanılır: oturum yeniden kullanımı (bazı sunucular
/// veri bağlantısında ister) aynı önbellekten olur.
pub(crate) fn ftp_tls(trusted: &[String]) -> Result<Arc<rustls::ClientConfig>, NetError> {
    let mut cfg = if trusted.is_empty() {
        tls::standard()
    } else {
        tls::config(trusted, None)?
    };
    cfg.alpn_protocols.clear();
    Ok(Arc::new(cfg))
}

/// HTTP/3 (QUIC) için TLS ayarı (#1): HTTP ile aynı kökler ve sertifika sabitleme, ALPN `h3`.
pub(crate) fn quic_tls(trusted: &[String]) -> Result<rustls::ClientConfig, NetError> {
    let mut cfg = if trusted.is_empty() {
        tls::standard()
    } else {
        tls::config(trusted, None)?
    };
    cfg.alpn_protocols = vec![b"h3".to_vec()];
    Ok(cfg)
}

/// FTPS sertifikasını görmek için: olağan doğrulama, sunulan sertifika `seen`e yazılır.
pub(crate) fn ftp_tls_seen(seen: Seen) -> Result<Arc<rustls::ClientConfig>, NetError> {
    let mut cfg = tls::config(&[], Some(seen))?;
    cfg.alpn_protocols.clear();
    Ok(Arc::new(cfg))
}

/// Sunucunun gösterdiği uç sertifika (DER), TLS el sıkışmasında yazılır.
pub type Seen = Arc<Mutex<Option<Vec<u8>>>>;

/// Sertifika köklerini arka planda önceden yükler (ilk indirme beklemesin).
pub fn prewarm() {
    std::thread::spawn(|| {
        tls::prewarm();
    });
}

/// Akış'ın kendini tanıttığı ad (aynalara giden tek kimlik bilgisi de budur).
pub const USER_AGENT: &str = concat!("Akis/", env!("CARGO_PKG_VERSION"));

/// Sertifika sabitleme: önce her zamanki doğrulama (sistem kökleri + Mozilla kökleri); olmazsa
/// yalnızca kullanıcının onayladığı uç sertifika parmak izi kabul edilir. Doğrulama hiçbir
/// zaman genel olarak kapatılmaz.
mod tls {
    use std::sync::{Arc, OnceLock};

    use rustls::client::WebPkiServerVerifier;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, RootCertStore, SignatureScheme};
    use sha2::{Digest, Sha256};

    use super::NetError;

    #[allow(deprecated)] // reqwest de ring sağlayıcısını kullanır; aynısı.
    fn provider() -> Arc<rustls::crypto::CryptoProvider> {
        static P: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
        P.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider()))
            .clone()
    }

    fn roots() -> Arc<RootCertStore> {
        static R: OnceLock<Arc<RootCertStore>> = OnceLock::new();
        R.get_or_init(|| {
            let mut store = RootCertStore::empty();
            store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            for c in rustls_native_certs::load_native_certs().certs {
                let _ = store.add(c);
            }
            Arc::new(store)
        })
        .clone()
    }

    /// Ortak doğrulayıcı, ilk sertifikada kurulur. Sistem köklerini okumak macOS'ta ~80 ms:
    /// arka planda başlar (`prewarm`), bağlantı kurulurken biter; düz HTTP hiç beklemez.
    fn verifier() -> Result<Arc<WebPkiServerVerifier>, rustls::Error> {
        static V: OnceLock<Result<Arc<WebPkiServerVerifier>, String>> = OnceLock::new();
        V.get_or_init(|| {
            WebPkiServerVerifier::builder_with_provider(roots(), provider())
                .build()
                .map_err(|e| e.to_string())
        })
        .clone()
        .map_err(rustls::Error::General)
    }

    pub(super) fn prewarm() {
        let _ = verifier();
    }

    #[derive(Debug)]
    struct Pinning {
        trusted: Vec<String>,
        seen: Option<super::Seen>,
    }

    impl ServerCertVerifier for Pinning {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            intermediates: &[CertificateDer<'_>],
            server_name: &ServerName<'_>,
            ocsp: &[u8],
            now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            let fp = hex::encode(Sha256::digest(end_entity.as_ref()));
            if let Some(seen) = &self.seen {
                *seen.lock().unwrap() = Some(end_entity.as_ref().to_vec());
            }
            match verifier()?.verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
            {
                Ok(v) => Ok(v),
                Err(_) if self.trusted.contains(&fp) => Ok(ServerCertVerified::assertion()),
                Err(e) => Err(e),
            }
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verifier()?.verify_tls12_signature(message, cert, dss)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verifier()?.verify_tls13_signature(message, cert, dss)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    /// Onaylı sertifikası olmayan siteler için ortak, bir kez kurulan ayar.
    pub(super) fn standard() -> rustls::ClientConfig {
        static C: OnceLock<rustls::ClientConfig> = OnceLock::new();
        C.get_or_init(|| {
            config(&[], None).expect("ring sağlayıcısı varsayılan TLS sürümlerini destekler")
        })
        .clone()
    }

    pub(super) fn config(
        trusted: &[String],
        seen: Option<super::Seen>,
    ) -> Result<rustls::ClientConfig, NetError> {
        let mut cfg = rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| NetError::Client(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinning {
                trusted: trusted.to_vec(),
                seen,
            }))
            .with_no_client_auth();
        // Önceden kurulmuş TLS'te ALPN'i reqwest eklemez.
        cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Ok(cfg)
    }
}

/// Bir HTTPS adresinin sunduğu uç sertifika: parmak izi ve doğrulamanın sonucu.
#[derive(Debug, Clone, Serialize)]
pub struct CertCheck {
    pub host: String,
    /// SHA-256, küçük harf onaltılık.
    pub sha256: String,
    /// Sertifika her zamanki doğrulamadan geçiyor mu?
    pub valid: bool,
    /// Geçmiyorsa nedeni.
    pub error: Option<String>,
}

/// Sertifikayı görmek için tek istek (proxy, DNS ve bağdaştırıcı ayarlarıyla). Kullanıcı
/// parmak izini onaylarsa site kuralına eklenir.
pub async fn certificate(network: &Network, url: &str) -> Result<CertCheck, String> {
    let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
    if crate::ftp::is_ftp(parsed.scheme()) {
        return crate::ftp::certificate(network, url).await;
    }
    if parsed.scheme() != "https" {
        return Err("yalnızca https:// ve ftps:// adresleri".into());
    }
    let seen = Arc::new(Mutex::new(None));
    let client = network
        .client_with(false, &[], Some(seen.clone()))
        .map_err(|e| e.to_string())?;
    let res = tokio::time::timeout(Duration::from_secs(20), client.head(parsed.clone()).send())
        .await
        .map_err(|_| "20 saniyede yanıt gelmedi".to_string())?;
    let sha = seen
        .lock()
        .unwrap()
        .as_deref()
        .map(|der| hex::encode(Sha256::digest(der)));
    let host = parsed.host_str().unwrap_or_default().to_string();
    match (sha, res) {
        (Some(sha256), Ok(_)) => Ok(CertCheck {
            host,
            sha256,
            valid: true,
            error: None,
        }),
        (Some(sha256), Err(e)) => Ok(CertCheck {
            host,
            sha256,
            valid: false,
            error: Some(crate::download::explain(&e)),
        }),
        (None, Err(e)) => Err(crate::download::explain(&e)),
        (None, Ok(_)) => Err("sertifika görülemedi (proxy TLS'i sonlandırıyor olabilir)".into()),
    }
}

/// Sistemdeki ağ bağdaştırıcılarının adları (bağlama seçimi için). Yalnızca macOS ve Linux.
pub fn interfaces() -> Vec<String> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let mut out = Vec::new();
        // SAFETY: if_nameindex sıfırla biten dizi döndürür; if_freenameindex ile serbest bırakılır.
        unsafe {
            let list = libc::if_nameindex();
            if list.is_null() {
                return out;
            }
            let mut p = list;
            while (*p).if_index != 0 && !(*p).if_name.is_null() {
                out.push(
                    std::ffi::CStr::from_ptr((*p).if_name)
                        .to_string_lossy()
                        .into_owned(),
                );
                p = p.add(1);
            }
            libc::if_freenameindex(list);
        }
        out.sort();
        out.dedup();
        out
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
    }
}

/// "Test" düğmesinin sonucu.
#[derive(Debug, Clone, Serialize)]
pub struct TestReport {
    pub url: String,
    pub status: u16,
    pub millis: u64,
    /// Yanıtın ilk satırları (Cloudflare `cdn-cgi/trace` ise çıkış IP'si ve konumu dahil).
    pub body: String,
}

/// Varsayılan test adresi: çıkış IP'sini ve kullanılan protokolü düz metin döndürür.
pub const TEST_URL: &str = "https://www.cloudflare.com/cdn-cgi/trace";

/// Ayarlarla tek bir istek yapar; proxy veya DNS hatasını açıklayıcı metinle döndürür.
pub async fn test(network: &Network, url: &str) -> Result<TestReport, String> {
    let client = network.client(false).map_err(|e| e.to_string())?;
    let t0 = std::time::Instant::now();
    let resp = tokio::time::timeout(Duration::from_secs(20), client.get(url).send())
        .await
        .map_err(|_| "20 saniyede yanıt gelmedi".to_string())?
        .map_err(|e| crate::download::explain(&e))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let body: String = text.lines().take(12).collect::<Vec<_>>().join("\n");
    Ok(TestReport {
        url: url.into(),
        status,
        millis: t0.elapsed().as_millis() as u64,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn lists_loopback_interface() {
        let all = interfaces();
        assert!(all.iter().any(|i| i == "lo0" || i == "lo"), "{all:?}");
    }

    /// Yarıda susan sunucu, kendi süresi olmayan bir okumayı bile sonsuza dek asmamalı.
    #[tokio::test]
    async fn silent_server_ends_every_read() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = s.read(&mut [0u8; 1024]).await;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc")
                .await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        let net = Network::new(NetworkConfig {
            proxy: Proxy::None,
            ..Default::default()
        })
        .unwrap();
        let c = net
            .build_client(true, &[], None, None, Duration::from_millis(300))
            .unwrap();
        let resp = c.get(url).send().await.unwrap();
        let e = tokio::time::timeout(Duration::from_secs(10), resp.bytes())
            .await
            .expect("okuma asılı kaldı")
            .unwrap_err();
        assert!(e.is_timeout(), "{e:?}");
    }

    #[test]
    fn default_is_system_proxy_and_system_dns() {
        let c = NetworkConfig::default();
        assert_eq!(c.proxy, Proxy::System);
        assert_eq!(c.dns, Dns::System);
        // Eski veya eksik kayıt da varsayılana düşer.
        let parsed: NetworkConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, c);
    }

    #[test]
    fn validates_proxy_urls() {
        let with = |url: &str| NetworkConfig {
            proxy: Proxy::Manual { url: url.into() },
            ..Default::default()
        };
        for ok in [
            "http://10.0.0.1:3128",
            "socks5h://127.0.0.1:9050",
            "socks4a://p:1080",
            "https://proxy.example",
        ] {
            assert!(with(ok).validate().is_ok(), "{ok}");
        }
        for bad in ["ftp://x", "nonsense", "socks5://"] {
            assert!(with(bad).validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn json_shape_is_stable() {
        let c = NetworkConfig {
            proxy: Proxy::Manual {
                url: "socks5h://127.0.0.1:9050".into(),
            },
            no_proxy: "localhost".into(),
            dns: Dns::Doh {
                server: DnsServer::Quad9,
            },
            interface: Some("en0".into()),
        };
        let j = serde_json::to_value(&c).unwrap();
        assert_eq!(j["proxy"]["mode"], "manual");
        assert_eq!(j["dns"]["mode"], "doh");
        assert_eq!(j["dns"]["server"]["kind"], "quad9");
        assert_eq!(serde_json::from_value::<NetworkConfig>(j).unwrap(), c);
    }

    #[test]
    fn builds_clients_for_every_mode() {
        for dns in [
            Dns::System,
            Dns::Doh {
                server: DnsServer::Cloudflare,
            },
            Dns::Dot {
                server: DnsServer::Google,
            },
        ] {
            for proxy in [
                Proxy::None,
                Proxy::System,
                Proxy::Manual {
                    url: "socks5://127.0.0.1:1080".into(),
                },
            ] {
                let n = Network::new(NetworkConfig {
                    proxy,
                    dns: dns.clone(),
                    ..Default::default()
                })
                .unwrap();
                n.client(false).unwrap();
            }
        }
    }
}
