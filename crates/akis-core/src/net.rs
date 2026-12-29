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
    inspected: Arc<Mutex<Option<InspectedClient>>>,
    idle: Arc<Mutex<Vec<IdleClient>>>,
    /// Şu an hazırlanan boş bağlantılar.
    warming: Arc<Mutex<Vec<Warming>>>,
    recent_speed: Arc<Mutex<Option<OriginSpeed>>>,
    /// Son büyük indirmelerde görülen en yüksek hız: hattın kapasitesinin alt sınırı.
    line_speed: Arc<Mutex<LineSpeed>>,
    // Ağ isteği yapmadan, ekleme kaydı yazılırken hazırlanmış boş istemci.
    prepared: Arc<Mutex<Option<PreparedClient>>>,
}

#[derive(Default)]
struct LineSpeed {
    peak: Option<(std::time::Instant, f64)>,
    last: Option<(std::time::Instant, f64)>,
}

struct PreparedClient {
    started: std::time::Instant,
    client: Arc<std::sync::OnceLock<FirstClient>>,
}

// İlk bekleme zaten normal ilk yeniden deneme aralığını karşılar.
const FIRST_CONNECT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub(crate) struct FirstClient {
    pub(crate) client: reqwest::Client,
    pub(crate) timed_out: Arc<std::sync::atomic::AtomicBool>,
    /// Adres çözüldüğü hâlde bağlantı [`FAR_CONNECT`] içinde kurulamadı: sunucu uzak.
    pub(crate) far: Arc<tokio::sync::Notify>,
    /// IP adresli sunucuda çözümleme yoktur: süre bununla başlatılır.
    pub(crate) resolved: Arc<tokio::sync::Notify>,
    /// Son bağlantının TCP + TLS süresi (µs, DNS hariç; 0 = ölçülmedi). En az iki gidiş dönüş.
    pub(crate) connect_us: Arc<std::sync::atomic::AtomicU64>,
    /// Yedek bağlantının yeri ([`Network::reserve`]).
    pub(crate) stash: Stashed,
}

struct FirstConnect {
    limit: Duration,
    timed_out: Arc<std::sync::atomic::AtomicBool>,
    far: Arc<tokio::sync::Notify>,
    resolved: Arc<tokio::sync::Notify>,
    connect_us: Arc<std::sync::atomic::AtomicU64>,
    stash: Stashed,
}

/// TCP + TLS bundan uzun sürüyorsa gidiş dönüş uzundur ve küçük dosyanın süresini hattın hızı
/// değil TCP'nin yavaş başlangıcı belirler. DNS süresi sayılmaz.
const FAR_CONNECT: Duration = Duration::from_millis(50);

/// İstek göndermeden kurulan bağlantıyı ilk gerçek isteğe kadar saklar. İlk çağrı bağlantıyı
/// kurup saklar ve hata döner (istek hiç yazılmaz), ikinci çağrı saklananı verir.
#[derive(Clone)]
struct StashLayer {
    armed: Arc<std::sync::atomic::AtomicBool>,
    slot: Stashed,
}

/// Kurulmuş, üzerinden istek geçmemiş bağlantının yeri. İstemci yeni bağlantı kuracağı anda dolu
/// bulursa kurmaz, bunu kullanır.
pub(crate) type Stashed = Arc<Mutex<Option<Box<dyn std::any::Any + Send>>>>;

#[derive(Clone)]
struct Stash<S> {
    inner: S,
    layer: StashLayer,
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

impl<S> tower::Layer<S> for StashLayer {
    type Service = Stash<S>;
    fn layer(&self, inner: S) -> Stash<S> {
        Stash {
            inner,
            layer: self.clone(),
        }
    }
}

impl<S, R> tower::Service<R> for Stash<S>
where
    S: tower::Service<R, Error = BoxError>,
    S::Response: Send + 'static,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<S::Response, BoxError>> + Send>>;

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), BoxError>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: R) -> Self::Future {
        use std::sync::atomic::Ordering;
        if self.layer.armed.swap(false, Ordering::AcqRel) {
            let connecting = self.inner.call(req);
            let slot = self.layer.slot.clone();
            return Box::pin(async move {
                let conn = connecting.await?;
                *slot.lock().unwrap() = Some(Box::new(conn));
                Err("bağlantı hazır, istek gönderilmedi".into())
            });
        }
        let kept = self.layer.slot.lock().unwrap().take();
        match kept.and_then(|c| c.downcast::<S::Response>().ok()) {
            Some(conn) => Box::pin(std::future::ready(Ok(*conn))),
            None => Box::pin(self.inner.call(req)),
        }
    }
}

/// İsteğini tam bitirmiş bağlantı ve taşıdığı veri: göndericinin penceresi en az o kadar açıktır.
#[derive(Clone)]
pub(crate) struct Finished {
    pub client: reqwest::Client,
    pub stash: Option<Stashed>,
    pub carried: u64,
    /// Son isteğin bittiği an.
    pub at: std::time::Instant,
}

/// Bağlantısı hazır istemci ve yedeğinin yeri.
#[derive(Clone)]
pub(crate) struct Spare {
    pub client: reqwest::Client,
    pub stash: Stashed,
}

/// Çözümleme bitince haber verir; çözümlemenin kendisi reqwest'in varsayılanıyla aynıdır.
struct MarkedDns {
    inner: Option<Hickory>,
    resolved: Arc<tokio::sync::Notify>,
}

impl reqwest::dns::Resolve for MarkedDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let resolved = self.resolved.clone();
        let inner = self.inner.as_ref().map(|h| h.resolve(name_copy(&name)));
        Box::pin(async move {
            let addrs = match inner {
                Some(f) => f.await?,
                None => {
                    let found: Vec<SocketAddr> =
                        tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
                    Box::new(found.into_iter()) as reqwest::dns::Addrs
                }
            };
            resolved.notify_one();
            Ok(addrs)
        })
    }
}

fn name_copy(name: &reqwest::dns::Name) -> reqwest::dns::Name {
    name.as_str()
        .parse()
        .expect("çözümleyiciye gelen ad zaten geçerli")
}
const PREPARE_TTL: Duration = Duration::from_secs(1);

// Yalnız son hızlı köken. Bağlantı yenilenince de kısa süre geçerli.
struct OriginSpeed {
    origin: url::Origin,
    at: std::time::Instant,
    bytes_per_second: f64,
}

/// Yalnızca bitmiş, kimliksiz indirmelerin taşıma katmanı. Burada
/// dosya yolu, sorgu, yanıt gövdesi ve çerez deposu tutulmaz.
/// Kurulmakta olan bağlantının kökeni ve bitişi.
type Warming = (url::Origin, tokio::sync::watch::Receiver<()>);

struct IdleClient {
    origin: url::Origin,
    small_resource: Option<[u8; 32]>,
    bounded: bool,
    /// Üzerinden hiç istek geçmedi.
    unused: bool,
    at: std::time::Instant,
    ttl: Duration,
    setup: Duration,
    client: reqwest::Client,
    stash: Option<Stashed>,
    carried: u64,
    /// Aynı indirmeyi paylaşan, işini tam bitirmiş öteki bağlantılar.
    mates: Vec<Finished>,
}

/// Havuzdan alınan bağlantı.
pub(crate) struct TakenIdle {
    pub client: reqwest::Client,
    /// İlk kurulduğundaki yanıt süresi.
    pub setup: Duration,
    pub small_http1: bool,
    pub same_small: bool,
    pub unused: bool,
    /// Ne kadardır boştaydı.
    pub idle: Duration,
    pub stash: Option<Stashed>,
    pub carried: u64,
    pub mates: Vec<Finished>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdlePolicy {
    Standard,
    FastH2 {
        /// Bağlantının az önce taşıdığı veri (bayt).
        carried: u64,
    },
    SmallHttp1,
    RangedHttp1,
    /// Önceden hazırlandı; üzerinden istek geçmedi.
    Unused {
        ttl: Duration,
    },
}

/// Hazırlanmakta olan bağlantı en çok bu kadar beklenir.
const WARM_WAIT: Duration = Duration::from_millis(700);
const IDLE_TTL: Duration = Duration::from_secs(60);
// Aynı kökendeki kısa bir indirme araya girse de anonim HTTP/2
// bağlantısını kullanabil. Uzun süre boş kalan akışları taşımıyoruz.
const FAST_H2_IDLE_TTL: Duration = Duration::from_secs(10);
/// Bu kadar veri taşıyan bağlantının penceresi büyüktür: kısa bir boşluktan sonra gönderici hepsini
/// birden yollar, kayıp yeni bağlantının kurulumundan pahalıdır.
pub(crate) const HEAVY_H2: u64 = 16 << 20;
const HEAVY_H2_IDLE_TTL: Duration = Duration::from_secs(1);
/// Ağır bağlantının yerine kurulan boş bağlantı ([`Network::renew_heavy`]) bu kadar bekler. İlk
/// yanıt hep ~40 ms erken gelir, ama 10 sn'den uzun beklemiş bağlantıda aktarım yavaşlıyor:
/// nodejs.org'da 47 MB 11 sn boşluktan sonra 4,34, yeni bağlantıyla 4,16 sn (n=8).
const RENEWED_TTL: Duration = Duration::from_secs(8);
const IDLE_ORIGINS: usize = 8;
/// Yedek bağlantı kullanılmazsa bu kadar sonra kapatılır.
/// Apache istek gelmeyen bağlantıyı 10 sn dolmadan kapatıyor (zlib.net: 6 sn'de açık, 11'de kapalı).
const RESERVE_TTL: Duration = Duration::from_secs(8);
/// Yalnız işini bitirmiş, aynı kökene ait yardımcılar. Art arda iki
/// indirme arasında birkaç saniye varsa yeniden TLS kurmak gerekmeyebilir.
/// Kapalı soketi istemci olağan bağlantı yoluyla yeniler.
const MATES_TTL: Duration = Duration::from_secs(2);
/// Ölçülen hat hızı bu kadar geçerli: dizüstü başka ağa geçmiş olabilir.
const LINE_TTL: Duration = Duration::from_secs(30 * 60);
const LAST_LINE_TTL: Duration = Duration::from_secs(120);

/// Dosya bilgisi penceresinden indirmeye tek seferlik bağlantı devri.
/// URL (imzalı olabilir), çerezler ve yanıt gövdesi burada tutulmaz.
struct InspectedClient {
    key: [u8; 32],
    small_http1: bool,
    at: std::time::Instant,
    latency: Duration,
    client: reqwest::Client,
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
        Ok(Self {
            cfg,
            resolver,
            inspected: Arc::default(),
            idle: Arc::default(),
            warming: Arc::default(),
            recent_speed: Arc::default(),
            line_speed: Arc::default(),
            prepared: Arc::default(),
        })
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
        n.inspected = Arc::default();
        n.idle = Arc::default();
        n.warming = Arc::default();
        n.recent_speed = Arc::default();
        n.line_speed = Arc::default();
        n.prepared = Arc::default();
        n.cfg.proxy = proxy;
        n.cfg.no_proxy.clear();
        n
    }

    /// Aynı ayarlarla, başka bir çıkış bağdaştırıcısıyla (ör. torrent'e özel bağdaştırıcı).
    pub fn with_interface(&self, interface: Option<String>) -> Network {
        let mut n = self.clone();
        n.inspected = Arc::default();
        n.idle = Arc::default();
        n.warming = Arc::default();
        n.recent_speed = Arc::default();
        n.line_speed = Arc::default();
        n.prepared = Arc::default();
        n.cfg.interface = interface;
        n
    }

    /// Hattın bilinen hızı (bayt/sn). Ölçülmemişse ölçülü bir varsayım; ölçülen değer yavaş bir
    /// sunucudan gelmiş olabileceği için varsayımın altına inmez.
    pub(crate) fn line_speed(&self) -> f64 {
        const ASSUMED: f64 = 8e6;
        self.line_speed
            .lock()
            .unwrap()
            .peak
            .filter(|(at, _)| at.elapsed() < LINE_TTL)
            .map_or(ASSUMED, |(_, v)| v.max(ASSUMED))
    }

    /// İkinci akışı denerken varsayımsal veya eski hat hızını dayanak alma.
    pub(crate) fn measured_line(&self) -> Option<f64> {
        self.line_speed
            .lock()
            .unwrap()
            .last
            .filter(|(at, _)| at.elapsed() < LAST_LINE_TTL)
            .map(|(_, rate)| rate)
    }

    pub(crate) fn record_line(&self, bytes_per_second: f64) {
        let mut line = self.line_speed.lock().unwrap();
        // Önceki zirve daha yüksek olsa da yeni ölçüm ikinci akışın
        // maliyetini değerlendirmek için güncel bir dayanak sağlar.
        line.last = Some((std::time::Instant::now(), bytes_per_second));
        if line
            .peak
            .is_none_or(|(at, v)| at.elapsed() >= LINE_TTL || v <= bytes_per_second)
        {
            line.peak = line.last;
        }
    }

    pub(crate) fn record_speed(&self, url: &reqwest::Url, bytes_per_second: f64) {
        let mut recent = self.recent_speed.lock().unwrap();
        let origin = url.origin();
        if recent.as_ref().is_some_and(|s| {
            s.origin == origin && s.at.elapsed() < IDLE_TTL && s.bytes_per_second > bytes_per_second
        }) {
            return;
        }
        *recent = Some(OriginSpeed {
            origin,
            at: std::time::Instant::now(),
            bytes_per_second,
        });
    }

    pub(crate) fn recent_speed(&self, url: &reqwest::Url) -> Option<f64> {
        self.recent_speed
            .lock()
            .unwrap()
            .as_ref()
            .filter(|s| s.origin == url.origin() && s.at.elapsed() < IDLE_TTL)
            .map(|s| s.bytes_per_second)
    }

    #[cfg(test)]
    pub(crate) fn put_idle(
        &self,
        url: &reqwest::Url,
        client: reqwest::Client,
        setup: Duration,
        policy: IdlePolicy,
    ) {
        let kept = Finished {
            client,
            stash: None,
            carried: 0,
            at: std::time::Instant::now(),
        };
        self.keep_idle(url, kept, Vec::new(), setup, policy);
    }

    /// Biten indirmenin bağlantısı sıradakine kalır. `mates`: dosyayı paylaşan ötekiler; kısa süre
    /// sonra kapatılırlar.
    pub(crate) fn keep_idle(
        &self,
        url: &reqwest::Url,
        kept: Finished,
        mates: Vec<Finished>,
        setup: Duration,
        policy: IdlePolicy,
    ) {
        let origin = url.origin();
        let at = std::time::Instant::now();
        if !mates.is_empty()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let (idle, origin) = (Arc::downgrade(&self.idle), origin.clone());
            rt.spawn(async move {
                tokio::time::sleep(MATES_TTL).await;
                let Some(idle) = idle.upgrade() else { return };
                let mut idle = idle.lock().unwrap();
                if let Some(e) = idle.iter_mut().find(|e| e.at == at && e.origin == origin) {
                    e.mates.clear();
                }
            });
        }
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|e| e.at.elapsed() < e.ttl && e.origin != origin);
        if idle.len() >= IDLE_ORIGINS {
            idle.remove(0);
        }
        idle.push(IdleClient {
            origin,
            bounded: policy == IdlePolicy::SmallHttp1,
            unused: matches!(policy, IdlePolicy::Unused { .. }),
            small_resource: matches!(policy, IdlePolicy::SmallHttp1 | IdlePolicy::RangedHttp1)
                .then(|| Sha256::digest(url.as_str()).into()),
            at,
            ttl: match policy {
                IdlePolicy::FastH2 { carried } if carried >= HEAVY_H2 => HEAVY_H2_IDLE_TTL,
                IdlePolicy::FastH2 { .. } => FAST_H2_IDLE_TTL,
                IdlePolicy::Unused { ttl } => ttl,
                _ => IDLE_TTL,
            },
            setup,
            client: kept.client,
            stash: kept.stash,
            carried: kept.carried,
            mates,
        });
    }

    /// Çok veri taşımış HTTP/2 bağlantısı kısa süre sonra bırakılır ([`HEAVY_H2`]). O ana dek yeni
    /// indirme gelmediyse yerine boş, taze bir bağlantı kurulur: sıradaki dosya kurulumu beklemez.
    pub(crate) fn renew_heavy(&self, url: &reqwest::Url) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let origin = url.origin();
        let find = |idle: &[IdleClient]| idle.iter().find(|e| e.origin == origin).map(|e| e.at);
        let Some(at) = find(&self.idle.lock().unwrap()) else {
            return;
        };
        let (net, url) = (self.clone(), url.clone());
        rt.spawn(async move {
            tokio::time::sleep(HEAVY_H2_IDLE_TTL).await;
            {
                let mut idle = net.idle.lock().unwrap();
                let n = idle.len();
                idle.retain(|e| e.at != at || e.origin != url.origin());
                if idle.len() == n {
                    return;
                }
            }
            net.warm_for(&url, RENEWED_TTL);
        });
    }

    pub(crate) fn take_idle(&self, url: &reqwest::Url) -> Option<TakenIdle> {
        let origin = url.origin();
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|e| e.at.elapsed() < e.ttl);
        let i = idle.iter().position(|e| e.origin == origin)?;
        let mut entry = idle.remove(i);
        // Erken biten bir parça ana indirmeden daha uzun süredir boşta olabilir.
        // Önce en fazla veri taşımış hazır bağlantıyı kullan, eşitlikte en yeniyi.
        entry.mates.retain(|m| m.at.elapsed() < MATES_TTL);
        entry
            .mates
            .sort_unstable_by_key(|m| std::cmp::Reverse((m.carried, m.at)));
        let same_small = entry
            .small_resource
            .is_some_and(|key| key == <[u8; 32]>::from(Sha256::digest(url.as_str())));
        Some(TakenIdle {
            client: entry.client,
            setup: entry.setup,
            small_http1: same_small && entry.bounded,
            same_small,
            unused: entry.unused,
            idle: entry.at.elapsed(),
            stash: entry.stash,
            carried: entry.carried,
            mates: if entry.at.elapsed() < MATES_TTL {
                entry.mates
            } else {
                Vec::new()
            },
        })
    }

    pub(crate) fn remember_inspection(
        &self,
        url: &reqwest::Url,
        client: reqwest::Client,
        latency: Duration,
        small_http1: bool,
    ) {
        *self.inspected.lock().unwrap() = Some(InspectedClient {
            key: Sha256::digest(url.as_str()).into(),
            small_http1,
            at: std::time::Instant::now(),
            latency,
            client,
        });
    }

    pub(crate) fn take_inspection(
        &self,
        url: &reqwest::Url,
    ) -> Option<(reqwest::Client, Duration, bool)> {
        let mut slot = self.inspected.lock().unwrap();
        let entry = slot.as_ref()?;
        if entry.at.elapsed() > Duration::from_secs(15) {
            *slot = None;
            return None;
        }
        if entry.key != <[u8; 32]>::from(Sha256::digest(url.as_str())) {
            return None;
        }
        slot.take()
            .map(|entry| (entry.client, entry.latency, entry.small_http1))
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
        self.stepwise(trusted, None)
    }

    /// İstemcinin TLS ve sistem proxy ayarlarını kalıcı kayıtla paralel hazırla.
    /// İşçiye URL, çerez veya istek verilmez. Bağlantı yalnız indirmenin
    /// izinleri denetlendikten sonra Http::start tarafından kullanılır.
    pub(crate) fn prepare_download(&self, url: &reqwest::Url) {
        if url.scheme() != "https"
            || !matches!(self.cfg.proxy, Proxy::System | Proxy::None)
            || self
                .idle
                .lock()
                .unwrap()
                .iter()
                .any(|e| e.origin == url.origin() && e.at.elapsed() < e.ttl)
        {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut slot = self.prepared.lock().unwrap();
        if slot
            .as_ref()
            .is_some_and(|p| p.started.elapsed() < PREPARE_TTL)
        {
            return;
        }
        let client = Arc::new(std::sync::OnceLock::new());
        *slot = Some(PreparedClient {
            started: std::time::Instant::now(),
            client: client.clone(),
        });
        drop(slot);
        let net = self.clone();
        rt.spawn_blocking(move || {
            if let Ok(ready) = net.first_download_client(FIRST_CONNECT, &[]) {
                let _ = client.set(ready);
            }
        });
    }

    /// Bu sunucuya [`Self::warm`] ile kurulmuş, hiç kullanılmamış bağlantı var mı?
    pub(crate) fn has_warm(&self, url: &reqwest::Url) -> bool {
        let origin = url.origin();
        self.idle
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.unused && e.origin == origin && e.at.elapsed() < e.ttl)
    }

    /// Bu sunucuya bağlantı hazırlanıyorsa bitmesi beklenir: önce başladığı için yenisinden erken
    /// biter. Paketi kaybolan kurulum indirmeyi tutmasın diye süre sınırlıdır.
    pub(crate) async fn join_warming(&self, url: &reqwest::Url) {
        let origin = url.origin();
        let waiting = self
            .warming
            .lock()
            .unwrap()
            .iter()
            .find(|w| w.0 == origin)
            .map(|w| w.1.clone());
        if let Some(mut done) = waiting {
            let _ = tokio::time::timeout(WARM_WAIT, done.changed()).await;
        }
    }

    /// Kullanıcı bir dosya bağlantısına bastı: tarayıcı yanıtı beklerken sunucuya boş bir bağlantı
    /// kurulur ve indirme eklenirse ilk isteği oradan çıkar. İstek gönderilmez; adresin yalnız
    /// kökü kullanılır. İndirme gelmezse bağlantı kısa sürede bırakılır.
    pub(crate) fn warm(&self, url: &reqwest::Url) {
        self.warm_for(url, FAST_H2_IDLE_TTL);
    }

    /// [`Self::warm`]; bağlantı kullanılmazsa `ttl` sonra bırakılır.
    fn warm_for(&self, url: &reqwest::Url, ttl: Duration) {
        if url.scheme() != "https"
            || !matches!(self.cfg.proxy, Proxy::System | Proxy::None)
            || self.has_warm(url)
            || self
                .warming
                .lock()
                .unwrap()
                .iter()
                .any(|w| w.0 == url.origin())
        {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut root = url.clone();
        root.set_path("/");
        root.set_query(None);
        root.set_fragment(None);
        let _ = root.set_username("");
        let _ = root.set_password(None);
        let net = self.clone();
        // Görev biter, düşer ya da çökerse bekleyen indirme `closed` ile uyanır.
        let (open, done) = tokio::sync::watch::channel(());
        self.warming.lock().unwrap().push((root.origin(), done));
        rt.spawn(async move {
            let _open = open;
            let began = std::time::Instant::now();
            if let Some(Spare { client, stash }) = net.spare_client(root.clone(), &[]).await {
                // Planlayıcı kurulumun ilk yanıta kadarki süresini bekler; burada yanıtın gidiş
                // dönüşü yok.
                let setup = began.elapsed() * 3 / 2;
                let kept = Finished {
                    client,
                    stash: Some(stash),
                    carried: 0,
                    at: std::time::Instant::now(),
                };
                net.keep_idle(&root, kept, Vec::new(), setup, IdlePolicy::Unused { ttl });
            }
            net.warming.lock().unwrap().retain(|w| w.0 != root.origin());
        });
    }

    pub(crate) fn take_download_client(&self, trusted: &[String]) -> Result<FirstClient, NetError> {
        if !trusted.is_empty() {
            return self.first_download_client(FIRST_CONNECT, trusted);
        }
        let slot = self.prepared.lock().unwrap().take();
        if let Some(p) = slot
            && p.started.elapsed() < PREPARE_TTL
            && let Some(client) = p.client.get()
        {
            return Ok(client.clone());
        }
        self.first_download_client(FIRST_CONNECT, &[])
    }

    fn first_download_client(
        &self,
        first: Duration,
        trusted: &[String],
    ) -> Result<FirstClient, NetError> {
        let timed_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let far = Arc::new(tokio::sync::Notify::new());
        let resolved = Arc::new(tokio::sync::Notify::new());
        let connect_us = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let stash = Stashed::default();
        let client = self.stepwise(
            trusted,
            Some(FirstConnect {
                limit: first,
                timed_out: timed_out.clone(),
                far: far.clone(),
                resolved: resolved.clone(),
                connect_us: connect_us.clone(),
                stash: stash.clone(),
            }),
        )?;
        Ok(FirstClient {
            client,
            timed_out,
            far,
            resolved,
            connect_us,
            stash,
        })
    }

    /// `url`'nin sunucusuna boş bir bağlantı (TCP, TLS, varsa proxy tüneli) kurar; istek
    /// gönderilmez. İstemcinin ilk isteği bu bağlantıdan çıkar. Kurulamazsa `None`.
    pub(crate) async fn spare_client(
        &self,
        url: reqwest::Url,
        trusted: &[String],
    ) -> Option<Spare> {
        let stash = Stashed::default();
        let client = self.spare_in(url, trusted, stash.clone()).await?;
        Some(Spare { client, stash })
    }

    /// Bir indirme bitti. Uzak sunucuların çoğu boş kalan bağlantıyı birkaç saniyede kapatır ve
    /// sıradaki dosya kurulumu (üç gidiş dönüş) baştan bekler. Yerine tek bir yedek kurulur:
    /// bitmiş bağlantı açıksa o kullanılır, kapanmışsa istemci yedeği alır. İstek gönderilmez;
    /// kullanılmayan yedek `ttl` sonra kapanır.
    fn reserve_for(
        &self,
        url: &reqwest::Url,
        trusted: &[String],
        stash: Stashed,
        ttl: Duration,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if url.scheme() != "https"
            || !matches!(self.cfg.proxy, Proxy::System | Proxy::None)
            || stash.lock().unwrap().is_some()
        {
            return None;
        }
        let rt = tokio::runtime::Handle::try_current().ok()?;
        let mut root = url.clone();
        root.set_path("/");
        root.set_query(None);
        root.set_fragment(None);
        let _ = root.set_username("");
        let _ = root.set_password(None);
        let (net, trusted) = (self.clone(), trusted.to_vec());
        Some(rt.spawn(async move {
            let fresh = Stashed::default();
            let ready = net.spare_in(root, &trusted, fresh.clone()).await;
            let conn = fresh.lock().unwrap().take();
            if ready.is_none() || conn.is_none() {
                return;
            }
            *stash.lock().unwrap() = conn;
            tokio::time::sleep(ttl).await;
            stash.lock().unwrap().take();
        }))
    }

    pub(crate) fn reserve(&self, url: &reqwest::Url, stash: Stashed) {
        self.reserve_for(url, &[], stash, RESERVE_TTL);
    }

    async fn spare_in(
        &self,
        url: reqwest::Url,
        trusted: &[String],
        slot: Stashed,
    ) -> Option<reqwest::Client> {
        let layer = StashLayer {
            armed: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            slot: slot.clone(),
        };
        let builder = Self::stepwise_builder().connector_layer(layer);
        let client = self
            .build_with(builder, trusted, None, READ_LIMIT, None)
            .ok()?;
        let _ = client.get(url).send().await;
        let ready = slot.lock().unwrap().is_some();
        ready.then_some(client)
    }

    fn stepwise_builder() -> reqwest::ClientBuilder {
        // Hyper'ın uyarlanır HTTP/2 penceresi her yeni TCP bağlantısında 65.535 bayttan
        // başlar. Kısa aralıklar büyümesini beklemesin. Pencere önceden bellek ayırmaz.
        const WINDOW: u32 = 8 << 20;
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .http2_initial_stream_window_size(WINDOW)
            .http2_initial_connection_window_size(WINDOW)
    }

    fn stepwise(
        &self,
        trusted: &[String],
        first: Option<FirstConnect>,
    ) -> Result<reqwest::Client, NetError> {
        let builder = Self::stepwise_builder();
        let mut mark = None;
        // Yalnız ilk bağlantı kuruluşuna sınır koy. Katman HTTP isteği
        // gönderilmeden önce biter. Okuma, Retry-After ve ikinci bağlantının
        // normal süresi değişmez. Klonlar aynı ilk deneme hakkını paylaşır.
        let builder = if let Some(FirstConnect {
            limit,
            timed_out,
            far,
            resolved,
            connect_us,
            stash,
        }) = first
        {
            let used = Arc::new(std::sync::atomic::AtomicBool::new(false));
            mark = Some(resolved.clone());
            let kept = StashLayer {
                armed: Arc::default(),
                slot: stash,
            };
            let builder = builder.connector_layer(tower::ServiceBuilder::new().map_future(
                move |connection| {
                    let first = !used.swap(true, std::sync::atomic::Ordering::Relaxed);
                    let timed_out = timed_out.clone();
                    let (resolved, far, connect_us) =
                        (resolved.clone(), far.clone(), connect_us.clone());
                    let connection = async move {
                        tokio::pin!(connection);
                        let mut from = None;
                        let slow = async {
                            resolved.notified().await;
                            from = Some(tokio::time::Instant::now());
                            tokio::time::sleep(FAR_CONNECT).await;
                        };
                        let early = tokio::select! {
                            biased;
                            r = &mut connection => Some(r),
                            _ = slow => {
                                far.notify_one();
                                None
                            }
                        };
                        let result = match early {
                            Some(r) => r,
                            None => connection.await,
                        };
                        let us = from.map_or(0, |t| t.elapsed().as_micros() as u64);
                        connect_us.store(us, std::sync::atomic::Ordering::Release);
                        result
                    };
                    async move {
                        if !first {
                            return connection.await;
                        }
                        match tokio::time::timeout(limit, connection).await {
                            Ok(result) => result,
                            Err(_) => {
                                timed_out.store(true, std::sync::atomic::Ordering::Release);
                                Err(std::io::Error::new(
                                    std::io::ErrorKind::TimedOut,
                                    "initial connection timed out",
                                )
                                .into())
                            }
                        }
                    }
                },
            ));
            // En dışta: yedek varsa ne kurulum ne de kurulum ölçümü olur.
            builder.connector_layer(kept)
        } else {
            builder
        };
        self.build_with(builder, trusted, None, READ_LIMIT, mark)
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
        let builder = reqwest::Client::builder()
            .redirect(policy)
            .http2_adaptive_window(true);
        self.build_with(builder, trusted, seen, read_limit, None)
    }

    fn build_with(
        &self,
        builder: reqwest::ClientBuilder,
        trusted: &[String],
        seen: Option<Seen>,
        read_limit: Duration,
        resolved: Option<Arc<tokio::sync::Notify>>,
    ) -> Result<reqwest::Client, NetError> {
        let mut b = builder
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(read_limit);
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
        let own = self.resolver.clone().map(Hickory);
        if let Some(resolved) = resolved {
            b = b.dns_resolver(Arc::new(MarkedDns {
                inner: own,
                resolved,
            }));
        } else if let Some(h) = own {
            b = b.dns_resolver(Arc::new(h));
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
        P.get_or_init(|| {
            let mut provider = rustls::crypto::ring::default_provider();
            // rustls 0.23 ilk gruba ait anahtarı ilk ClientHello ile gönderir.
            // X25519 isteyen sunucularda ikinci gidiş dönüşü önle. Kalan
            // grupları ve sağlayıcının doğrulama ayarlarını koru.
            provider
                .kx_groups
                .sort_by_key(|g| g.name() != rustls::NamedGroup::X25519);
            Arc::new(provider)
        })
        .clone()
    }

    #[test]
    #[allow(deprecated)]
    fn first_share_preserves_every_supported_group() {
        let provider = provider();
        let default = rustls::crypto::ring::default_provider();
        assert_eq!(provider.kx_groups[0].name(), rustls::NamedGroup::X25519);
        assert_eq!(provider.kx_groups.len(), default.kx_groups.len());
        for g in default.kx_groups {
            assert!(
                provider
                    .kx_groups
                    .iter()
                    .any(|other| g.name() == other.name())
            );
        }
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
    #[test]
    fn latest_line_measurement_is_independent_of_old_peak() {
        let net = super::Network::default();
        assert_eq!(net.measured_line(), None);
        net.record_line(14e6);
        {
            let mut speeds = net.line_speed.lock().unwrap();
            speeds.last.as_mut().unwrap().0 -= super::LAST_LINE_TTL;
            speeds.peak = speeds.last;
        }
        assert_eq!(net.measured_line(), None);
        assert_eq!(net.line_speed(), 14e6);
        net.record_line(11.5e6);
        assert_eq!(net.measured_line(), Some(11.5e6));
        assert_eq!(net.line_speed(), 14e6);
    }

    use super::*;

    #[test]
    fn peak_speed_is_short_lived_and_scoped_to_one_origin_and_network() {
        let net = Network::default();
        let url = reqwest::Url::parse("https://example.org/a").unwrap();
        net.record_speed(&url, 11e6);
        net.record_speed(&url, 6e6);
        assert_eq!(net.recent_speed(&url.join("b").unwrap()), Some(11e6));
        assert!(
            net.recent_speed(&url.join("https://other.org/b").unwrap())
                .is_none()
        );
        assert!(net.with_proxy(Proxy::None).recent_speed(&url).is_none());
        assert!(net.with_interface(None).recent_speed(&url).is_none());
        net.recent_speed.lock().unwrap().as_mut().unwrap().at -= IDLE_TTL;
        assert!(net.recent_speed(&url).is_none());
        net.record_speed(&url, 7e6);
        assert_eq!(net.recent_speed(&url), Some(7e6));
    }

    #[tokio::test]
    async fn small_http1_hint_follows_only_the_exact_url_and_expires() {
        let net = Network::default();
        let url = reqwest::Url::parse("https://example.org/file?rev=1").unwrap();
        let other = url.join("?rev=2").unwrap();
        let tcp = net.client_stepwise(&[]).unwrap();
        let setup = Duration::from_millis(610);
        net.remember_inspection(&url, tcp.clone(), setup, true);
        assert!(net.take_inspection(&other).is_none());
        assert!(net.take_inspection(&url).unwrap().2);
        for (next, expected) in [(&url, true), (&other, false)] {
            net.put_idle(&url, tcp.clone(), setup, IdlePolicy::SmallHttp1);
            assert_eq!(net.take_idle(next).unwrap().small_http1, expected);
        }
        net.put_idle(&url, tcp, setup, IdlePolicy::SmallHttp1);
        net.idle.lock().unwrap()[0].at -= IDLE_TTL;
        assert!(net.take_idle(&url).is_none());
    }

    #[tokio::test]
    async fn idle_transports_expire_and_stay_within_one_origin_and_network() {
        let net = Network::default();
        let url = |s: &str| reqwest::Url::parse(s).unwrap();
        let src = url("https://example.org/one");
        let tcp = net.client_stepwise(&[]).unwrap();
        let setup = Duration::from_millis(180);
        net.put_idle(&src, tcp.clone(), setup, IdlePolicy::Standard);
        for other in [
            "https://example.net/",
            "http://example.org/",
            "https://example.org:444/",
        ] {
            assert!(net.take_idle(&url(other)).is_none());
        }
        assert!(net.with_proxy(Proxy::None).take_idle(&src).is_none());
        assert_eq!(
            net.take_idle(&url("https://example.org/two"))
                .unwrap()
                .setup,
            setup
        );
        assert!(net.take_idle(&src).is_none());
        net.put_idle(&src, tcp.clone(), setup, IdlePolicy::Standard);
        net.idle.lock().unwrap()[0].at -= IDLE_TTL;
        assert!(net.take_idle(&src).is_none());
        for n in 0..=IDLE_ORIGINS {
            net.put_idle(
                &url(&format!("https://{n}.example.org/")),
                tcp.clone(),
                setup,
                IdlePolicy::Standard,
            );
        }
        assert_eq!(net.idle.lock().unwrap().len(), IDLE_ORIGINS);
        assert!(net.take_idle(&url("https://0.example.org/")).is_none());
    }

    /// Ağır bağlantı bırakılınca yerine tazesi kurulur; arada indirme geldiyse kurulmaz.
    #[tokio::test(start_paused = true)]
    async fn a_heavy_connection_is_replaced_only_when_unused() {
        let net = Network::default();
        // Bağlantıyı alır ama TLS'e yanıt vermez: kurulum, bakılana dek sürer.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let src = format!("https://{}/one", silent.local_addr().unwrap());
        let src = reqwest::Url::parse(&src).unwrap();
        let heavy = IdlePolicy::FastH2 {
            carried: HEAVY_H2 + 1,
        };
        let warming = || net.warming.lock().unwrap().len();
        for taken in [true, false] {
            let client = net.client_stepwise(&[]).unwrap();
            net.put_idle(&src, client, Duration::from_millis(60), heavy);
            net.renew_heavy(&src);
            assert_eq!(taken, taken && net.take_idle(&src).is_some());
            tokio::time::sleep(HEAVY_H2_IDLE_TTL - Duration::from_millis(5)).await;
            assert_eq!(warming(), 0);
            tokio::time::sleep(Duration::from_millis(6)).await;
            assert_eq!(warming(), usize::from(!taken));
            assert!(net.idle.lock().unwrap().is_empty());
        }
    }

    /// Dosyayı paylaşan bağlantılar sıradaki indirmeye kısa süre kalır, sonra kapatılır.
    #[tokio::test(start_paused = true)]
    async fn mates_are_handed_over_briefly_then_dropped() {
        let net = Network::default();
        let src = reqwest::Url::parse("https://example.org/one").unwrap();
        let part = |carried| Finished {
            client: net.client_stepwise(&[]).unwrap(),
            stash: None,
            carried,
            at: std::time::Instant::now(),
        };
        let setup = Duration::from_millis(600);
        let keep = || {
            let mates = vec![part(200), part(300)];
            net.keep_idle(&src, part(500), mates, setup, IdlePolicy::Standard);
        };
        keep();
        let t = net.take_idle(&src).unwrap();
        assert_eq!((t.carried, t.mates.len()), (500, 2));
        assert_eq!(t.mates[0].carried, 300);
        // Kayıt yeni, ancak ilk parça aktarım bitmeden çok önce tamamlanmış.
        let mut early = part(400);
        early.at -= MATES_TTL + Duration::from_millis(10);
        net.keep_idle(
            &src,
            part(500),
            vec![early, part(100), part(300)],
            setup,
            IdlePolicy::Standard,
        );
        let t = net.take_idle(&src).unwrap();
        assert_eq!(
            t.mates.iter().map(|m| m.carried).collect::<Vec<_>>(),
            [300, 100]
        );
        keep();
        tokio::time::sleep(MATES_TTL + Duration::from_millis(10)).await;
        assert!(net.idle.lock().unwrap()[0].mates.is_empty());
        let t = net.take_idle(&src).unwrap();
        assert_eq!((t.carried, t.mates.len()), (500, 0));
    }

    #[tokio::test]
    async fn idle_expiry_is_per_origin_and_keeps_back_to_back_reuse() {
        let net = Network::default();
        let fast = reqwest::Url::parse("https://fast.example/a").unwrap();
        let slow = reqwest::Url::parse("https://slow.example/b").unwrap();
        let tcp = net.client_stepwise(&[]).unwrap();
        let setup = Duration::from_millis(70);
        let light = IdlePolicy::FastH2 { carried: 8 << 20 };
        net.put_idle(&fast, tcp.clone(), setup, light);
        net.idle.lock().unwrap()[0].at -= Duration::from_secs(6);
        let taken = net.take_idle(&fast).unwrap();
        assert_eq!(taken.setup, setup);
        assert!(taken.idle >= Duration::from_secs(6));
        // Çok veri taşıyan bağlantı aynı boşluktan sonra bırakılır, art arda indirmede kalır.
        let heavy = IdlePolicy::FastH2 { carried: 47 << 20 };
        net.put_idle(&fast, tcp.clone(), setup, heavy);
        assert!(net.take_idle(&fast).is_some());
        net.put_idle(&fast, tcp.clone(), setup, heavy);
        net.idle.lock().unwrap()[0].at -= Duration::from_secs(3);
        assert!(net.take_idle(&fast).is_none());
        net.put_idle(&fast, tcp.clone(), setup, light);
        net.put_idle(&slow, tcp, setup, IdlePolicy::Standard);
        for e in net.idle.lock().unwrap().iter_mut() {
            e.at -= FAST_H2_IDLE_TTL;
        }
        assert!(net.take_idle(&fast).is_none());
        assert!(net.take_idle(&slow).is_some());
        // Ağır bağlantının yerine kurulan boş bağlantı 10 sn dolmadan bırakılır.
        let tcp = net.client_stepwise(&[]).unwrap();
        let renewed = IdlePolicy::Unused { ttl: RENEWED_TTL };
        for (idle, kept) in [(6, true), (9, false)] {
            net.put_idle(&fast, tcp.clone(), setup, renewed);
            net.idle.lock().unwrap()[0].at -= Duration::from_secs(idle);
            assert_eq!(net.take_idle(&fast).is_some_and(|t| t.unused), kept);
        }
    }

    /// İstemci gövdeyi okumadan sunucu ilk parçayı yollayabilmeli. Süreye bağlı
    /// ölçüm yerine iki HTTP/2 penceresinin birlikte izin verdiği baytı denetle.
    #[tokio::test]
    async fn download_can_receive_probe_without_waiting_for_window_updates() {
        let (tls, der) = akis_lab::self_signed_acceptor();
        let mut config = tls.config().as_ref().clone();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/file", listener.local_addr().unwrap());
        let net = Network::new(NetworkConfig {
            proxy: Proxy::None,
            ..Default::default()
        })
        .unwrap();
        let client = net
            .client_stepwise(&[hex::encode(Sha256::digest(der))])
            .unwrap();
        let server = async {
            let (tcp, _) = listener.accept().await.unwrap();
            let socket = tls.accept(tcp).await.unwrap();
            let probe = 2 << 20;
            let mut h2 = h2::server::Builder::new()
                .max_send_buffer_size(probe)
                .handshake::<_, bytes::Bytes>(socket)
                .await
                .unwrap();
            let (_, mut reply) = h2.accept().await.unwrap().unwrap();
            let mut body = reply.send_response(http::Response::new(()), false).unwrap();
            body.reserve_capacity(probe);
            assert_eq!(body.capacity(), probe);
        };
        tokio::select! {
            _ = server => {}
            result = client.get(url).send() => panic!("beklenmeyen yanıt: {result:?}"),
            _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("HTTP/2 isteği gelmedi"),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn lists_loopback_interface() {
        let all = interfaces();
        assert!(all.iter().any(|i| i == "lo0" || i == "lo"), "{all:?}");
    }

    #[tokio::test]
    async fn preparing_a_client_never_connects_or_crosses_network_settings() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url =
            reqwest::Url::parse(&format!("https://{}/", listener.local_addr().unwrap())).unwrap();
        let net = Network::default();
        net.prepare_download(&url);
        let client = net
            .prepared
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .client
            .clone();
        tokio::time::timeout(Duration::from_secs(4), async {
            while client.get().is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(
            net.with_proxy(Proxy::None)
                .prepared
                .lock()
                .unwrap()
                .is_none()
        );
        assert!(net.with_interface(None).prepared.lock().unwrap().is_none());
        let _unused = net.take_download_client(&[]).unwrap();
        assert!(net.prepared.lock().unwrap().is_none());
        assert!(
            tokio::time::timeout(Duration::from_millis(40), listener.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn first_connect_budget_ends_before_http_and_is_used_only_once() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let net = Network::new(NetworkConfig {
            proxy: Proxy::None,
            ..Default::default()
        })
        .unwrap();
        let budget = Duration::from_millis(250);
        let FirstClient {
            client: tcp,
            timed_out,
            ..
        } = net.first_download_client(budget, &[]).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/x", listener.local_addr().unwrap());
        let fail = tokio::time::timeout(Duration::from_secs(4), tcp.get(&url).send())
            .await
            .expect("ilk TLS bağlantısı zamanında kesilmedi")
            .unwrap_err();
        assert_eq!(
            crate::download::error_code(&fail),
            crate::explain::Code::Timeout
        );
        assert!(timed_out.load(std::sync::atomic::Ordering::Acquire));
        let clone = tcp.clone();
        assert!(
            tokio::time::timeout(budget * 2, clone.get(url).send())
                .await
                .is_err()
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.read_exact(&mut [0; 3]).await.unwrap();
            tokio::time::sleep(budget * 2).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
        });
        let FirstClient {
            client, timed_out, ..
        } = net.first_download_client(budget, &[]).unwrap();
        let body = client.get(url).send().await.unwrap().bytes().await.unwrap();
        assert_eq!(&body[..], b"ok");
        assert!(!timed_out.load(std::sync::atomic::Ordering::Acquire));
    }

    /// Kapanmış bağlantının yerine yedek geçer: yeni bağlantı kurulmaz. Kullanılmazsa kapanır.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_reserve_takes_over_when_the_kept_connection_is_gone() {
        use std::sync::atomic::Ordering::SeqCst;
        let body = akis_lab::content(1000);
        let lab = akis_lab::start_tls(body.clone(), Default::default()).await;
        let trusted = vec![hex::encode(Sha256::digest(&lab.cert_der))];
        let net = Network::new(NetworkConfig {
            proxy: Proxy::None,
            ..Default::default()
        })
        .unwrap();
        let url = reqwest::Url::parse(&lab.url("a.bin")).unwrap();
        let ttl = Duration::from_millis(400);
        let first = net.first_download_client(FIRST_CONNECT, &trusted).unwrap();
        // Bölünen dosyada sıradaki indirmeye yardımcı bağlantının istemcisi kalır.
        let helper = net.spare_client(url.clone(), &trusted).await.unwrap();
        assert!(helper.stash.lock().unwrap().take().is_some());
        for (client, stash) in [(first.client, first.stash), (helper.client, helper.stash)] {
            let ready = || stash.lock().unwrap().is_some();
            net.reserve_for(&url, &trusted, stash.clone(), ttl).unwrap();
            for _ in 0..100 {
                if ready() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            assert!(ready());
            let (opened, asked) = (lab.connections.load(SeqCst), lab.requests().len());
            assert!(
                net.reserve_for(&url, &trusted, stash.clone(), ttl)
                    .is_none()
            );
            let got = client.get(url.clone()).send().await.unwrap();
            assert_eq!(got.bytes().await.unwrap(), body);
            assert_eq!(lab.connections.load(SeqCst), opened);
            assert_eq!(lab.requests().len(), asked + 1, "yedek istek göndermemeli");
            assert!(!ready());
            let unused = net.reserve_for(&url, &trusted, stash.clone(), ttl).unwrap();
            unused.await.unwrap();
            assert!(!ready());
        }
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
