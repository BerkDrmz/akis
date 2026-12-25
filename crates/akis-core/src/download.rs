//! Tek bir indirmenin yürütülmesi: yoklama, çok bağlantılı aralık indirme, devam, doğrulama, yayımlama.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use futures_util::StreamExt;
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::checksum;
use crate::explain::Code;
use crate::name;
use crate::net::Network;
use crate::planner::{Assignment, PlanConfig, Planner, SegId};
use crate::storage::{self, PartFile};

/// MDM ile eşdeğer üst sınırlar (PARITY C06).
pub const DEFAULT_CONNECTIONS: usize = 8;
pub const MAX_CONNECTIONS: usize = 32;
pub const MAX_CONNECTIONS_UNLOCKED: usize = 128;

/// Swift 0.7.0'daki geri çekilme aralıkları.
const BACKOFF: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];
/// Sunucu bundan uzun beklemek isterse otomatik deneme durur.
const MAX_SERVER_WAIT: Duration = Duration::from_secs(300);
/// Boştaki bağlantının bölünecek iş için yeniden bakma aralığı.
const IDLE_POLL: Duration = Duration::from_millis(150);
/// Yanıt beklerken duraklatmaya bakma aralığı.
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// Veri gelmezken duraklatmaya ve takılmaya bakma aralığı (veri akarken maliyeti yok).
const STREAM_POLL: Duration = Duration::from_millis(100);
/// Hız ölçümü için en kısa süre.
const RATE_WINDOW: Duration = Duration::from_millis(250);
/// Akış okunurken bu aralıkla uyanılır (susma ve yavaşlık denetimi).
const TICK: Duration = Duration::from_millis(500);
/// Yoklama dosyanın bu kadar başını ister; yanıt indirmenin ilk parçası olur. Bundan küçük
/// dosyalar tek istekte iner.
const PROBE_HEAD: u64 = 2 << 20;
/// Tek kullanımlık olabilecek adreste ([`may_be_single_use`]) ilk istek dosyanın sonuna kadar
/// açıktır (`bytes=0-`): sunucu başka istek kabul etmezse dosyanın tamamı bu yanıttan okunur.
/// Her adreste yapılmaz: yanıt payının sonunda kesilince yoldaki veri boşa gider (≤ %1 sözü).
const OPEN_HEAD: u64 = u64::MAX;
/// Kademeli açılışta ilk bağlantı sayısı.
const RAMP_START: usize = 4;
/// Uzak sunucuda ilk bağlantı sayısı: orada her basamak bir ilk yanıt süresi bekletir.
const RAMP_START_FAR: usize = 8;
/// İlk yanıtı bundan geç gelen sunucu uzaktır. Diğer bağlantılar kurulurken yoklama bağlantısı
/// tek başına en az bu kadar akar; hızı çok bağlantı cezasını yakalamaya yeter.
const RAMP_FAR: Duration = Duration::from_millis(60);
/// Kademeli açılışta bir sonraki adıma bakma aralığı.
const RAMP_POLL: Duration = Duration::from_millis(25);
/// Kademeli açılışta ilk bağlantıların, hepsi veri alır olduktan sonra toplam hızının
/// (dayanak) ölçüldüğü süre.
const RAMP_DWELL: Duration = Duration::from_millis(100);
/// Tam bağlantı sayısında ve geri çekilirken hızın ölçüldüğü süre (beklenmez, iş sürer).
const RAMP_CHECK: Duration = Duration::from_millis(400);
/// Bağlantılar azaltıldıktan sonra ölçüme başlamadan önce beklenen süre.
const RAMP_SETTLE: Duration = Duration::from_millis(300);
/// Hız toparlanmadıysa bir basamak daha inmeden önce tanınan ek süre: sunucu kapanan
/// bağlantıyı ancak sonraki bir iki yazmasında fark eder.
const RAMP_PATIENCE: Duration = Duration::from_millis(700);
/// Otomatik kipte Akış'ın kendi çıktığı en yüksek bağlantı sayısı. Daha fazlasını birçok sunucu
/// kötüye kullanım sayar; isteyen kullanıcı sayıyı kendisi verir.
pub const AUTO_MAX_CONNECTIONS: usize = 16;
/// Otomatik kipte bir sayının hızı bu kadar ölçülür.
const AUTO_MEASURE: Duration = Duration::from_secs(1);
/// Kalan süre bundan kısaysa yeni bağlantı denenmez. Deneme tutarsa kalan süre yarılanır; sunucu
/// çok bağlantıyı cezalandırıyorsa toparlanmak ~1 sn sürer ve kısa indirmede geri kazanılamaz
/// (50 MB, 8'den fazlasını cezalandıran sunucuda 3,4 sn yerine 4,3 sn).
const AUTO_MIN_LEFT: f64 = 4.0;
/// Bağlantılar iki katına çıkınca toplam hız en az bu kadar artmalı; artmazsa eski sayıya dönülür.
const AUTO_GAIN: f64 = 1.25;
/// Erken deneme: hız bağlantı sayısıyla birlikte artıyorsa (sunucu bağlantı başına sınırlıyor)
/// uzun ölçüm beklenmez; bu kadarlık ölçüm yeter. Çökme de bu pencerede aranır.
const EARLY_CHECK: Duration = Duration::from_millis(200);
/// Bağlantılar iki katına çıkınca hız en az bu kadar arttıysa sayıyla birlikte artıyordur.
const EARLY_SCALE: f64 = 1.6;
/// Yeni bağlantılar bu sürede veri almazsa (bölünecek iş kalmadı) deneme bırakılır.
const AUTO_WAIT: Duration = Duration::from_secs(5);
/// Tam bağlantı sayısında toplam hız dayanağın bu oranının altına düşerse (sunucu çok
/// bağlantıyı cezalandırıyor) bağlantılar azaltılır.
const RAMP_WORSE: f64 = 0.5;
/// Bağlantının ölçülen hızının ortak tabloya yazılma aralığı.
const RATE_PUBLISH: Duration = Duration::from_millis(100);
/// Diğerleri veri alırken bu kadar susan bağlantı bırakılıp yeniden açılır (MDM: ~2 sn).
const QUIET_LIMIT: Duration = Duration::from_secs(2);
/// İlk bayt için en uzun bekleme.
const FIRST_BYTE_LIMIT: Duration = Duration::from_secs(30);
/// Diğer bağlantılar veri alırken ek bağlantının yanıt (ya da ilk bayt) için bekleme sınırı.
/// Aşılırsa sunucu fazlasını istemiyor sayılır (OVH: sınırın üstündeki bağlantı asılı kalır).
const EXTRA_CONN_WAIT: Duration = Duration::from_secs(5);
/// Yavaşlık yalnızca bu kadar ölçümden sonra değerlendirilir.
const SLOW_MIN_AGE: Duration = Duration::from_secs(3);
/// Diğerlerinin ortanca hızından bu kat yavaş bağlantı yeniden açılır.
const SLOW_FACTOR: f64 = 8.0;
/// Ayna denetiminde karşılaştırılan parça boyutu (baş, orta, son).
const SAMPLE: u64 = 16 * 1024;
/// Üst üste bu kadar kopan ayna bırakılır.
const MIRROR_MAX_FAILS: usize = 3;
/// Gösterilen hız bu kadar geriye bakar.
const SPEED_SPAN: Duration = Duration::from_secs(2);

/// Hız sınırı altında gelen parça bu boyda dilimlerle sayılır (saniyede ~20 dilim).
/// hyper okuma tamponu ~400 KB'a büyüyor: parça bütün sayılınca her bağlantı sınırdan önce
/// 400 KB alıyor, bağlantı çoğaldıkça sınır ~2 kat aşılıyor, ilerleme de topak topak
/// ilerliyordu (uçtan uca deneme 2026-12-17).
fn pace_step(limiter: Option<&crate::manager::throttle::TokenBucket>) -> usize {
    match limiter.map_or(0, |l| l.rate_bps()) {
        0 => usize::MAX,
        r => ((r / 20) as usize).clamp(4 * 1024, 256 * 1024),
    }
}

/// Gösterilen hız: son ~2 sn'de alınan bayt. Kısa pencerede sınır altındaki topaklı akış
/// hızı "—" ile 1,7 MB/sn arasında zıplatıyor, kalan süreyi de kısa gösteriyordu.
/// İlk anlarda en az 0,5 sn'ye bölünür (ilk parça 1 ms'de gelince "2 GB/s" görünmesin).
struct SpeedWindow {
    samples: std::collections::VecDeque<(Instant, u64)>,
}

impl SpeedWindow {
    fn new(bytes: u64) -> Self {
        Self {
            samples: [(Instant::now(), bytes)].into(),
        }
    }

    fn update(&mut self, bytes: u64) -> f64 {
        let now = Instant::now();
        if self
            .samples
            .back()
            .is_none_or(|b| now.duration_since(b.0) >= Duration::from_millis(50))
        {
            self.samples.push_back((now, bytes));
        }
        while self.samples.len() > 2 && now.duration_since(self.samples[1].0) >= SPEED_SPAN {
            self.samples.pop_front();
        }
        let (t0, b0) = self.samples[0];
        bytes.saturating_sub(b0) as f64 / now.duration_since(t0).as_secs_f64().max(0.5)
    }
}

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub url: String,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub connections: usize,
    pub allow_more_connections: bool,
    pub expected_sha256: Option<String>,
    /// Şifresiz HTTP ve HTTPS → HTTP yönlendirme (ürün kararı: varsayılan kapalı).
    pub allow_insecure_http: bool,
    /// İndirmenin istek başlıkları (site kuralı ve indirmenin kendi ayarından; `User-Agent` dahil).
    /// Aynalara gönderilmez.
    pub headers: Vec<(String, String)>,
    pub plan: PlanConfig,
    /// Proxy, DNS ve bağdaştırıcı ayarları (paylaşılan çözümleyiciyle).
    pub network: Network,
    /// Kullanıcının bu site için onayladığı sertifika parmak izleri (site kuralından).
    pub trusted_certs: Vec<String>,
    /// Aynı dosyanın başka adresleri (C09).
    pub mirrors: Vec<String>,
    /// Devam ederken yalnızca değişiklik tarihi farklıysa dosya aynı sayılır (C10).
    pub ignore_mtime: bool,
    /// Bitince dosyaya internetten gelme işareti (F04): macOS karantina ve "Nereden",
    /// Windows bölge bilgisi, Linux kaynak adresi. Varsayılan açık.
    pub mark_origin: bool,
    /// Bitince dosyanın tarihi sunucunun bildirdiği tarih (`Last-Modified`) olur (F03).
    pub server_time: bool,
    /// Bağlantıları kademeli aç (4 → 8 → 16 …): her adım, açılanların hepsi aynı anda veri
    /// alınca; sunucu sınırı görülünce durur. Yönetici bilinmeyen sunucuda açar: bir anda çok
    /// bağlantı açan IP'yi engelleyen sunucular var (OVH).
    pub ramp: bool,
    /// Sunucu bu indirmenin bağlantı sayısını daha önce sorunsuz kaldırdı: kademede ilk
    /// ölçümden sonra basamaksız tam sayıya çıkılır (ceza denetimi sürer).
    pub ramp_jump: bool,
    /// Otomatik bağlantı sayısı: `connections` ile başlanır; bağlantı eklemek hızı artırıyorsa bu
    /// sayıya kadar çıkılır, artırmıyorsa geri dönülür. `None`: sayı sabittir.
    pub auto_max: Option<usize>,
    /// "Durdur ve sakla" (C02): sonu olmayan akışta `cancel` ile birlikte kurulursa indirme
    /// duraklamaz, o ana kadar gelen kısım bitmiş dosya olarak yayımlanır.
    pub keep: Arc<AtomicBool>,
    /// FTP'de etkin kip (PASV kapalı, A14): sunucu veri bağlantısını istemciye açar.
    pub ftp_active: bool,
    /// Çalışma sırasında öğrenilenler; yönetici sunucu profiline ve günlüğe yazar.
    pub report: Arc<Mutex<RunReport>>,
    /// C11 canlı hız sınırlayıcı (0 = sınırsız; çalışma sırasında anlık güncellenebilir).
    pub limiter: Option<Arc<crate::manager::throttle::TokenBucket>>,
    /// Önce HTTP/3 (QUIC) denensin (#1): sunucu daha önce `Alt-Svc` ile aynı portta `h3`
    /// bildirdi. Proxy ya da bağdaştırıcı seçiliyse yok sayılır; olmazsa TCP'ye düşülür.
    pub http3: bool,
    /// Sunucu bundan uzun beklemek isterse (`Retry-After`) otomatik deneme durur. Galeri kendisi
    /// beklediği için sıfır verir.
    pub max_server_wait: Duration,
}

/// Bir çalışmanın öğrettikleri (§4.2 sunucu profili, aynalar).
#[derive(Debug, Clone, Default, Serialize)]
pub struct RunReport {
    /// `HTTP/1.1`, `HTTP/2`.
    pub protocol: Option<String>,
    /// İlk yanıtın gelme süresi.
    pub ttfb_ms: Option<u64>,
    pub ranges: Option<bool>,
    /// Sunucu boyut bildirmedi (sonu olmayan akış olabilir); "durdur ve sakla" yalnızca bunda.
    pub endless: bool,
    /// Yalnızca dosyanın başı geldi; sunucu ikinci isteği henüz kabul etmedi (tek kullanımlık
    /// adres reddeder). Uzantı, tarayıcıdaki kopyayı ancak kabul edilince bırakır.
    pub unconfirmed: bool,
    /// Sunucu fazlasını reddettiyse aynı anda kaldırdığı bağlantı sayısı.
    pub limit: Option<usize>,
    /// Aynı anda veri alan en çok bağlantı.
    pub peak: Option<usize>,
    /// Otomatik kipte denenip en iyi bulunan bağlantı sayısı.
    pub best: Option<usize>,
    /// 429 veya 503 görüldü.
    pub rate_limited: bool,
    /// Sunucunun istediği bekleme (saniye).
    pub retry_after_secs: Option<u64>,
    /// Yavaş veya susan olduğu için yeniden açılan bağlantılar.
    pub reopened: usize,
    pub mirrors: Vec<MirrorReport>,
    /// Yanıt başlıklarından görülen CDN (C03).
    pub cdn: Option<String>,
    /// RFC 7838 `Alt-Svc` yanıt başlığı (#1 HTTP/2 & HTTP/3 keşfi).
    pub alt_svc: Option<String>,
    /// HTTP/3 denendi ama bağlanamadı ya da bağlantı bozuldu; indirme TCP'den sürdü (#1).
    pub h3_failed: bool,
    /// HTTP/3 hatasının açıklaması (günlük için).
    pub h3_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MirrorReport {
    pub url: String,
    pub used: bool,
    /// Kullanılmadıysa veya bırakıldıysa nedeni.
    pub note: Option<String>,
    pub bytes: u64,
}

impl DownloadOptions {
    pub fn new(url: impl Into<String>, dir: impl Into<PathBuf>) -> Self {
        Self {
            url: url.into(),
            dir: dir.into(),
            name: None,
            connections: DEFAULT_CONNECTIONS,
            allow_more_connections: false,
            expected_sha256: None,
            allow_insecure_http: false,
            headers: Vec::new(),
            network: Network::default(),
            plan: PlanConfig::default(),
            trusted_certs: Vec::new(),
            mirrors: Vec::new(),
            ignore_mtime: false,
            mark_origin: true,
            server_time: false,
            ramp: false,
            ramp_jump: false,
            auto_max: None,
            keep: Arc::default(),
            ftp_active: false,
            report: Arc::default(),
            limiter: None,
            http3: false,
            max_server_wait: MAX_SERVER_WAIT,
        }
    }
}

/// İndirmenin istemcisi: TCP (HTTP/2, 1.1) ve kurulduysa dosyanın sunucusuna HTTP/3 (#1).
/// Bütün istekler [`Http::req`] ile kurulur: yönlendirmeler orada izlenir, sunucuların verdiği
/// çerezler indirme boyunca ortaktır.
#[derive(Clone)]
pub(crate) struct Http {
    tcp: reqwest::Client,
    h3: Option<crate::manager::http3::H3>,
    jar: Arc<crate::cookies::Jar>,
    login: Arc<crate::auth::Known>,
    allow_insecure_http: bool,
}

impl Http {
    fn new(opts: &DownloadOptions) -> Result<Self, DownloadError> {
        Ok(Self {
            tcp: opts
                .network
                .client_stepwise(&opts.trusted_certs)
                .map_err(net_error)?,
            h3: None,
            jar: Arc::default(),
            login: Arc::default(),
            allow_insecure_http: opts.allow_insecure_http,
        })
    }

    /// Aynı HTTP/3 bağlantısı ve çerezlerle başka bir TCP istemcisi (işçinin kendi bağlantısı).
    fn with_tcp(&self, tcp: reqwest::Client) -> Self {
        Self {
            tcp,
            ..self.clone()
        }
    }

    /// Tek istek; yönlendirme izlenmez. HTTP/3 hata verir ya da yönlendirirse TCP'den yinelenir.
    async fn once(
        &self,
        url: &reqwest::Url,
        headers: header::HeaderMap,
    ) -> Result<reqwest::Response, DownloadError> {
        if let Some(h3) = self.h3.as_ref().filter(|h| h.serves(url)) {
            match h3.get(url, headers.clone()).await {
                Ok(r) if r.status().is_redirection() => h3.give_up(None),
                Ok(r) => return Ok(r),
                Err(e) => h3.give_up(Some(&e)),
            }
        }
        Ok(self.tcp.get(url.clone()).headers(headers).send().await?)
    }

    /// Sunucu giriş istedi (Digest, NTLM ya da şifresiz bağlantıda sorulmadan gönderilmeyen
    /// Basic): aynı istek o yöntemle yinelenir. Bilgiler
    /// yanlışsa sunucunun son 401'i döner.
    async fn log_in(
        &self,
        url: &reqwest::Url,
        headers: &header::HeaderMap,
        refused: reqwest::Response,
    ) -> Result<reqwest::Response, DownloadError> {
        use crate::auth::{Login, Scheme, ntlm_answer, ntlm_hello};
        let sent = self.login.basic_sent(url);
        let (Some(login), Some(scheme)) =
            (Login::of(headers), Scheme::offered(refused.headers(), sent))
        else {
            return Ok(refused);
        };
        self.login.learn(url, scheme.clone());
        // Yanıtın gövdesi okunursa bağlantı yeniden kullanılır; NTLM aynı bağlantıyı şart koşar.
        async fn drain(r: reqwest::Response) {
            if r.content_length().is_some_and(|n| n <= 1 << 20) {
                let _ = r.bytes().await;
            }
        }
        let name = match scheme {
            Scheme::Digest(_) | Scheme::Basic => {
                drain(refused).await;
                return self.once(url, self.login.apply(url, headers.clone())).await;
            }
            Scheme::Ntlm(name) => name,
        };
        let with = |value: &str| {
            let mut h = headers.clone();
            if let Ok(v) = header::HeaderValue::from_str(value) {
                h.insert(header::AUTHORIZATION, v);
            }
            h
        };
        drain(refused).await;
        let asked = self.once(url, with(&ntlm_hello(name))).await?;
        let Some(answer) = ntlm_answer(name, asked.headers(), &login) else {
            return Ok(asked);
        };
        drain(asked).await;
        self.once(url, with(&answer)).await
    }

    /// `GET` isteği: dosyanın sunucusuna HTTP/3 kuruluysa oradan, değilse TCP'den.
    pub(crate) fn req(&self, url: reqwest::Url) -> Req {
        Req {
            http: self.clone(),
            url,
            headers: header::HeaderMap::new(),
        }
    }
}

/// [`Http::req`] ile kurulan istek.
pub(crate) struct Req {
    http: Http,
    url: reqwest::Url,
    headers: header::HeaderMap,
}

impl Req {
    /// Geçersiz ad ya da değer atlanır.
    pub(crate) fn header<K, V>(mut self, k: K, v: V) -> Self
    where
        header::HeaderName: TryFrom<K>,
        header::HeaderValue: TryFrom<V>,
    {
        if let (Ok(k), Ok(v)) = (
            header::HeaderName::try_from(k),
            header::HeaderValue::try_from(v),
        ) {
            self.headers.append(k, v);
        }
        self
    }

    pub(crate) fn headers(mut self, headers: &[(String, String)]) -> Self {
        for (k, v) in headers {
            self = self.header(k.as_str(), v.as_str());
        }
        self
    }

    /// Yönlendirmeleri izler: HTTPS dışına (izin yoksa) gidilmez, başka sunucuya giriş bilgisi ve
    /// çerez taşınmaz, sunucunun verdiği çerez kendi sitesine geri gider.
    pub(crate) async fn send(self) -> Result<reqwest::Response, DownloadError> {
        let Self {
            http,
            mut url,
            mut headers,
        } = self;
        // Dosya olduğu gibi istenir: sıkıştırılmış yanıtta boyut ve parçalar tutmaz.
        headers
            .entry(header::ACCEPT_ENCODING)
            .or_insert(header::HeaderValue::from_static("identity"));
        let mut own = headers.remove(header::COOKIE);
        for _ in 0..=MAX_REDIRECTS {
            headers.remove(header::COOKIE);
            let own_text = own.as_ref().map(|v| String::from_utf8_lossy(v.as_bytes()));
            if let Some(v) = http
                .jar
                .header(&url, own_text.as_deref())
                .and_then(|c| header::HeaderValue::from_bytes(c.as_bytes()).ok())
            {
                headers.insert(header::COOKIE, v);
            }
            let mut resp = http
                .once(&url, http.login.apply(&url, headers.clone()))
                .await?;
            if resp.status() == StatusCode::UNAUTHORIZED {
                resp = http.log_in(&url, &headers, resp).await?;
            }
            for v in resp.headers().get_all(header::SET_COOKIE) {
                http.jar
                    .store(resp.url(), &String::from_utf8_lossy(v.as_bytes()));
            }
            let Some(next) = redirect_target(&resp) else {
                return Ok(resp);
            };
            match next.scheme() {
                "https" => {}
                "http" if http.allow_insecure_http => {}
                _ => {
                    return Err(DownloadError::Unreachable(
                        Code::Network,
                        "HTTPS dışına yönlendirme reddedildi".into(),
                    ));
                }
            }
            let site =
                |u: &reqwest::Url| (u.host_str().map(str::to_string), u.port_or_known_default());
            if site(&next) != site(&url) {
                own = None;
                headers.remove(header::AUTHORIZATION);
                headers.remove(header::PROXY_AUTHORIZATION);
            }
            url = next;
        }
        Err(DownloadError::Unreachable(
            Code::Network,
            "çok fazla yönlendirme".into(),
        ))
    }
}

/// En çok bu kadar yönlendirme izlenir.
const MAX_REDIRECTS: usize = 10;

/// Yanıt başka adrese yolluyorsa o adres.
fn redirect_target(resp: &reqwest::Response) -> Option<reqwest::Url> {
    if !matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    // Bazı sunucular adresi ham UTF-8 gönderir.
    let to = String::from_utf8_lossy(resp.headers().get(header::LOCATION)?.as_bytes()).into_owned();
    resp.url().join(&to).ok()
}

/// Bir etkin bağlantının anlık durumu (C01 bağlantı tablosu).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveConn {
    pub id: SegId,
    pub start: u64,
    pub pos: u64,
    pub end: u64,
    pub bps: f64,
}

/// Canlı indirme ayrıntısı (C01): devam edilebilirlik, tamamlanan aralıklar ve etkin bağlantılar.
/// Aktarım dışında sürebilen adımlar (video: bilgi alma, birleştirme, dönüştürme).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Preparing,
    Downloading,
    /// Site "çok sık istiyorsun" dedi (galeri): verdiği süre kadar beklenir, iş kendisi sürer.
    Waiting,
    Merging,
    Converting,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveDetail {
    /// Yalnızca adım adım yürüyen işlerde (video); düz indirmede yok.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// Birden çok dosyalık işte (galeri) biten ve toplam dosya sayısı.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<(usize, usize)>,
    pub resumable: bool,
    pub protocol: String,
    /// Tamamlanmış bayt aralıkları `[başlangıç, bitiş)` (sıralı, kesişmez).
    pub done_ranges: Vec<(u64, u64)>,
    /// Şu an veri alan segmentler ve bağlantı hızları.
    pub conns: Vec<LiveConn>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub bytes_per_sec: f64,
    pub connections: usize,
    pub name: Option<String>,
    pub detail: Option<LiveDetail>,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    /// Sunucunun bildirdiği özetlerle karşılaştırma (uyuşmazlık uyarıdır, hata değil).
    pub checks: Vec<checksum::Check>,
    /// Ağdan alınan toplam bayt (fazla indirme ölçümü için).
    pub received: u64,
    /// Sunucunun bildirdiği ETag (senkronizasyon kuyruğu yeniden denetimi, E01).
    pub etag: Option<String>,
    /// Sunucunun bildirdiği Last-Modified (E01).
    pub last_modified: Option<String>,
}

/// Senkronizasyon kuyruğu için kaydedilen sunucu damgası (E01).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStamp {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub size: Option<u64>,
}

/// Senkronizasyon kuyruğu sunucu denetimi sonucu (E01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteChange {
    Unchanged,
    Changed,
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("adres geçersiz: {0}")]
    BadUrl(String),
    #[error("şifresiz bağlantı kapalı; Ayarlar'dan açılabilir")]
    InsecureRefused,
    #[error("sunucu yanıtı: HTTP {0}")]
    Status(u16),
    #[error("sunucu şimdilik istek kabul etmiyor (HTTP {status}){}", wait.map(|w| format!("; {} sn sonra denenmesini istiyor", w.as_secs())).unwrap_or_default())]
    RateLimited { status: u16, wait: Option<Duration> },
    #[error("sunucu aralık isteğini yanlış yanıtladı")]
    BadRange,
    #[error("dosya sunucuda değişti; eldeki kısım korunuyor, istenirse baştan indirilebilir")]
    Changed,
    #[error("{0}")]
    Refused(String),
    #[error("SHA-256 uyuşmuyor: beklenen {expected}, gelen {actual}")]
    Checksum { expected: String, actual: String },
    /// Proxy, DNS, sertifika veya bağdaştırıcı: yeniden denenmez.
    #[error("{1}")]
    Unreachable(Code, String),
    #[error("duraklatıldı")]
    Paused,
    #[error("ağ hatası: {1}")]
    Network(Code, String),
    #[error("disk hatası: {0}")]
    Io(#[from] std::io::Error),
}

impl From<reqwest::Error> for DownloadError {
    fn from(e: reqwest::Error) -> Self {
        let (msg, kind, code) = classify(&e);
        match kind {
            // Ayar veya güven sorunu: yeniden denemek aynı sonucu verir, kullanıcı hemen görsün.
            Kind::Permanent => DownloadError::Unreachable(code, msg),
            Kind::Transient => DownloadError::Network(code, msg),
        }
    }
}

impl DownloadError {
    /// Hata açıklayıcının kodu (§13 madde 10).
    pub fn code(&self) -> Code {
        match self {
            DownloadError::BadUrl(_) => Code::BadUrl,
            DownloadError::InsecureRefused => Code::Insecure,
            DownloadError::Status(s) => Code::from_status(*s),
            DownloadError::RateLimited { .. } => Code::RateLimited,
            DownloadError::BadRange => Code::BadRange,
            DownloadError::Changed => Code::Changed,
            DownloadError::Refused(_) => Code::LinkMismatch,
            DownloadError::Checksum { .. } => Code::Checksum,
            DownloadError::Unreachable(c, _) | DownloadError::Network(c, _) => *c,
            DownloadError::Paused => Code::Unknown,
            DownloadError::Io(e) => Code::from_io(e),
        }
    }
}

/// İstemci kurulamadı: ayar hatası.
pub(crate) fn net_error(e: crate::net::NetError) -> DownloadError {
    use crate::net::NetError as N;
    let code = match &e {
        N::BadProxy(_) => Code::Proxy,
        N::BadDns(_) => Code::Dns,
        N::InterfaceUnsupported => Code::Interface,
        N::Client(_) => Code::Network,
    };
    DownloadError::Unreachable(code, e.to_string())
}

enum Kind {
    Transient,
    Permanent,
}

/// reqwest hatasını kullanıcının anlayacağı metne çevirir (MDM D05).
pub fn explain(e: &reqwest::Error) -> String {
    classify(e).0
}

/// reqwest hatasının açıklayıcı kodu.
pub fn error_code(e: &reqwest::Error) -> Code {
    classify(e).2
}

fn classify(e: &reqwest::Error) -> (String, Kind, Code) {
    let mut chain = Vec::new();
    let mut cur: Option<&dyn std::error::Error> = Some(e);
    while let Some(c) = cur {
        chain.push(c.to_string());
        cur = c.source();
    }
    let all = chain.join(": ").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| all.contains(w));
    let detail = chain.last().cloned().unwrap_or_else(|| e.to_string());
    let with = |hint: &str, kind, code| (format!("{hint} ({detail})"), kind, code);
    use Kind::{Permanent, Transient};

    if has(&["certificate", "unknownissuer"]) {
        // Süresi dolmuş / henüz geçerli olmayan sertifika çoğu zaman yanlış saattir.
        let time = has(&["expired", "notvalidyet", "not valid yet"]);
        with(
            if time {
                "Sunucunun sertifikasının tarihi tutmuyor. Bilgisayarın tarihi ve saati doğru mu bakın."
            } else {
                "Sunucunun sertifikası doğrulanamadı. Saat yanlışsa düzeltin; kurum ağındaysanız kurumun kök sertifikasının sisteme yüklü olduğundan emin olun."
            },
            Permanent,
            if time { Code::CertTime } else { Code::Cert },
        )
    } else if has(&["proxy", "socks"]) {
        with(
            "Proxy'ye bağlanılamadı veya proxy isteği reddetti. Ağ ayarlarındaki proxy adresini ve \"Test\" sonucunu kontrol edin.",
            Permanent,
            if has(&["407", "authentication required"]) {
                Code::ProxyAuth
            } else {
                Code::Proxy
            },
        )
    } else if has(&[
        "device not configured",
        "no such device",
        "os error 6)",
        "os error 19)",
    ]) {
        with(
            "Seçili ağ bağdaştırıcısı yok veya kapalı. Bağdaştırıcıya bağlama açık olduğu için trafik başka yoldan gönderilmedi.",
            Permanent,
            Code::Interface,
        )
    } else if has(&["temporary failure", "try again", "server misbehaving"])
        && has(&["dns", "resolve", "lookup", "name"])
    {
        with(
            "Ad şu an çözümlenemiyor (DNS geçici olarak yanıt vermiyor).",
            Transient,
            Code::DnsTemp,
        )
    } else if has(&[
        "dns",
        "failed to lookup",
        "no record",
        "nodename nor servname",
        "name or service not known",
        "no such host",
    ]) {
        with(
            "Ad çözümlenemedi (DNS). Bağlantıyı ve Ağ ayarlarındaki DNS seçimini kontrol edin.",
            Permanent,
            Code::Dns,
        )
    } else if e.is_timeout() || has(&["timed out"]) {
        with("Sunucu zamanında yanıt vermedi.", Transient, Code::Timeout)
    } else if has(&["connection refused"]) {
        with("Sunucu bağlantıyı reddetti.", Transient, Code::ConnRefused)
    } else if has(&[
        "network is unreachable",
        "no route to host",
        "network is down",
    ]) {
        with(
            "Ağa ulaşılamıyor; bağlantı geri gelince yeniden denenecek.",
            Transient,
            Code::Offline,
        )
    } else if has(&[
        "connection reset",
        "broken pipe",
        "unexpected eof",
        "connection closed",
        "connection aborted",
    ]) {
        with("Bağlantı yarıda kesildi.", Transient, Code::ConnReset)
    } else {
        (detail, Transient, Code::Network)
    }
}

/// Devam bilgisi: `<ad>.akis.part.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct ResumeState {
    pub(crate) url: String,
    pub(crate) size: u64,
    pub(crate) etag: Option<String>,
    pub(crate) last_modified: Option<String>,
    pub(crate) done: Vec<(u64, u64)>,
}

struct Probe {
    url: reqwest::Url,
    size: Option<u64>,
    ranges: bool,
    etag: Option<String>,
    last_modified: Option<String>,
    name: Option<String>,
    content_type: Option<String>,
    protocol: String,
    /// Sunucunun bildirdiği dosya özetleri (B11).
    digests: Vec<(checksum::Algo, String)>,
    /// Yanıt başlıklarından CDN (C03).
    cdn: Option<&'static str>,
    /// RFC 7838 `Alt-Svc` yanıt başlığı (#1).
    alt_svc: Option<String>,
    /// Sunucu aralığı yok sayıp 200 ile tüm dosyayı göndermeye başladıysa o yanıt;
    /// ikinci istek açmak yerine buradan okunur.
    full_body: Option<reqwest::Response>,
    /// Yanıt yolda sıkıştırılmış; inerken açılır (boyutu önceden bilinmez, parçalanamaz).
    packed: bool,
    /// Yoklama dosyanın başını da istedi (`bytes=0-…`): sunucunun gönderdiği ilk parça ve
    /// uzunluğu. İndirme bu yanıtla başlar; ilk veri ayrı bir istek beklemez.
    head_body: Option<(reqwest::Response, u64)>,
}

impl Probe {
    fn if_range(&self, ignore_mtime: bool) -> Option<String> {
        let strong = self.etag.clone().filter(|e| usable_in_if_range(e));
        if ignore_mtime {
            strong
        } else {
            strong.or(self.last_modified.clone())
        }
    }

    fn is_html(&self) -> bool {
        self.content_type
            .as_deref()
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("text/html"))
    }

    /// Dosyanın adı: seçilen ad → sunucunun verdiği → adresin sonu. Kullanıcının seçtiği ada
    /// dokunulmaz; kendiliğinden bulunan ad uzantısızsa türünden tamamlanır. Kayıttaki ad
    /// adresten gelmişse (`images (12)`) o da kendiliğinden bulunmuş sayılır.
    fn file_name(&self, chosen: Option<&str>) -> String {
        let found = self.name.clone().or_else(|| name::from_url(&self.url));
        let chosen = chosen.and_then(name::sanitize);
        if let Some(c) = &chosen
            && ![c, name::without_number(c)].contains(&found.as_deref().unwrap_or_default())
        {
            return c.clone();
        }
        name::with_type_extension(
            chosen.or(found).unwrap_or_else(|| "indirme".into()),
            self.content_type.as_deref(),
        )
    }
}

/// `If-Range` yalnızca tırnaklı ve güçlü ETag kabul eder (RFC 9110 §13.1.5). Wikimedia gibi
/// tırnaksız gönderen sunucular aynı değeri geri alınca eşleştiremeyip tüm dosyayı yollar; dosya
/// değişmiş sanılmasın diye orada tarih kullanılır.
fn usable_in_if_range(etag: &str) -> bool {
    etag.len() > 2 && etag.starts_with('"') && etag.ends_with('"')
}

/// İndirmeden önce bağlantının bilgisi (dosya bilgisi penceresi, A04).
#[derive(Debug, Clone, Serialize)]
pub struct LinkInfo {
    /// Yönlendirmelerden sonraki adres.
    pub url: String,
    /// Sunucunun verdiği ya da adresten çıkan ad.
    pub name: String,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    /// Sunucu aralık isteğini kabul ediyor: durdurulup sürdürülebilir, çok bağlantı açılabilir.
    pub resumable: bool,
    pub protocol: String,
    pub ttfb_ms: u64,
    /// Dosya yerine web sayfası dönüyor (çoğunlukla oturum veya bağlantı süresi bitmiş).
    pub html: bool,
}

/// Bilgi isteğinin süresi.
pub const INSPECT_TIMEOUT: Duration = Duration::from_secs(20);

/// Tek bir küçük istekle (`Range: bytes=0-0`) dosyanın adını, boyutunu ve türünü öğrenir.
/// Gövde okunmaz; yeniden deneme yapılmaz.
pub async fn inspect(opts: &DownloadOptions) -> Result<LinkInfo, DownloadError> {
    if url::Url::parse(&opts.url).is_ok_and(|u| crate::manager::sftp::is_sftp(u.scheme())) {
        return crate::manager::sftp::inspect(opts).await;
    }
    if url::Url::parse(&opts.url).is_ok_and(|u| crate::ftp::is_ftp(u.scheme())) {
        return tokio::time::timeout(INSPECT_TIMEOUT, crate::ftp::inspect(opts))
            .await
            .map_err(|_| {
                DownloadError::Network(Code::Timeout, "sunucu 20 saniyede yanıt vermedi".into())
            })?;
    }
    let url = check_scheme(&opts.url, opts.allow_insecure_http)?;
    let http = Http::new(opts)?;
    let t0 = Instant::now();
    let p = tokio::time::timeout(INSPECT_TIMEOUT, probe(&http, &url, &opts.headers, 0))
        .await
        .map_err(|_| {
            DownloadError::Network(Code::Timeout, "sunucu 20 saniyede yanıt vermedi".into())
        })??;
    let ttfb_ms = t0.elapsed().as_millis() as u64;
    let name = p.file_name(opts.name.as_deref());
    Ok(LinkInfo {
        url: p.url.to_string(),
        name,
        size: p.size,
        content_type: p.content_type.clone(),
        resumable: p.ranges,
        protocol: p.protocol.clone(),
        ttfb_ms,
        html: p.is_html(),
    })
}

/// Senkronizasyon kuyruğunda (E01) sunucudaki dosyanın değişip değişmediğini hafif bir istekle
/// denetler (`HEAD` + koşullu `If-None-Match` / `If-Modified-Since`; 405/501'de yoklamaya düşer).
pub async fn check_remote_change(
    opts: &DownloadOptions,
    prev: &SyncStamp,
) -> Result<RemoteChange, DownloadError> {
    if url::Url::parse(&opts.url).is_ok_and(|u| crate::manager::sftp::is_sftp(u.scheme())) {
        return Ok(if crate::manager::sftp::changed(opts, prev.size).await? {
            RemoteChange::Changed
        } else {
            RemoteChange::Unchanged
        });
    }
    if url::Url::parse(&opts.url).is_ok_and(|u| crate::ftp::is_ftp(u.scheme())) {
        let info = tokio::time::timeout(INSPECT_TIMEOUT, crate::ftp::inspect(opts))
            .await
            .map_err(|_| {
                DownloadError::Network(Code::Timeout, "sunucu 20 saniyede yanıt vermedi".into())
            })??;
        return Ok(match (prev.size, info.size) {
            (Some(old), Some(new)) if old != new => RemoteChange::Changed,
            _ => RemoteChange::Unchanged,
        });
    }
    let url = check_scheme(&opts.url, opts.allow_insecure_http)?;
    let http = opts
        .network
        .client_with(opts.allow_insecure_http, &opts.trusted_certs, None)
        .map_err(net_error)?;
    let mut req = http.head(url.clone());
    for (k, v) in &opts.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if let Some(etag) = &prev.etag {
        req = req.header(reqwest::header::IF_NONE_MATCH, etag.as_str());
    }
    if !opts.ignore_mtime
        && let Some(lm) = &prev.last_modified
    {
        req = req.header(reqwest::header::IF_MODIFIED_SINCE, lm.as_str());
    }
    let resp = tokio::time::timeout(INSPECT_TIMEOUT, req.send())
        .await
        .map_err(|_| {
            DownloadError::Network(Code::Timeout, "sunucu 20 saniyede yanıt vermedi".into())
        })??;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(RemoteChange::Unchanged);
    }
    let (etag, last_modified, size) = if status == reqwest::StatusCode::METHOD_NOT_ALLOWED
        || status == reqwest::StatusCode::NOT_IMPLEMENTED
    {
        let p = tokio::time::timeout(
            INSPECT_TIMEOUT,
            probe(&Http::new(opts)?, &url, &opts.headers, 0),
        )
        .await
        .map_err(|_| {
            DownloadError::Network(Code::Timeout, "sunucu 20 saniyede yanıt vermedi".into())
        })??;
        (p.etag, p.last_modified, p.size)
    } else if status.is_success() {
        let h = resp.headers();
        let etag = h
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let lm = h
            .get(reqwest::header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let len = h
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        (etag, lm, len)
    } else {
        return Err(DownloadError::Status(status.as_u16()));
    };

    if let (Some(old), Some(new)) = (&prev.etag, &etag) {
        return Ok(if old != new {
            RemoteChange::Changed
        } else {
            RemoteChange::Unchanged
        });
    }
    if !opts.ignore_mtime
        && let (Some(old), Some(new)) = (&prev.last_modified, &last_modified)
    {
        return Ok(if old != new {
            RemoteChange::Changed
        } else {
            RemoteChange::Unchanged
        });
    }
    if let (Some(old), Some(new)) = (prev.size, size) {
        return Ok(if old != new {
            RemoteChange::Changed
        } else {
            RemoteChange::Unchanged
        });
    }
    Ok(RemoteChange::Unchanged)
}

/// Yarım dosyanın başından kesintisiz inmiş bayt sayısı (devam bilgisinden). Bilgi yoksa `None`.
pub fn saved_prefix(dir: &Path, name: &str) -> Option<u64> {
    let bytes = std::fs::read(state_path(dir, name)).ok()?;
    let s: ResumeState = serde_json::from_slice(&bytes).ok()?;
    Some(
        s.done
            .first()
            .filter(|(a, _)| *a == 0)
            .map_or(0, |(_, b)| (*b).min(s.size)),
    )
}

/// Yarım dosyanın tamamlanmış bayt aralıkları (devam bilgisinden, C01 harita çubuğu).
pub fn saved_ranges(dir: &Path, name: &str) -> Option<Vec<(u64, u64)>> {
    let bytes = std::fs::read(state_path(dir, name)).ok()?;
    let s: ResumeState = serde_json::from_slice(&bytes).ok()?;
    Some(s.done)
}

/// `wanted` adının ya da boşta olan ilk numaralı adın (`ad (1).uzantı` …) geçici dosyası.
pub(crate) fn claim_part(dir: &Path, wanted: &str) -> Result<(String, PartFile), DownloadError> {
    for n in 0..1000 {
        let name = if n == 0 {
            wanted.to_string()
        } else {
            storage::numbered(wanted, n)
        };
        if let Some(part) = PartFile::claim(dir, &name)? {
            return Ok((name, part));
        }
    }
    Err(std::io::Error::other("bu adla süren çok fazla indirme var").into())
}

/// HTTP/3 bağlantısı kurmayı dener (#1). Proxy ya da bağdaştırıcı seçiliyse hiç denenmez (QUIC
/// onları atlardı); kurulamazsa `None` ve rapora hata yazılır, indirme TCP'den yapılır.
async fn try_http3(
    opts: &DownloadOptions,
    url: &reqwest::Url,
) -> Option<crate::manager::http3::H3> {
    let host = url.host_str()?.to_string();
    let network = opts.network.clone();
    let ok = tokio::task::spawn_blocking(move || crate::manager::http3::allowed(&network, &host))
        .await
        .unwrap_or(false);
    if !ok || url.scheme() != "https" {
        return None;
    }
    match crate::manager::http3::connect(
        &opts.network,
        url,
        &opts.trusted_certs,
        opts.report.clone(),
    )
    .await
    {
        Ok(h3) => Some(h3),
        Err(e) => {
            let mut r = opts.report.lock().unwrap();
            r.h3_failed = true;
            r.h3_error = Some(e);
            None
        }
    }
}

/// `<ad>.akis.part.json` yolu.
pub fn state_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{}", storage::PART_SUFFIX))
        .with_extension("part.json")
}

/// Bir indirmeyi baştan sona yürütür. `cancel` true olunca duraklatır ve devam bilgisini yazar.
pub async fn run(
    opts: DownloadOptions,
    progress: Option<watch::Sender<Progress>>,
    cancel: Arc<AtomicBool>,
) -> Result<Outcome, DownloadError> {
    if url::Url::parse(&opts.url).is_ok_and(|u| crate::manager::sftp::is_sftp(u.scheme())) {
        return crate::manager::sftp::run(opts, progress, cancel).await;
    }
    if url::Url::parse(&opts.url).is_ok_and(|u| crate::ftp::is_ftp(u.scheme())) {
        return crate::ftp::run(opts, progress, cancel).await;
    }
    let url = check_scheme(&opts.url, opts.allow_insecure_http)?;
    let mut http = Http::new(&opts)?;
    if opts.http3 {
        http.h3 = try_http3(&opts, &url).await;
    }
    let t0 = Instant::now();
    // Yarım dosyanın başı zaten diskte: açık istek boşuna veri getirirdi.
    let resuming = opts
        .name
        .as_deref()
        .and_then(name::sanitize)
        .is_some_and(|n| {
            opts.dir
                .join(format!("{n}{}", storage::PART_SUFFIX))
                .exists()
        });
    let head = if resuming || !may_be_single_use(&url) {
        PROBE_HEAD
    } else {
        OPEN_HEAD
    };
    let mut probe = with_retry(&cancel, &opts.report, opts.max_server_wait, || {
        probe(&http, &url, &opts.headers, head)
    })
    .await?;
    let ttfb = t0.elapsed();
    {
        let mut r = opts.report.lock().unwrap();
        r.ttfb_ms = Some(t0.elapsed().as_millis() as u64);
        r.ranges = Some(probe.ranges);
        r.endless = probe.size.is_none() && !probe.packed;
        // Dosyanın başı ayrı istekle geldi: gerisini de vereceği ancak ikinci istekte belli olur.
        r.unconfirmed = matches!(
            (&probe.head_body, probe.size),
            (Some((_, n)), Some(size))
                if size > *n || size > PROBE_HEAD && opts.connections > 1
        );
        r.protocol = Some(probe.protocol.clone());
        r.cdn = probe.cdn.map(str::to_string);
        r.alt_svc = probe.alt_svc.clone();
    }
    // Yarım kalan dosya hangi adla başladıysa onunla sürer.
    let wanted = opts
        .name
        .as_deref()
        .and_then(name::sanitize)
        .filter(|n| {
            opts.dir
                .join(format!("{n}{}", storage::PART_SUFFIX))
                .exists()
        })
        .unwrap_or_else(|| probe.file_name(opts.name.as_deref()));
    std::fs::create_dir_all(&opts.dir)?;
    // Aynı klasörde aynı adı süren başka indirme varsa numaralı ad (geçici dosya paylaşılmaz).
    // Seçilen ad ilk ilerlemeyle yöneticiye gider; devam ederken aynı dosya bulunur.
    let (file_name, part) = claim_part(&opts.dir, &wanted)?;
    let state_path = state_path(&opts.dir, &file_name);
    // Dosya sunucuda değiştiyse eldeki kısma dokunmadan durulur (yer ayırma bile yapılmaz).
    let resume = match (probe.size, probe.ranges) {
        (Some(size), true) => match load_resume(&state_path, &probe, size, opts.ignore_mtime) {
            Resume::Changed => return Err(DownloadError::Changed),
            Resume::Same(done) => done,
            Resume::Verify(done) => {
                let part_path = opts
                    .dir
                    .join(format!("{file_name}{}", storage::PART_SUFFIX));
                if !same_bytes_on_server(&http, &probe.url, &opts.headers, &part_path, &done)
                    .await?
                {
                    return Err(DownloadError::Changed);
                }
                done
            }
            Resume::Fresh => Vec::new(),
        },
        _ => Vec::new(),
    };
    part.reserve(probe.size)?;
    let part = Arc::new(part);
    let received = Arc::new(AtomicU64::new(0));
    let max = if opts.allow_more_connections {
        MAX_CONNECTIONS_UNLOCKED
    } else {
        MAX_CONNECTIONS
    };
    let conns = opts.connections.clamp(1, max);

    let report = |p: Progress| {
        if let Some(tx) = &progress {
            let _ = tx.send(p);
        }
    };
    // Ad ve boyut hemen bildirilir: yönetici yarım dosyayı bulabilsin (ilk rapor 250 ms sonra).
    // Sürdürmede inen kısım da bildirilir; yoksa ilerleme penceresi bir an "%0 — 0 B" gösteriyordu.
    report(Progress {
        downloaded: resume.iter().map(|(a, b)| b.saturating_sub(*a)).sum(),
        total: probe.size,
        bytes_per_sec: 0.0,
        connections: 0,
        name: Some(file_name.clone()),
        detail: Some(LiveDetail {
            items: None,
            stage: None,
            resumable: probe.ranges && probe.size.is_some(),
            protocol: probe.protocol.clone(),
            done_ranges: resume.clone(),
            conns: Vec::new(),
        }),
    });

    let size = match (probe.size, probe.ranges) {
        (Some(size), true) => {
            if resume.is_empty() {
                part.set_len(size)?;
            }
            let if_range = probe.if_range(opts.ignore_mtime);
            let main = Source::new(probe.url.clone(), opts.headers.clone(), if_range, false);
            let mut sources = vec![main];
            if !opts.mirrors.is_empty() {
                sources.extend(check_mirrors(&http, &sources[0], &opts, size, &cancel).await);
            }
            let planner = Arc::new(Mutex::new(Planner::new(
                size,
                plan_for(opts.plan, ttfb),
                &resume,
            )));
            let ctx = Ctx {
                head: Arc::new(Mutex::new(probe.head_body.take())),
                wake: Arc::new(tokio::sync::Notify::new()),
                cap: Arc::new(AtomicUsize::new(usize::MAX)),
                http: http.clone(),
                network: opts.network.clone(),
                max_server_wait: opts.max_server_wait,
                trusted_certs: opts.trusted_certs.clone(),
                sources: Arc::new(sources),
                planner: planner.clone(),
                part: part.clone(),
                received: received.clone(),
                rates: Arc::new(Mutex::new(HashMap::new())),
                cancel: cancel.clone(),
                live: Arc::default(),
                peak: Arc::default(),
                limit_hit: Arc::default(),
                sole: Arc::default(),
                running: Arc::default(),
                started: Instant::now(),
                last_any_ms: Arc::default(),
                reopens: Arc::default(),
                max_reopens: conns * 2,
                retried: Arc::default(),
                recent: Arc::default(),
                report: opts.report.clone(),
                ramp: opts.ramp,
                ramp_jump: opts.ramp_jump,
                auto_max: opts.auto_max.map(|n| n.min(max)).filter(|n| *n > conns),
                ttfb,
                limiter: opts.limiter.clone(),
            };
            let reporter = {
                let (planner, received, name, protocol) = (
                    planner.clone(),
                    received.clone(),
                    file_name.clone(),
                    probe.protocol.clone(),
                );
                let tx = progress.clone();
                let state = (
                    state_path.clone(),
                    probe.url.to_string(),
                    probe.etag.clone(),
                    probe.last_modified.clone(),
                );
                tokio::spawn(async move {
                    let mut speed = SpeedWindow::new(received.load(Ordering::Relaxed));
                    // Bağlantı tablosundaki hız da son ~2 sn'den. Bölme kararlarının kullandığı
                    // ilk bayttan beri ortalama, sonradan verilen sınırda dakikalarca yüksek kalıyordu.
                    let mut seg_speed: HashMap<SegId, SpeedWindow> = HashMap::new();
                    let mut tick = 0u32;
                    loop {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let (done, active, ranges, segs) = {
                            let p = planner.lock().unwrap();
                            (
                                p.done_bytes(),
                                p.active_segments(),
                                p.done_ranges(),
                                p.segments(),
                            )
                        };
                        seg_speed.retain(|id, _| segs.iter().any(|s| s.id == *id));
                        let conns: Vec<LiveConn> = segs
                            .into_iter()
                            .map(|s| LiveConn {
                                id: s.id,
                                start: s.start,
                                pos: s.pos,
                                end: s.end,
                                bps: seg_speed
                                    .entry(s.id)
                                    .or_insert_with(|| SpeedWindow::new(s.pos))
                                    .update(s.pos),
                            })
                            .collect();
                        let bps = speed.update(received.load(Ordering::Relaxed));
                        if let Some(tx) = &tx {
                            let _ = tx.send(Progress {
                                downloaded: done,
                                total: Some(size),
                                bytes_per_sec: bps,
                                connections: active,
                                name: Some(name.clone()),
                                detail: Some(LiveDetail {
                                    items: None,
                                    stage: None,
                                    resumable: true,
                                    protocol: protocol.clone(),
                                    done_ranges: ranges.clone(),
                                    conns,
                                }),
                            });
                        }
                        tick += 1;
                        if tick.is_multiple_of(8) {
                            save_resume(
                                &state.0,
                                &ResumeState {
                                    url: state.1.clone(),
                                    size,
                                    etag: state.2.clone(),
                                    last_modified: state.3.clone(),
                                    done: ranges,
                                },
                            );
                        }
                    }
                })
            };
            let result = drive(&ctx, conns).await;
            reporter.abort();
            ctx.finish_report();
            let done_ranges = planner.lock().unwrap().done_ranges();
            let rs = ResumeState {
                url: probe.url.to_string(),
                size,
                etag: probe.etag.clone(),
                last_modified: probe.last_modified.clone(),
                done: done_ranges,
            };
            if let Err(e) = result {
                save_resume(&state_path, &rs);
                return Err(e);
            }
            size
        }
        _ => {
            if !opts.mirrors.is_empty() {
                opts.report.lock().unwrap().mirrors = opts
                    .mirrors
                    .iter()
                    .map(|m| MirrorReport {
                        url: m.clone(),
                        used: false,
                        note: Some(
                            "sunucu dosyayı parça parça göndermiyor; aynalar kullanılamaz".into(),
                        ),
                        bytes: 0,
                    })
                    .collect();
            }
            single_stream(
                &http,
                &mut probe,
                &opts.headers,
                &part,
                &received,
                (&cancel, &opts.keep, opts.limiter.as_deref()),
                &report,
            )
            .await?
        }
    };

    // SHA-256 her zaman; sunucu başka özet bildirdiyse o da aynı okumada.
    let mut algos = vec![checksum::Algo::Sha256];
    algos.extend(probe.digests.iter().map(|(a, _)| *a));
    // Diske yazdırma (fsync) ile özet aynı anda ve çalışma iş parçacıklarının dışında: özet
    // sayfa önbelleğinden okur, ikisi birbirini beklemez (büyük dosyada bitiş beklemesi kısalır).
    let syncing = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || part.finish())
    };
    let hashing = {
        let path = part.path().to_path_buf();
        tokio::task::spawn_blocking(move || checksum::hash_file(&path, &algos, None))
    };
    fn joined<T>(r: Result<std::io::Result<T>, tokio::task::JoinError>) -> std::io::Result<T> {
        r.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
    }
    let sums = joined(hashing.await)?;
    joined(syncing.await)?;
    let sum_of = |a| {
        sums.iter()
            .find(|(x, _)| *x == a)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let sha = sum_of(checksum::Algo::Sha256);
    let checks: Vec<checksum::Check> = probe
        .digests
        .iter()
        .map(|(a, expected)| checksum::Check {
            algo: *a,
            ok: sum_of(*a) == *expected,
            expected: expected.clone(),
            source: checksum::Source::Server,
        })
        .collect();
    if let Some(expected) = &opts.expected_sha256
        && !expected.eq_ignore_ascii_case(&sha)
    {
        return Err(DownloadError::Checksum {
            expected: expected.clone(),
            actual: sha,
        });
    }
    let time = opts
        .server_time
        .then_some(probe.last_modified.as_deref())
        .flatten()
        .and_then(|v| httpdate::parse_http_date(v).ok());
    let finish = storage::Finish {
        origin: opts.mark_origin.then_some(probe.url.as_str()),
        time,
    };
    let path = storage::publish(part.path(), &opts.dir, &file_name, &finish)?;
    let _ = std::fs::remove_file(&state_path);
    report(Progress {
        downloaded: size,
        total: Some(size),
        bytes_per_sec: 0.0,
        connections: 0,
        name: Some(file_name),
        detail: Some(LiveDetail {
            items: None,
            stage: None,
            resumable: probe.ranges,
            protocol: probe.protocol.clone(),
            done_ranges: if size > 0 {
                vec![(0, size)]
            } else {
                Vec::new()
            },
            conns: Vec::new(),
        }),
    });
    Ok(Outcome {
        path,
        size,
        sha256: sha,
        checks,
        received: received.load(Ordering::Relaxed),
        etag: probe.etag.clone(),
        last_modified: probe.last_modified.clone(),
    })
}

pub(crate) fn check_scheme(
    raw: &str,
    allow_insecure_http: bool,
) -> Result<reqwest::Url, DownloadError> {
    let url = reqwest::Url::parse(raw).map_err(|e| DownloadError::BadUrl(e.to_string()))?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if allow_insecure_http => Ok(url),
        "http" => Err(DownloadError::InsecureRefused),
        s => Err(DownloadError::BadUrl(format!("desteklenmeyen şema: {s}"))),
    }
}

/// Süresi dolan bağlantının yerine verilen yeni adresin aynı dosyayı gösterdiğini denetler
/// (C10). Hiçbir şey yazmaz. Dosyanın son adresini döndürür.
pub async fn check_new_link(
    opts: &DownloadOptions,
    name: Option<&str>,
    known_size: Option<u64>,
) -> Result<String, DownloadError> {
    let url = check_scheme(opts.url.trim(), opts.allow_insecure_http)?;
    let p = probe(&Http::new(opts)?, &url, &opts.headers, 0).await?;
    if p.is_html() {
        return Err(DownloadError::Refused(
            "Bu adres dosya yerine bir web sayfası gönderiyor (giriş veya bekleme sayfası olabilir)."
                .into(),
        ));
    }
    let saved = name.and_then(|n| {
        let text = std::fs::read_to_string(state_path(&opts.dir, n)).ok()?;
        serde_json::from_str::<ResumeState>(&text).ok()
    });
    let size = saved.as_ref().map(|s| s.size).or(known_size);
    if let (Some(want), Some(got)) = (size, p.size)
        && want != got
    {
        return Err(DownloadError::Refused(format!(
            "Bu adresteki dosyanın boyutu farklı ({got} bayt, beklenen {want}); başka bir dosya."
        )));
    }
    if size.is_some() && p.size.is_none() {
        return Err(DownloadError::Refused(
            "Bu adres dosyanın boyutunu bildirmiyor; aynı dosya olduğu doğrulanamadı.".into(),
        ));
    }
    if let Some(s) = &saved {
        let etag_differs = matches!((&s.etag, &p.etag), (Some(a), Some(b)) if a != b);
        let date_differs = !opts.ignore_mtime
            && matches!((&s.last_modified, &p.last_modified), (Some(a), Some(b)) if a != b);
        if etag_differs || date_differs {
            return Err(DownloadError::Refused(
                "Bu adresteki dosyanın sürümü farklı (ETag veya değişiklik tarihi tutmuyor)."
                    .into(),
            ));
        }
        if !p.ranges {
            return Err(DownloadError::Refused(
                "Bu adres dosyayı parça parça göndermiyor; kalan kısım buradan sürdürülemez."
                    .into(),
            ));
        }
    }
    Ok(p.url.to_string())
}

enum Resume {
    /// Devam bilgisi yok: baştan.
    Fresh,
    Same(Vec<(u64, u64)>),
    /// Sunucu ne ETag ne Last-Modified gönderiyor, boyut aynı: eldeki baytlar sunucudakiyle
    /// karşılaştırılarak karar verilir (`same_bytes_on_server`).
    Verify(Vec<(u64, u64)>),
    /// Önceki çalışmanın dosyasıyla sunucudaki dosya farklı.
    Changed,
}

/// Doğrulayıcısız sunucuda sürdürmeden önce karşılaştırılan örneğin boyutu (baştan ve sondan).
const VERIFY_SAMPLE: u64 = 16 * 1024;

/// Karşılaştırılacak aralıklar: inmiş kısmın başı ve sonu (değişen dosya çoğu zaman sondan
/// farklılaşır; baş da eklenir). Aralıklar `[a, b)`.
fn verify_samples(done: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut ranges: Vec<(u64, u64)> = done.iter().copied().filter(|(a, b)| a < b).collect();
    ranges.sort_unstable();
    let (Some(&first), Some(&last)) = (ranges.first(), ranges.iter().max_by_key(|(_, b)| *b))
    else {
        return Vec::new();
    };
    let head = (first.0, first.1.min(first.0 + VERIFY_SAMPLE));
    let tail = (last.1.saturating_sub(VERIFY_SAMPLE).max(last.0), last.1);
    if head == tail {
        vec![head]
    } else {
        vec![head, tail]
    }
}

/// Eldeki yarım dosyanın örnek baytları sunucudakiyle aynı mı? Okunamayan yarım dosya "farklı"
/// sayılır; sunucuya ulaşılamazsa hata döner (dosya değişti denmez).
async fn same_bytes_on_server(
    http: &Http,
    url: &reqwest::Url,
    headers: &[(String, String)],
    part: &Path,
    done: &[(u64, u64)],
) -> Result<bool, DownloadError> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let samples = verify_samples(done);
    if samples.is_empty() {
        return Ok(false);
    }
    let Ok(mut file) = std::fs::File::open(part) else {
        return Ok(false);
    };
    for (a, b) in samples {
        let mut local = vec![0u8; (b - a) as usize];
        if file.seek(SeekFrom::Start(a)).is_err() || file.read_exact(&mut local).is_err() {
            return Ok(false);
        }
        let remote = get_range(http, url, headers, None, (a, b))
            .await
            .map_err(|e| DownloadError::Network(Code::Server, format!("devam denetimi: {e}")))?;
        if remote != local {
            return Ok(false);
        }
    }
    Ok(true)
}

fn load_resume(path: &Path, probe: &Probe, size: u64, ignore_mtime: bool) -> Resume {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Resume::Fresh;
    };
    let Ok(s) = serde_json::from_str::<ResumeState>(&text) else {
        return Resume::Fresh;
    };
    if s.done.iter().all(|(a, b)| a >= b) {
        return Resume::Fresh;
    }
    let same = s.size == size
        && match (&s.etag, &probe.etag) {
            (Some(a), Some(b)) => a == b && !a.starts_with("W/"),
            (None, None) => {
                if !ignore_mtime && s.last_modified.is_none() && probe.last_modified.is_none() {
                    // Hiç doğrulayıcı yok: baytlara bakılarak karar verilir.
                    return if s.size == size {
                        Resume::Verify(s.done)
                    } else {
                        Resume::Changed
                    };
                }
                ignore_mtime
                    || (s.last_modified.is_some() && s.last_modified == probe.last_modified)
            }
            _ => false,
        };
    if same {
        Resume::Same(s.done)
    } else {
        Resume::Changed
    }
}

pub(crate) fn save_resume(path: &Path, s: &ResumeState) {
    if let Ok(text) = serde_json::to_vec(s) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

pub(crate) fn apply_headers(
    mut rb: reqwest::RequestBuilder,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    for (k, v) in headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    rb
}

fn is_html(resp: &reqwest::Response) -> bool {
    resp.headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.to_ascii_lowercase().starts_with("text/html"))
}

/// `Content-Range: bytes A-B/T` başlığındaki `(A, B)`.
fn content_range(resp: &reqwest::Response) -> Option<(u64, u64)> {
    let v = resp.headers().get(header::CONTENT_RANGE)?.to_str().ok()?;
    let (a, b) = v
        .strip_prefix("bytes ")?
        .split('/')
        .next()?
        .split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn total_from_range(resp: &reqwest::Response) -> Option<u64> {
    total_from_headers(resp.headers())
}

/// `Content-Range: bytes 0-0/1234` → 1234.
pub(crate) fn total_from_headers(h: &header::HeaderMap) -> Option<u64> {
    h.get(header::CONTENT_RANGE)?
        .to_str()
        .ok()?
        .rsplit('/')
        .next()?
        .parse()
        .ok()
}

async fn probe(
    http: &Http,
    url: &reqwest::Url,
    headers: &[(String, String)],
    head: u64,
) -> Result<Probe, DownloadError> {
    let ask = || http.req(url.clone()).headers(headers);
    let part = |n: u64| ask().header(header::RANGE, format!("bytes=0-{}", n.saturating_sub(1)));
    let mut resp = if head == OPEN_HEAD {
        let open = ask().header(header::RANGE, "bytes=0-").send().await?;
        // Bazı sunucular açık aralığı "dosyanın tamamı" sayıp 200 döner ama parça da verir.
        let gives_parts = open.status() == StatusCode::OK
            && packing(&open).is_none()
            && open.content_length().is_none_or(|n| n > PROBE_HEAD)
            && open
                .headers()
                .get(header::ACCEPT_RANGES)
                .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"bytes"));
        match gives_parts {
            true => match part(PROBE_HEAD).send().await {
                Ok(r) if r.status() == StatusCode::PARTIAL_CONTENT => r,
                _ => open,
            },
            false => open,
        }
    } else {
        part(head).send().await?
    };
    // Boş dosyada ya da aralık istemeyen sunucuda aralıklı istek reddedilir; tarayıcı gibi
    // aralıksız istenir. O da olmazsa ilk yanıt geçerlidir. Sıkıştırılmış yanıtın parçası tek
    // başına açılamaz: o da baştan sona istenir.
    if matches!(
        resp.status().as_u16(),
        400 | 403 | 405 | 406 | 416 | 500 | 501
    ) || resp.status() == StatusCode::PARTIAL_CONTENT && packing(&resp).is_some()
    {
        let whole = ask().send().await?;
        if whole.status() == StatusCode::OK {
            resp = whole;
        }
    }
    let packed = resp.status() == StatusCode::OK && packing(&resp).is_some();
    let status = resp.status();
    if matches!(status.as_u16(), 429 | 503) {
        return Err(DownloadError::RateLimited {
            status: status.as_u16(),
            wait: retry_after(&resp),
        });
    }
    if !status.is_success() {
        return Err(DownloadError::Status(status.as_u16()));
    }
    let h = resp.headers();
    let text = |k: header::HeaderName| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
    let total = total_from_range(&resp);
    let (size, ranges) = if status == StatusCode::PARTIAL_CONTENT {
        (total, total.is_some())
    } else {
        // Sıkıştırılmış yanıtta bildirilen, dosyanın değil yanıtın boyu.
        (resp.content_length().filter(|_| !packed), false)
    };
    let (etag, last_modified) = (text(header::ETAG), text(header::LAST_MODIFIED));
    // Bazı sunucular adı ham UTF-8 gönderir (`to_str` yalnızca ASCII kabul eder).
    let name = h
        .get(header::CONTENT_DISPOSITION)
        .map(|v| name::header_text(v.as_bytes()))
        .and_then(|v| name::from_content_disposition(&v));
    let content_type = text(header::CONTENT_TYPE);
    let digests = if packed {
        Vec::new()
    } else {
        checksum::server_digests(h, status == StatusCode::OK)
    };
    let cdn = crate::geo::cdn_from_headers(h);
    let alt_svc = h
        .get("alt-svc")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let protocol = match resp.version() {
        reqwest::Version::HTTP_09 => "HTTP/0.9",
        reqwest::Version::HTTP_10 => "HTTP/1.0",
        reqwest::Version::HTTP_2 => "HTTP/2",
        reqwest::Version::HTTP_3 => "HTTP/3",
        _ => "HTTP/1.1",
    }
    .to_string();
    let final_url = resp.url().clone();
    // Başı isteyen yoklamada 206 ve 0'dan başlayan aralık: yanıt ilk parça olarak okunur.
    let head_len = (head > 1 && status == StatusCode::PARTIAL_CONTENT)
        .then(|| content_range(&resp))
        .flatten()
        .filter(|(start, _)| *start == 0)
        .map(|(_, end)| end + 1);
    let (full_body, head_body) = match head_len {
        _ if status == StatusCode::OK => (Some(resp), None),
        Some(n) => (None, Some((resp, n))),
        None => (None, None),
    };
    Ok(Probe {
        protocol,
        url: final_url,
        size,
        ranges,
        etag,
        last_modified,
        name,
        content_type,
        digests,
        cdn,
        alt_svc,
        head_body,
        full_body,
        packed,
    })
}

/// Yolda sıkıştırılmış yanıtın türü.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Packing {
    Gzip,
    Deflate,
}

/// Sunucu istenmediği hâlde yanıtı yolda sıkıştırdıysa (`Content-Encoding`) türü. `.tar.gz`
/// gibi dosyanın kendisi sıkıştırılmışsa `None`: birçok sunucu onları da böyle bildirir.
fn packing(resp: &reqwest::Response) -> Option<Packing> {
    let h = resp.headers();
    let enc = h.get(header::CONTENT_ENCODING)?.to_str().ok()?.trim();
    let kind = match enc.to_ascii_lowercase().as_str() {
        "gzip" | "x-gzip" => Packing::Gzip,
        "deflate" => Packing::Deflate,
        _ => return None,
    };
    let file = h
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| name::from_content_disposition(&name::header_text(v.as_bytes())))
        .or_else(|| name::from_url(resp.url()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let gz_type = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.to_ascii_lowercase().contains("gzip"));
    let gz_file = [".gz", ".tgz", ".svgz"].iter().any(|e| file.ends_with(e));
    (!gz_type && !gz_file).then_some(kind)
}

/// Yolda sıkıştırılmış yanıtı açar; sıkıştırılmamış yanıt olduğu gibi geçer.
enum Unpack {
    Plain,
    /// Başlık sıkıştırılmış diyor; ilk baytlar gelince belli olacak (bazı sunucular yanlış
    /// bildirir, içerik düzdür).
    Unknown(Packing, Vec<u8>),
    Gzip(flate2::write::MultiGzDecoder<Vec<u8>>),
    Zlib(flate2::write::ZlibDecoder<Vec<u8>>),
}

impl Unpack {
    fn new(p: Option<Packing>) -> Self {
        p.map_or(Self::Plain, |p| Self::Unknown(p, Vec::new()))
    }

    /// Yazılacak baytlar.
    fn feed<'a>(&mut self, data: &'a [u8]) -> std::io::Result<std::borrow::Cow<'a, [u8]>> {
        use std::io::Write as _;
        if let Self::Unknown(kind, seen) = self {
            seen.extend_from_slice(data);
            if seen.len() < 2 {
                return Ok(Vec::new().into());
            }
            let (kind, seen) = (*kind, std::mem::take(seen));
            let zlib = seen[0] & 0x0f == 8 && u16::from_be_bytes([seen[0], seen[1]]) % 31 == 0;
            *self = match kind {
                Packing::Gzip if seen.starts_with(&[0x1f, 0x8b]) => {
                    Self::Gzip(flate2::write::MultiGzDecoder::new(Vec::new()))
                }
                Packing::Deflate if zlib => Self::Zlib(flate2::write::ZlibDecoder::new(Vec::new())),
                _ => Self::Plain,
            };
            return Ok(self.feed(&seen)?.into_owned().into());
        }
        Ok(match self {
            Self::Plain | Self::Unknown(..) => data.into(),
            Self::Gzip(d) => {
                d.write_all(data)?;
                std::mem::take(d.get_mut()).into()
            }
            Self::Zlib(d) => {
                d.write_all(data)?;
                std::mem::take(d.get_mut()).into()
            }
        })
    }

    /// Akış bitti: kalan baytlar; sıkıştırılmış veri yarımsa hata.
    fn finish(self) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Plain => Ok(Vec::new()),
            Self::Unknown(_, seen) => Ok(seen),
            Self::Gzip(d) => d.finish(),
            Self::Zlib(d) => d.finish(),
        }
    }
}

/// Geçici hatalarda 2 / 8 / 30 sn bekleyerek yeniden dener; sunucu `Retry-After` verdiyse ona uyar.
async fn with_retry<T, F, Fut>(
    cancel: &AtomicBool,
    report: &Mutex<RunReport>,
    max_wait: Duration,
    mut f: F,
) -> Result<T, DownloadError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, DownloadError>>,
{
    let mut attempt = 0;
    loop {
        let Some(r) = or_cancel(cancel, f()).await else {
            return Err(DownloadError::Paused);
        };
        match r {
            Ok(v) => return Ok(v),
            Err(e) if attempt < BACKOFF.len() && is_transient(&e) => {
                let mut wait = BACKOFF[attempt];
                if let DownloadError::RateLimited { wait: w, .. } = &e {
                    let mut r = report.lock().unwrap();
                    r.rate_limited = true;
                    r.retry_after_secs = w.map(|w| w.as_secs());
                    if let Some(w) = w {
                        if *w > max_wait {
                            return Err(e);
                        }
                        wait = (*w).max(Duration::from_millis(100));
                    }
                }
                sleep_or_cancel(wait, cancel).await;
                attempt += 1;
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused);
                }
            }
            Err(e) => {
                if let DownloadError::RateLimited { wait, .. } = &e {
                    let mut r = report.lock().unwrap();
                    r.rate_limited = true;
                    r.retry_after_secs = wait.map(|w| w.as_secs());
                }
                return Err(e);
            }
        }
    }
}

/// Yanıt beklenirken de duraklatma hemen işlesin: `None` = duraklatıldı.
pub(crate) async fn or_cancel<F: std::future::Future>(
    cancel: &AtomicBool,
    f: F,
) -> Option<F::Output> {
    tokio::pin!(f);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        tokio::select! {
            r = &mut f => return Some(r),
            _ = tokio::time::sleep(CANCEL_POLL) => {}
        }
    }
}

/// Uzun beklemeler duraklatmayı geciktirmesin.
async fn sleep_or_cancel(d: Duration, cancel: &AtomicBool) {
    let until = Instant::now() + d;
    while Instant::now() < until && !cancel.load(Ordering::Relaxed) {
        tokio::time::sleep((until - Instant::now()).min(Duration::from_millis(200))).await;
    }
}

fn is_transient(e: &DownloadError) -> bool {
    matches!(
        e,
        DownloadError::Network(..) | DownloadError::RateLimited { .. }
    ) || matches!(e, DownloadError::Status(s) if [408, 425, 500, 502, 504].contains(s))
}

/// `Retry-After`: saniye veya HTTP tarihi.
fn retry_after(resp: &reqwest::Response) -> Option<Duration> {
    let v = resp
        .headers()
        .get(header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    if let Ok(secs) = v.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let at = httpdate::parse_http_date(v).ok()?;
    Some(
        at.duration_since(SystemTime::now())
            .unwrap_or(Duration::ZERO),
    )
}

/// Bir indirme adresi: dosyanın kendi adresi (0) veya bir ayna.
struct Source {
    /// Kullanıcının yazdığı adres (rapor için).
    label: String,
    url: reqwest::Url,
    headers: Vec<(String, String)>,
    if_range: Option<String>,
    mirror: bool,
    dropped: AtomicBool,
    fails: AtomicUsize,
    bytes: AtomicU64,
    note: Mutex<Option<String>>,
}

impl Source {
    fn new(
        url: reqwest::Url,
        headers: Vec<(String, String)>,
        if_range: Option<String>,
        mirror: bool,
    ) -> Self {
        Self {
            label: url.to_string(),
            url,
            headers,
            if_range,
            mirror,
            dropped: AtomicBool::new(false),
            fails: AtomicUsize::new(0),
            bytes: AtomicU64::new(0),
            note: Mutex::new(None),
        }
    }
}

/// Kullanıcıya gösterilecek kısa neden.
fn why(e: DownloadError) -> String {
    match e {
        DownloadError::Network(_, m) | DownloadError::Unreachable(_, m) => m,
        e => e.to_string(),
    }
}

/// Aralığı tümüyle okur (ayna karşılaştırması için küçük parçalar).
async fn get_range(
    http: &Http,
    url: &reqwest::Url,
    headers: &[(String, String)],
    if_range: Option<&str>,
    (a, b): (u64, u64),
) -> Result<Vec<u8>, String> {
    let mut rb = http
        .req(url.clone())
        .headers(headers)
        .header(header::RANGE, format!("bytes={a}-{}", b - 1));
    if let Some(v) = if_range {
        rb = rb.header(header::IF_RANGE, v);
    }
    let resp = tokio::time::timeout(Duration::from_secs(30), rb.send())
        .await
        .map_err(|_| "yanıt vermedi".to_string())?
        .map_err(why)?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        return Err(format!(
            "parça istendi, HTTP {} geldi",
            resp.status().as_u16()
        ));
    }
    if is_html(&resp) {
        return Err("dosya yerine web sayfası gönderdi".into());
    }
    let body = tokio::time::timeout(Duration::from_secs(30), resp.bytes())
        .await
        .map_err(|_| "yanıt vermedi".to_string())?
        .map_err(|e| explain(&e))?;
    Ok(body.to_vec())
}

/// Aynayı kullanmadan önce: parça gönderiyor mu, boyut aynı mı, baş/orta/son baytlar aynı mı.
/// Aynaya indirmenin başlıkları, çerezleri ve Referer'ı gitmez; yalnızca Akış'ın kimliği.
async fn check_mirror(
    http: &Http,
    main: &Source,
    raw: &str,
    size: u64,
    allow_insecure_http: bool,
) -> Result<Source, String> {
    let url = check_scheme(raw.trim(), allow_insecure_http).map_err(|e| e.to_string())?;
    let resp = tokio::time::timeout(
        Duration::from_secs(30),
        http.req(url.clone())
            .header(header::RANGE, "bytes=0-0")
            .send(),
    )
    .await
    .map_err(|_| "yanıt vermedi".to_string())?
    .map_err(why)?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        return Err(if resp.status().is_success() {
            "parça (aralık) göndermiyor".into()
        } else {
            format!("HTTP {}", resp.status().as_u16())
        });
    }
    if is_html(&resp) {
        return Err("dosya yerine web sayfası gönderdi".into());
    }
    match total_from_range(&resp) {
        Some(t) if t == size => {}
        Some(t) => return Err(format!("boyutu farklı ({t} bayt, beklenen {size})")),
        None => return Err("boyutunu bildirmiyor".into()),
    }
    let text = |k: header::HeaderName| {
        resp.headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let if_range = text(header::ETAG)
        .filter(|e| usable_in_if_range(e))
        .or(text(header::LAST_MODIFIED));
    let final_url = resp.url().clone();
    drop(resp);
    let n = SAMPLE.min(size);
    let mid = (size / 2).saturating_sub(n / 2);
    let mut samples = vec![(0, n), (mid, mid + n), (size - n, size)];
    samples.dedup();
    for r in samples {
        let (a, b) = tokio::join!(
            get_range(http, &main.url, &main.headers, main.if_range.as_deref(), r),
            get_range(http, &final_url, &[], if_range.as_deref(), r),
        );
        let a = a.map_err(|e| format!("dosyanın kendi adresi: {e}"))?;
        if a != b? {
            return Err("içeriği farklı (başka bir dosya)".into());
        }
    }
    let mut src = Source::new(final_url, Vec::new(), if_range, true);
    src.label = raw.to_string();
    Ok(src)
}

/// Aynaları paralel denetler; geçenler kaynak olur, hepsi rapora yazılır.
async fn check_mirrors(
    http: &Http,
    main: &Source,
    opts: &DownloadOptions,
    size: u64,
    cancel: &AtomicBool,
) -> Vec<Source> {
    let checks = opts
        .mirrors
        .iter()
        .filter(|m| m.trim() != main.url.as_str())
        .map(|m| async move {
            let r = check_mirror(http, main, m, size, opts.allow_insecure_http).await;
            (m.clone(), r)
        });
    let results = futures_util::future::join_all(checks).await;
    let mut out = Vec::new();
    let mut rep = Vec::new();
    for (m, r) in results {
        match r {
            Ok(src) if !cancel.load(Ordering::Relaxed) => {
                rep.push(MirrorReport {
                    url: m,
                    used: true,
                    note: None,
                    bytes: 0,
                });
                out.push(src);
            }
            Ok(_) => {}
            Err(e) => rep.push(MirrorReport {
                url: m,
                used: false,
                note: Some(e),
                bytes: 0,
            }),
        }
    }
    opts.report.lock().unwrap().mirrors = rep;
    out
}

#[derive(Clone)]
struct Ctx {
    /// Yoklamanın getirdiği dosya başı (`[0, n)` yanıtı); ilk işçi yeni istek açmadan okur.
    head: Arc<Mutex<Option<(reqwest::Response, u64)>>>,
    http: Http,
    network: Network,
    trusted_certs: Vec<String>,
    sources: Arc<Vec<Source>>,
    planner: Arc<Mutex<Planner>>,
    part: Arc<PartFile>,
    received: Arc<AtomicU64>,
    rates: Arc<Mutex<HashMap<SegId, f64>>>,
    cancel: Arc<AtomicBool>,
    /// Dosyanın kendi adresinden şu an veri alan bağlantılar ve en yüksek değeri.
    live: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    /// Sunucu, diğerleri sürerken yeni bağlantıyı reddetti (C06 sınır öğrenme).
    limit_hit: Arc<AtomicBool>,
    /// Sunucu ilk yanıttan başka hiçbir isteği kabul etmedi: dosyayı ilk bağlantı bitirir.
    sole: Arc<AtomicBool>,
    /// Bu turda hâlâ çalışan işçiler; sonuncusu sınıra takılsa da çekilmez.
    running: Arc<AtomicUsize>,
    /// Bağlantılar kademeli açılır (bilinmeyen sunucu).
    ramp: bool,
    /// Kademe ilk ölçümden sonra basamaksız tam sayıya çıkar (sunucu bu sayıyı kaldırdı).
    ramp_jump: bool,
    /// Otomatik kipte çıkılabilecek en yüksek bağlantı sayısı.
    auto_max: Option<usize>,
    /// Yoklamanın ilk yanıt süresi.
    ttfb: Duration,
    /// Bağlantı üst sınırı: kademeli açılış fazla bağlantının hızı düşürdüğünü görünce
    /// konur; üstündeki işçiler işlerini bırakıp çekilir.
    cap: Arc<AtomicUsize>,
    /// Bir segment bitince ya da işi serbest kalınca boşta bekleyen işçileri uyandırır;
    /// sonda yoklama aralığı kadar beklenmez.
    wake: Arc<tokio::sync::Notify>,
    started: Instant,
    /// Herhangi bir bağlantıdan son verinin geldiği an (`started`'dan ms).
    last_any_ms: Arc<AtomicU64>,
    reopens: Arc<AtomicUsize>,
    max_reopens: usize,
    /// Veri aldıktan sonra kopan veya susan, hemen yeniden açılan bağlantılar.
    retried: Arc<AtomicUsize>,
    /// Son bitirilen segmentlerin hızları: boşta bekleyenler de "diğerleri" sayılır.
    recent: Arc<Mutex<std::collections::VecDeque<(Instant, f64)>>>,
    report: Arc<Mutex<RunReport>>,
    limiter: Option<Arc<crate::manager::throttle::TokenBucket>>,
    max_server_wait: Duration,
}

impl Ctx {
    /// Öğrenilen bağlantı sınırı: canlı akış zirvesi, üst sınır konduysa ondan büyük değil.
    fn limit(&self) -> usize {
        self.peak
            .load(Ordering::Relaxed)
            .min(self.cap.load(Ordering::Relaxed))
            .max(1)
    }

    /// Sunucunun bağlantı sınırı görüldü. İş çalma temkinli olur: kesilen bağlantı yeniden
    /// bağlanırken sunucu eskisini henüz kapatmamış olabilir, yeni bağlantı sınırı aşıp
    /// askıda kalır (OVH).
    fn hit_limit(&self) {
        self.limit_hit.store(true, Ordering::SeqCst);
        self.planner.lock().unwrap().cautious();
    }

    /// Çalışan işçi üst sınırın üstünde mi.
    fn over_cap(&self) -> bool {
        self.running.load(Ordering::SeqCst) > self.cap.load(Ordering::SeqCst)
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// İşçinin bu istekte kullanacağı kaynak: bırakılmamış kaynaklar arasında sırayla.
    fn pick(&self, worker: usize) -> usize {
        let alive: Vec<usize> = (0..self.sources.len())
            .filter(|&i| !self.sources[i].dropped.load(Ordering::Relaxed))
            .collect();
        alive[worker % alive.len()]
    }

    fn drop_mirror(&self, i: usize, why: String) {
        let s = &self.sources[i];
        if s.mirror && !s.dropped.swap(true, Ordering::SeqCst) {
            *s.note.lock().unwrap() = Some(why);
        }
    }

    fn finish_report(&self) {
        let mut r = self.report.lock().unwrap();
        if self.limit_hit.load(Ordering::Relaxed) {
            r.limit = Some(self.limit());
        }
        r.peak = Some(self.peak.load(Ordering::Relaxed)).filter(|n| *n > 0);
        r.reopened = self.reopens.load(Ordering::Relaxed) + self.retried.load(Ordering::Relaxed);
        for s in self.sources.iter().filter(|s| s.mirror) {
            if let Some(m) = r.mirrors.iter_mut().find(|m| m.used && m.url == s.label) {
                m.bytes = s.bytes.load(Ordering::Relaxed);
                if let Some(n) = s.note.lock().unwrap().clone() {
                    m.note = Some(format!("bırakıldı: {n}"));
                }
            }
        }
    }
}

/// Dosyanın kendi adresinden veri alan bağlantı sayacı.
struct Live<'a>(&'a Ctx);

impl<'a> Live<'a> {
    fn new(ctx: &'a Ctx) -> Self {
        let n = ctx.live.fetch_add(1, Ordering::SeqCst) + 1;
        ctx.peak.fetch_max(n, Ordering::SeqCst);
        Live(ctx)
    }
}

impl Drop for Live<'_> {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Bağlantı görevlerini çalıştırır; hepsi bitince dosya tamamlanmadıysa yeniden dener.
async fn drive(ctx: &Ctx, conns: usize) -> Result<(), DownloadError> {
    let mut rounds = 0usize;
    loop {
        // Önceki turda sunucu sınırı görüldüyse yeni tur o kadar bağlantıyla başlar.
        let conns = if ctx.limit_hit.load(Ordering::Relaxed) {
            ctx.limit().clamp(1, conns)
        } else {
            conns
        };
        // Kademeli açılış: sınır henüz görülmediyse az bağlantıyla başlanır.
        // Yoklama küçük dosyanın tamamını getirdiyse başka bağlantı açılmaz.
        let whole = {
            let size = ctx.planner.lock().unwrap().size();
            matches!(&*ctx.head.lock().unwrap(), Some((_, n)) if *n >= size && size <= PROBE_HEAD)
        };
        let conns = if whole { 1 } else { conns };
        let ramping = ctx.ramp && !ctx.limit_hit.load(Ordering::Relaxed) && conns > RAMP_START;
        let start = match ramping {
            // Sunucu bu sayıyı daha önce kaldırdı: basamak beklenmez, ceza denetimi sürer.
            true if ctx.ttfb >= RAMP_FAR && ctx.ramp_jump => conns,
            true if ctx.ttfb >= RAMP_FAR => RAMP_START_FAR.min(conns),
            true => RAMP_START,
            false => conns,
        };
        ctx.running.store(start, Ordering::SeqCst);
        let initial = {
            let mut p = ctx.planner.lock().unwrap();
            // Yoklama dosyanın başını getirdiyse o kısım ilk işçinin: istek beklemeden akar.
            let head = ctx.head.lock().unwrap().take();
            let head_seg = head.as_ref().and_then(|(_, n)| {
                let own = p.head_share(PROBE_HEAD, start).min(*n);
                p.reserve_head(own, start)
            });
            // Baş bağlantısının payı ayrıldıysa kalan alan diğerlerinindir.
            let own = usize::from(p.has_follow());
            // Sonra açılacak bağlantılar işi bunlardan böler ([`Planner::grow`]).
            let mut v = p.initial(start - own);
            if let Some(h) = head_seg {
                *ctx.head.lock().unwrap() = head;
                v.insert(0, h);
                // İşçi sayısı değişmez: fazla kalan parça boşluğa döner, sonra alınır.
                while v.len() > start {
                    if let Some(a) = v.pop() {
                        p.abort(a.seg);
                    }
                }
            }
            v
        };
        let mut tasks: Vec<_> = (0..start)
            .map(|i| spawn_worker(ctx, i, initial.get(i).copied()))
            .collect();
        if ramping {
            ramp(ctx, &mut tasks, start, conns).await;
        }
        let mut first_error = None;
        for t in tasks {
            if let Ok(Err(e)) = t.await {
                first_error.get_or_insert(e);
            }
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Paused);
        }
        if ctx.planner.lock().unwrap().is_complete() {
            return Ok(());
        }
        match first_error {
            Some(e) if !is_transient(&e) => return Err(e),
            Some(e) if rounds >= BACKOFF.len() => return Err(e),
            _ => {}
        }
        if rounds >= 8 {
            return Err(DownloadError::Network(
                Code::Stalled,
                "indirme ilerlemiyor".into(),
            ));
        }
        sleep_or_cancel(BACKOFF[rounds.min(BACKOFF.len() - 1)], &ctx.cancel).await;
        rounds += 1;
    }
}

/// İş çalma eşikleri sunucuya uzaklığa göre: kesilen bağlantı yeniden bağlanır (TCP + TLS +
/// istek, ilk yanıt süresi kadar) ve yavaş başlar. Yakın sunucuda (yerel ağ) çalma sık ve
/// küçük olabilir; uzak sunucuda kalan süre en az 3 × ilk yanıt süresi (en çok 2 sn) olmalı,
/// koruma payı da en az bir ilk yanıt süresi kadar veri.
fn plan_for(mut cfg: PlanConfig, ttfb: Duration) -> PlanConfig {
    let t = ttfb.as_secs_f64();
    cfg.min_steal_eta = cfg.min_steal_eta.max((3.0 * t).min(2.0));
    cfg.guard_secs = cfg.guard_secs.max(t.min(0.5));
    cfg.delay_secs = cfg.delay_secs.max(t.min(2.0));
    cfg.steal_min = cfg.steal_min.max(if t > 0.02 { 256 << 10 } else { 0 });
    cfg
}

/// Kademeli açılış (bkz. `docs/ENGINE.md`). İlk `start` bağlantının toplam hızı `RAMP_DWELL`
/// boyunca ölçülür (dayanak), sonra açılanların hepsi veri alır oldukça bağlantılar beklemeden
/// ikiye katlanır. Tam sayıda `RAMP_CHECK` boyunca yeniden ölçülür: hız dayanağın yarısının
/// altındaysa (sunucu çok bağlantıyı cezalandırıyor) sayı yarıya indirilir; hız toparlanınca o
/// sayı sınır olarak öğrenilir. `RAMP_START`'a inildiği hâlde toparlanmazsa düşüş hattan
/// gelmiştir: bağlantılar geri açılır, sınır öğrenilmez. Dayanak, ilk bağlantının diğerleri
/// kurulurken tek başına aldığı hızın altına inmez (ceza ilk basamakta da başlamış olabilir).
async fn ramp(
    ctx: &Ctx,
    tasks: &mut Vec<tokio::task::JoinHandle<Result<(), DownloadError>>>,
    start: usize,
    conns: usize,
) {
    enum Phase {
        Reference,
        Grow,
        Check,
        Down {
            bad: f64,
        },
        /// Otomatik kip: sürdürülen sayının hızı.
        Base,
        /// Otomatik kip: bağlantılar `prev`'den artırıldı, eski hız `base`.
        Trial {
            prev: usize,
            base: f64,
            at: Instant,
            early: bool,
        },
    }
    let settle = (ctx.ttfb * 5).clamp(Duration::from_millis(500), Duration::from_secs(2));
    let mut phase = Phase::Reference;
    let mut spawned = start;
    let mut level = conns;
    let mut reference: f64 = 0.0;
    // Tek bağlantının hızı: ilk örnek ve ölçülen değer.
    let mut alone: Option<(Instant, u64)> = None;
    let mut single: f64 = 0.0;
    // İlk `start` bağlantının hızı; `reference`'tan farkı sonradan yükselmemesi.
    let mut first: f64 = 0.0;
    let reference_dwell = if ctx.ttfb >= RAMP_FAR {
        // Yeni bağlantılar kurulurken ölçüm zaten bu kadar sürer.
        RAMP_DWELL.saturating_sub(ctx.ttfb)
    } else {
        RAMP_DWELL
    };
    // Dayanak penceresinin başı: yeni bağlantılar kurulurken de ölçüm sürer, kısa ilk ölçüm
    // (yavaş başlangıç) dayanağı düşük göstermez.
    let mut reference_from = Instant::now();
    let mut samples: std::collections::VecDeque<(Instant, u64)> = Default::default();
    let mut since: Option<Instant> = None;
    // `rate`: sürenlerin ölçülen toplam hızı; yeni bağlantılar işi ona göre böler.
    let spawn_up_to = |tasks: &mut Vec<_>, spawned: &mut usize, n: usize, rate: f64| {
        let have = ctx.running.load(Ordering::SeqCst);
        if n > have {
            ctx.planner.lock().unwrap().grow(rate / have.max(1) as f64);
            ctx.running.fetch_add(n - have, Ordering::SeqCst);
            tasks.extend((*spawned..*spawned + n - have).map(|i| spawn_worker(ctx, i, None)));
            *spawned += n - have;
        }
    };
    loop {
        // Dosya iki yoklama arasında biterse kalan süre beklenmez.
        let tick = tokio::time::sleep(RAMP_POLL);
        tokio::pin!(tick);
        loop {
            tokio::select! {
                _ = &mut tick => break,
                _ = ctx.wake.notified() => {
                    if ctx.planner.lock().unwrap().is_complete() {
                        return;
                    }
                }
            }
        }
        if ctx.cancel.load(Ordering::Relaxed)
            || ctx.limit_hit.load(Ordering::Relaxed)
            || ctx.sole.load(Ordering::Relaxed)
            || tasks.iter().all(|t| t.is_finished())
            || ctx.planner.lock().unwrap().is_complete()
        {
            return;
        }
        let now = Instant::now();
        samples.push_back((now, ctx.received.load(Ordering::Relaxed)));
        while samples.len() > 400 {
            samples.pop_front();
        }
        if ctx.peak.load(Ordering::SeqCst) == 1 {
            let (t, n) = *alone.get_or_insert(samples[samples.len() - 1]);
            if now - t >= RAMP_FAR / 2 {
                single = (samples[samples.len() - 1].1 - n) as f64 / (now - t).as_secs_f64();
            }
        }
        // Ölçüm, hedef sayıdaki bağlantıların hepsi veri alır olunca başlar.
        let ready = match phase {
            Phase::Down { .. } => ctx.running.load(Ordering::SeqCst) <= level,
            _ => ctx.peak.load(Ordering::SeqCst) >= ctx.running.load(Ordering::SeqCst),
        };
        if let Phase::Trial { at, .. } = phase
            && !ready
            && now - at > AUTO_WAIT
        {
            return;
        }
        if !ready {
            since = None;
            continue;
        }
        let t0 = *since.get_or_insert(now);
        // Hız bağlantı sayısıyla birlikte artıyor mu: ilk basamağa ya da tek bağlantıya göre.
        let early =
            matches!(phase, Phase::Check) && ctx.auto_max.is_some() && now - t0 >= EARLY_CHECK && {
                let rate = rate_since(&samples, t0);
                let doubled = conns >= start * 2 && first > 0.0 && rate >= first * EARLY_SCALE;
                doubled || (single > 0.0 && rate >= single * conns as f64 * EARLY_SCALE / 2.0)
            };
        if early {
            phase = Phase::Base;
        }
        let dwell = match phase {
            Phase::Reference => reference_dwell,
            Phase::Grow => Duration::ZERO,
            Phase::Check => RAMP_CHECK,
            // Çekilen bağlantıları sunucu hemen görmeyebilir: ölçüm biraz sonra başlar.
            Phase::Down { .. } => RAMP_SETTLE + RAMP_CHECK,
            Phase::Base | Phase::Trial { .. } => settle + AUTO_MEASURE,
        };
        // Denemede hız çöktüyse (sunucu cezalandırıyor) ölçümün bitmesi beklenmez.
        let window = match phase {
            Phase::Trial { early: true, .. } => EARLY_CHECK,
            _ => RAMP_CHECK,
        };
        let collapsed = matches!(phase, Phase::Trial { base, .. }
            if now - t0 >= window && rate_since(&samples, now - window) < base * RAMP_WORSE);
        if now - t0 < dwell && !collapsed && !early {
            continue;
        }
        let from = match phase {
            _ if early => t0,
            Phase::Down { .. } => (t0 + RAMP_SETTLE).max(now - RAMP_CHECK),
            Phase::Trial { .. } if collapsed => now - window,
            Phase::Base | Phase::Trial { .. } => t0 + settle,
            _ => t0,
        };
        let rate = rate_since(&samples, from);
        since = None;
        match phase {
            Phase::Reference => {
                reference = rate.max(single);
                first = rate;
                reference_from = t0;
                phase = Phase::Grow;
                // Sunucu bu sayıyı önceden kaldırdıysa basamaksız: her yeni bağlantının TCP + TLS
                // kurulumu internette ~1 sn, basamak başına bir kez beklenmesin.
                let n = if ctx.ramp_jump {
                    conns
                } else {
                    (start * 2).min(conns)
                };
                // Uzak sunucuda ölçüm yeni başladı: yoklama bağlantısının hızı daha doğru.
                let have = ctx.running.load(Ordering::SeqCst) as f64;
                spawn_up_to(tasks, &mut spawned, n, rate.max(single * have));
            }
            Phase::Grow if ctx.running.load(Ordering::SeqCst) < conns => {
                reference = reference.max(rate_since(&samples, reference_from));
                let n = (ctx.running.load(Ordering::SeqCst) * 2).min(conns);
                spawn_up_to(tasks, &mut spawned, n, reference);
            }
            Phase::Grow => {
                reference = reference.max(rate_since(&samples, reference_from));
                phase = Phase::Check;
            }
            Phase::Check if rate >= reference * RAMP_WORSE => match ctx.auto_max {
                Some(_) => phase = Phase::Base,
                None => return,
            },
            Phase::Check => {
                level = (conns / 2).max(RAMP_START);
                ctx.cap.store(level, Ordering::SeqCst);
                ctx.wake.notify_waiters();
                phase = Phase::Down { bad: rate };
            }
            Phase::Down { bad } => {
                if rate >= reference * RAMP_WORSE || rate >= bad * 1.5 {
                    // Az bağlantıyla hız toparlandı: sınır bu.
                    ctx.hit_limit();
                    return;
                }
                if now - t0 < RAMP_SETTLE + RAMP_CHECK + RAMP_PATIENCE {
                    since = Some(t0);
                    continue;
                }
                if level > RAMP_START {
                    level = (level / 2).max(RAMP_START);
                    ctx.cap.store(level, Ordering::SeqCst);
                    ctx.wake.notify_waiters();
                } else {
                    // Bağlantı azalınca da toparlanmadı: düşüş hattan; geri açılır.
                    ctx.cap.store(usize::MAX, Ordering::SeqCst);
                    spawn_up_to(tasks, &mut spawned, conns, rate);
                    return;
                }
            }
            Phase::Base => {
                // Hızı kullanıcının sınırı belirliyorsa bağlantı eklemek bir şey öğretmez.
                if ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0) {
                    continue;
                }
                let have = ctx.running.load(Ordering::SeqCst);
                let max = ctx.auto_max.unwrap_or(have);
                let left = {
                    let p = ctx.planner.lock().unwrap();
                    p.size() - p.done_bytes()
                };
                if have >= max || rate <= 0.0 || (left as f64) < rate * AUTO_MIN_LEFT {
                    return;
                }
                spawn_up_to(tasks, &mut spawned, (have * 2).min(max), rate);
                phase = Phase::Trial {
                    prev: have,
                    base: rate,
                    at: now,
                    early,
                };
            }
            Phase::Trial { prev, base, .. } => {
                if rate >= base * AUTO_GAIN {
                    ctx.report.lock().unwrap().best = Some(ctx.running.load(Ordering::SeqCst));
                    phase = Phase::Base;
                    continue;
                }
                // Fazlası işe yaramadı: eklenenler çekilir, sunucu boşuna meşgul edilmez.
                ctx.report.lock().unwrap().best = Some(prev);
                ctx.cap.store(prev, Ordering::SeqCst);
                ctx.wake.notify_waiters();
                if rate < base * RAMP_WORSE {
                    ctx.hit_limit();
                }
                return;
            }
        }
    }
}

/// `since` anından son örneğe kadar toplam hız (bayt/sn).
fn rate_since(samples: &std::collections::VecDeque<(Instant, u64)>, since: Instant) -> f64 {
    let (Some(first), Some(last)) = (samples.iter().find(|(t, _)| *t >= since), samples.back())
    else {
        return 0.0;
    };
    let dt = (last.0 - first.0).as_secs_f64();
    if dt <= 0.0 {
        return 0.0;
    }
    (last.1 - first.1) as f64 / dt
}

/// Bir işçi görevi başlatır. Her işçinin kendi istemcisi = kendi TCP bağlantısı: ortak
/// istemcide HTTP/2 tüm aralıkları tek bağlantıda çoklar, akış başına hız sınırı olan
/// sunucularda kazanç kalmaz. İstemci görevin içinde kurulur; işçiler birbirini beklemez.
fn spawn_worker(
    ctx: &Ctx,
    i: usize,
    first: Option<Assignment>,
) -> tokio::task::JoinHandle<Result<(), DownloadError>> {
    let mut ctx = ctx.clone();
    tokio::spawn(async move {
        if i > 0 {
            // Ayarlar başta denetlendi; burada kurulamazsa ortak istemciyle devam edilir.
            if let Ok(c) = ctx.network.client_stepwise(&ctx.trusted_certs) {
                ctx.http = ctx.http.with_tcp(c);
            }
        }
        worker(ctx, i, first).await
    })
}

/// `fetch`'in başarısızlık türleri.
enum Fail {
    /// Bağlantı yenilenir (yavaş, susan veya bırakılan ayna); hata sayılmaz.
    Reopen,
    /// Sunucu daha fazla bağlantı istemiyor (429/503 ya da ek bağlantıya yanıt yok): işçi
    /// son işçi değilse çekilir, diğerleri sürer; sonuncuysa `Error` gibi bekleyip yeniden dener.
    Limit(DownloadError, Option<Duration>),
    /// Sunucu bu isteği kalıcı olarak reddetti (401/403/404/410): başka işçi sürüyorsa iş ona
    /// kalır, sonuncuysa indirme bu hatayla biter.
    Refused(DownloadError),
    /// Bağlantı üst sınırın üstünde: iş bırakılır, işçi çekilir (sınır kadarı kalır).
    Shed,
    Error(DownloadError, Option<Duration>),
}

impl From<DownloadError> for Fail {
    fn from(e: DownloadError) -> Self {
        Fail::Error(e, None)
    }
}

/// Turda çalışan işçi sayacı: işçi bitince düşer; çekilme sırasında zaten düşürülmüştür.
struct Running {
    n: Arc<AtomicUsize>,
    retired: bool,
}

impl Running {
    /// Başka işçi kaldıysa çekilir. Karşılaştırmalı azaltma: iki işçi aynı anda son ikiyse
    /// yalnızca biri çekilir.
    /// Çalışan sayısı `floor`'un üstündeyse bu işçiyi çeker.
    fn try_retire(&mut self, floor: usize) -> bool {
        let mut n = self.n.load(Ordering::SeqCst);
        while n > floor.max(1) {
            match self
                .n
                .compare_exchange_weak(n, n - 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => {
                    self.retired = true;
                    return true;
                }
                Err(now) => n = now,
            }
        }
        false
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.retired {
            self.n.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

async fn worker(ctx: Ctx, index: usize, mut next: Option<Assignment>) -> Result<(), DownloadError> {
    let mut failures = 0usize;
    let mut running = Running {
        n: ctx.running.clone(),
        retired: false,
    };
    loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        if ctx.over_cap() && running.try_retire(ctx.cap.load(Ordering::SeqCst)) {
            if let Some(a) = next.take() {
                ctx.planner.lock().unwrap().abort(a.seg);
            }
            ctx.wake.notify_waiters();
            return Ok(());
        }
        // Sunucu ikinci isteği reddetti: kalanı ilk yanıt getirir, yeni istek açılmaz.
        if index > 0 && next.is_none() && ctx.sole.load(Ordering::SeqCst) && running.try_retire(1) {
            return Ok(());
        }
        let asg = match next.take() {
            Some(a) => a,
            None => {
                let rates = ctx.rates.lock().unwrap().clone();
                let (asg, waiting) = {
                    let mut p = ctx.planner.lock().unwrap();
                    let a = p.next(|id| rates.get(&id).copied().unwrap_or(0.0));
                    (a, !p.is_complete() && p.active_segments() > 0)
                };
                match asg {
                    Some(a) => a,
                    // Bölünecek iş henüz yok ama segmentler sürüyor: hızlar ölçülünce tekrar bak.
                    None if waiting => {
                        tokio::select! {
                            _ = tokio::time::sleep(IDLE_POLL) => {}
                            _ = ctx.wake.notified() => {}
                        }
                        continue;
                    }
                    None => return Ok(()),
                }
            }
        };
        let source = ctx.pick(index);
        // Açık duran yanıt yeni parçalara geçebilir: yarım kalırsa son parçası bırakılır.
        let mut seg = asg.seg;
        let result = fetch(&ctx, source, asg, &mut seg).await;
        if result.is_err() {
            ctx.planner.lock().unwrap().abort(seg);
            ctx.rates.lock().unwrap().remove(&seg);
        }
        ctx.wake.notify_waiters();
        // Sınır: işçi çekilir, işi diğerlerine kalır; canlı akış zirvesi sınır olarak öğrenilir.
        if matches!(result, Err(Fail::Limit(..))) && running.try_retire(1) {
            ctx.hit_limit();
            return Ok(());
        }
        match result {
            Ok(()) => failures = 0,
            Err(Fail::Reopen | Fail::Shed) => {}
            Err(Fail::Refused(e)) => {
                if !running.try_retire(1) {
                    return Err(e);
                }
                if ctx.report.lock().unwrap().unconfirmed {
                    ctx.sole.store(true, Ordering::SeqCst);
                    ctx.wake.notify_waiters();
                }
                return Ok(());
            }
            Err(Fail::Error(e, wait) | Fail::Limit(e, wait)) => {
                if !is_transient(&e) || failures >= BACKOFF.len() {
                    return Err(e);
                }
                if let DownloadError::RateLimited { wait: w, .. } = &e {
                    let mut r = ctx.report.lock().unwrap();
                    r.rate_limited = true;
                    r.retry_after_secs = w.map(|w| w.as_secs());
                }
                if wait.is_some_and(|w| w > ctx.max_server_wait) {
                    return Err(e);
                }
                let wait = wait.unwrap_or(BACKOFF[failures]);
                failures += 1;
                sleep_or_cancel(wait, &ctx.cancel).await;
            }
        }
    }
}

/// Aynada bir sorun: üst üste `MIRROR_MAX_FAILS` olursa bırakılır; indirme sürer.
fn mirror_trouble(ctx: &Ctx, i: usize, why: String) -> Fail {
    let n = ctx.sources[i].fails.fetch_add(1, Ordering::SeqCst) + 1;
    if n >= MIRROR_MAX_FAILS {
        ctx.drop_mirror(i, format!("{n} kez üst üste koptu ({why})"));
    }
    Fail::Reopen
}

/// Adres bir anahtar ya da imza taşıyor: sunucu onu yalnızca bir kez kabul ediyor olabilir.
/// Yanlış tahminin bedeli küçüktür (biraz fazla veri ya da eski davranış).
fn may_be_single_use(url: &reqwest::Url) -> bool {
    const KEYS: [&str; 16] = [
        "token", "sig", "hash", "expire", "key", "ticket", "auth", "sess", "once", "nonce",
        "secret", "code", "md5", "hmac", "policy", "st",
    ];
    // Rastgele üretilmiş parça: uzun, yalnızca harf-rakam, ikisi de var ve kelimeye benzemiyor.
    let random = |s: &str| {
        s.split(['-', '_', '=', '~', '.']).any(|p| {
            let digits = p.bytes().filter(u8::is_ascii_digit).count();
            p.len() >= 14
                && digits >= 3
                && p.len() - digits >= 3
                && p.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    };
    url.query_pairs().any(|(k, v)| {
        let k = k.to_ascii_lowercase();
        random(&v)
            || KEYS
                .iter()
                .any(|w| if w.len() < 3 { k == *w } else { k.contains(w) })
    }) || url.path_segments().is_some_and(|mut p| p.any(random))
}

/// İlk yanıtın payı `at`'te bitti: hemen ardındaki alan boşsa aynı yanıttan devam edilir.
/// Sunucu henüz hiçbir ek isteği kabul etmediyse kararı beklenir; reddederse o alan boşalır.
async fn carry_on(ctx: &Ctx, at: u64, end: u64) -> Option<Assignment> {
    let from = Instant::now();
    while at < end && !ctx.cancel.load(Ordering::Relaxed) && !ctx.over_cap() {
        if let Some(a) = ctx.planner.lock().unwrap().take_at(at, end) {
            return Some(a);
        }
        if !ctx.report.lock().unwrap().unconfirmed || from.elapsed() >= FIRST_BYTE_LIMIT {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(RAMP_POLL) => {}
            _ = ctx.wake.notified() => {}
        }
    }
    None
}

async fn fetch(ctx: &Ctx, si: usize, asg: Assignment, seg: &mut SegId) -> Result<(), Fail> {
    let src = &ctx.sources[si];
    // Yoklamanın getirdiği dosya başı: bu parça için istek zaten yapıldı ve yanıt yolda.
    let head = (si == 0 && asg.start == 0 && !src.mirror)
        .then(|| ctx.head.lock().unwrap().take())
        .flatten()
        .filter(|(_, n)| asg.end <= *n);
    // İlk yanıtın getirebileceği son bayt; payı bitince dosyaya buradan devam edebilir.
    let open_to = head.as_ref().map(|(_, n)| *n);
    let resp = if let Some((resp, _)) = head {
        resp
    } else {
        let mut rb = ctx.http.req(src.url.clone()).headers(&src.headers).header(
            header::RANGE,
            format!("bytes={}-{}", asg.start, asg.end - 1),
        );
        if let Some(v) = &src.if_range {
            rb = rb.header(header::IF_RANGE, v);
        }
        // Yanıt beklenirken: sunucu bu indirmede veri verdiyse ek bağlantı en çok EXTRA_CONN_WAIT
        // bekler; sınırın üstündeki bağlantıyı yanıtsız bırakan sunucuda (OVH) işçi çekilir, iş
        // veri alan bağlantılara geçer. Hiç yanıt yoksa FIRST_BYTE_LIMIT sonra yeniden denenir.
        let asked = Instant::now();
        let send = rb.send();
        tokio::pin!(send);
        let sent = loop {
            match tokio::time::timeout(STREAM_POLL, &mut send).await {
                Ok(r) => break r,
                Err(_) => {
                    if ctx.cancel.load(Ordering::Relaxed) {
                        return Err(DownloadError::Paused.into());
                    }
                    let waited = asked.elapsed();
                    // Yanıtsız istek için genel sınır (eskiden yoktu: başlık gelmeyen istek
                    // sonsuza dek bekliyordu).
                    if waited >= FIRST_BYTE_LIMIT {
                        if src.mirror {
                            return Err(mirror_trouble(ctx, si, "yanıt gelmedi".into()));
                        }
                        return Err(Fail::Error(
                            DownloadError::Network(Code::Stalled, "sunucu yanıt vermedi".into()),
                            None,
                        ));
                    }
                    // Sunucu bu indirmede en az bir bağlantıya veri verdiyse (o bağlantı işini
                    // bitirmiş olsa da) yanıtsız kalan ek bağlantı sınır sayılır.
                    if !src.mirror
                        && ctx.peak.load(Ordering::SeqCst) > 0
                        && waited >= EXTRA_CONN_WAIT
                    {
                        return Err(Fail::Limit(
                            DownloadError::Network(
                                Code::Stalled,
                                "sunucu ek bağlantıya yanıt vermedi".into(),
                            ),
                            None,
                        ));
                    }
                }
            }
        };
        let resp = match sent {
            Ok(r) => r,
            Err(e) if src.mirror => return Err(mirror_trouble(ctx, si, why(e))),
            Err(e) => return Err(Fail::Error(e, None)),
        };
        let status = resp.status();
        let starts_right = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split('-').next())
            .and_then(|v| v.parse::<u64>().ok())
            == Some(asg.start);
        if src.mirror {
            // Ayna reddederse, sayfa veya başka dosya gönderirse hemen bırakılır.
            let why = if status == StatusCode::OK {
                Some("parça yerine tüm dosyayı gönderdi (dosya değişmiş olabilir)".to_string())
            } else if status != StatusCode::PARTIAL_CONTENT {
                Some(format!("HTTP {}", status.as_u16()))
            } else if is_html(&resp) {
                Some("web sayfası gönderdi".into())
            } else if !starts_right {
                Some("yanlış aralık gönderdi".into())
            } else {
                None
            };
            if let Some(why) = why {
                ctx.drop_mirror(si, why);
                return Err(Fail::Reopen);
            }
        } else {
            if status == StatusCode::OK {
                // If-Range uyuşmadı veya sunucu aralığı yok saydı: dosya değişmiş olabilir.
                return Err(DownloadError::Changed.into());
            }
            if matches!(status.as_u16(), 429 | 503) {
                let wait = retry_after(&resp);
                // Ret, diğer bağlantılar daha veri almadan da gelebilir (hepsi aynı anda açılır;
                // Hetzner 2 bağlantıdan fazlasına ilk bayttan önce 429 verir). İşçi son işçi
                // değilse çekilir; sonuncusu Retry-After'a uyarak yeniden dener.
                return Err(Fail::Limit(
                    DownloadError::RateLimited {
                        status: status.as_u16(),
                        wait,
                    },
                    wait,
                ));
            }
            if matches!(status.as_u16(), 401 | 403 | 404 | 410) {
                return Err(Fail::Refused(DownloadError::Status(status.as_u16())));
            }
            if status != StatusCode::PARTIAL_CONTENT {
                return Err(DownloadError::Status(status.as_u16()).into());
            }
            if !starts_right {
                return Err(DownloadError::BadRange.into());
            }
            ctx.report.lock().unwrap().unconfirmed = false;
        }
        resp
    };
    let _live = (!src.mirror).then(|| Live::new(ctx));

    let requested = Instant::now();
    let mut first_byte: Option<(Instant, u64)> = None;
    let mut got = 0u64;
    let mut longest_gap = Duration::ZERO;
    let mut last = Instant::now();
    let mut last_slow_check = Instant::now();
    let mut last_rate: Option<Instant> = None;
    let mut stream = resp.bytes_stream();
    loop {
        let item = match tokio::time::timeout(STREAM_POLL, stream.next()).await {
            Ok(i) => i,
            Err(_) => {
                if ctx.cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused.into());
                }
                if ctx.over_cap() {
                    return Err(Fail::Shed);
                }
                let quiet = last.elapsed();
                let others_moving = ctx
                    .now_ms()
                    .saturating_sub(ctx.last_any_ms.load(Ordering::Relaxed))
                    < TICK.as_millis() as u64;
                if !src.mirror
                    && got == 0
                    && others_moving
                    && requested.elapsed() >= EXTRA_CONN_WAIT
                {
                    // Başlık geldi, veri gelmiyor ama diğerleri alıyor: sunucu sınırı.
                    return Err(Fail::Limit(
                        DownloadError::Network(Code::Stalled, "bağlantı takıldı".into()),
                        None,
                    ));
                }
                let stalled = if got == 0 {
                    requested.elapsed() >= FIRST_BYTE_LIMIT
                } else if others_moving {
                    // Sona yakın susan bağlantının işi boştaki bağlantılara geçer (C07).
                    quiet >= QUIET_LIMIT.max(longest_gap * 2)
                } else {
                    quiet
                        >= (longest_gap * 4)
                            .max(QUIET_LIMIT)
                            .min(Duration::from_secs(60))
                };
                if !stalled {
                    continue;
                }
                if src.mirror {
                    return Err(mirror_trouble(ctx, si, "bağlantı takıldı".into()));
                }
                if got > 0 {
                    // Veri almış bağlantı sustu: işi hemen yeni bağlantıyla sürer (C07).
                    ctx.retried.fetch_add(1, Ordering::Relaxed);
                    return Err(Fail::Reopen);
                }
                return Err(Fail::Error(
                    DownloadError::Network(Code::Stalled, "bağlantı takıldı".into()),
                    Some(Duration::ZERO),
                ));
            }
        };
        let Some(chunk) = item else {
            // Sunucu beklenenden az gönderdi.
            ctx.planner.lock().unwrap().short(*seg);
            if src.mirror {
                return Err(mirror_trouble(ctx, si, "erken bitti".into()));
            }
            return Ok(());
        };
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) if src.mirror => return Err(mirror_trouble(ctx, si, explain(&e))),
            Err(e) => {
                let err = DownloadError::from(e);
                // Veri aldıktan sonra kopan bağlantı ilerleme sağladı: beklemeden yeniden açılır.
                if got > 0 && is_transient(&err) {
                    ctx.retried.fetch_add(1, Ordering::Relaxed);
                    return Err(Fail::Reopen);
                }
                return Err(Fail::Error(err, None));
            }
        };
        if got > 0 {
            longest_gap = longest_gap.max(last.elapsed());
        }
        // Sınır varsa parça dilim dilim, her dilim jetonunu bekledikten sonra sayılır.
        let mut stopped = false;
        let mut left = chunk.as_ref();
        while !left.is_empty() {
            let (piece, rest) = left.split_at(left.len().min(pace_step(ctx.limiter.as_deref())));
            left = rest;
            // Duraklatılsa da dilim ağdan gelmiş ve kotaya sayılmıştır: önce yazılır. Yazılmazsa
            // sürdürünce yeniden indirilip kotaya iki kez sayılıyordu.
            let mut paused = false;
            if let Some(ref lim) = ctx.limiter {
                let wait = lim.reserve(piece.len());
                paused = !wait.is_zero()
                    && or_cancel(&ctx.cancel, tokio::time::sleep(wait))
                        .await
                        .is_none();
            }
            ctx.received
                .fetch_add(piece.len() as u64, Ordering::Relaxed);
            got += piece.len() as u64;
            let mut piece = piece;
            let done = loop {
                let acc = ctx.planner.lock().unwrap().accept(*seg, piece.len() as u64);
                if acc.len > 0 {
                    ctx.part
                        .write_at(&piece[..acc.len as usize], acc.offset)
                        .map_err(|e| Fail::Error(e.into(), None))?;
                    src.bytes.fetch_add(acc.len, Ordering::Relaxed);
                }
                if !acc.stop {
                    break false;
                }
                let Some(end) = open_to else { break true };
                let Some(more) = carry_on(ctx, acc.offset + acc.len, end).await else {
                    break true;
                };
                ctx.rates.lock().unwrap().remove(seg);
                *seg = more.seg;
                piece = &piece[acc.len as usize..];
                if piece.is_empty() {
                    break false;
                }
            };
            if done {
                stopped = true;
                // Kesimden sonrası da ağdan geldi: kotaya ve sınıra sayılır, beklenmez.
                if let (Some(lim), false) = (&ctx.limiter, left.is_empty()) {
                    lim.reserve(left.len());
                }
                break;
            }
            if paused {
                return Err(DownloadError::Paused.into());
            }
        }
        // Disk yazması susma sayılmaz: zaman yazmadan sonra alınır.
        last = Instant::now();
        ctx.last_any_ms.store(ctx.now_ms(), Ordering::Relaxed);
        // Hız ilk bayttan itibaren ve en az RATE_WINDOW sonra bildirilir; ilk yanıt gecikmesi
        // hızı düşük gösterip gereksiz bölmeye yol açmasın.
        let (t0, base) = *first_byte.get_or_insert((Instant::now(), got));
        let span = t0.elapsed();
        let own = (got - base) as f64 / span.as_secs_f64().max(1e-3);
        // Ortak hız tablosu en çok RATE_PUBLISH'te bir güncellenir: her parçada kilit almak
        // hızlı bağlantıda 16 işçiyi aynı kilitte sıraya sokuyordu.
        if span >= RATE_WINDOW && last_rate.is_none_or(|t: Instant| t.elapsed() >= RATE_PUBLISH) {
            last_rate = Some(Instant::now());
            ctx.rates.lock().unwrap().insert(*seg, own);
        }
        if stopped {
            ctx.rates.lock().unwrap().remove(seg);
            src.fails.store(0, Ordering::Relaxed);
            if span >= RATE_WINDOW {
                let mut r = ctx.recent.lock().unwrap();
                r.push_back((Instant::now(), own));
                while r.len() > 16 {
                    r.pop_front();
                }
            }
            return Ok(());
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Paused.into());
        }
        if ctx.over_cap() {
            return Err(Fail::Shed);
        }
        // Diğerlerinden çok yavaş bağlantı bırakılıp yeniden açılır (C07).
        if span >= SLOW_MIN_AGE && last_slow_check.elapsed() >= Duration::from_secs(1) {
            last_slow_check = Instant::now();
            if is_far_slower(ctx, *seg, own) {
                return Err(Fail::Reopen);
            }
        }
    }
}

fn is_far_slower(ctx: &Ctx, seg: SegId, own: f64) -> bool {
    let mut others: Vec<f64> = ctx
        .rates
        .lock()
        .unwrap()
        .iter()
        .filter(|(id, _)| **id != seg)
        .map(|(_, r)| *r)
        .collect();
    others.extend(
        ctx.recent
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _)| t.elapsed() < Duration::from_secs(10))
            .map(|(_, r)| *r),
    );
    if others.len() < 2 {
        return false;
    }
    others.sort_by(f64::total_cmp);
    let median = others[others.len() / 2];
    let remaining = ctx.planner.lock().unwrap().remaining(seg).unwrap_or(0);
    // Birkaç saniyede bitecek iş için yeniden bağlanmaya değmez.
    if own * SLOW_FACTOR >= median || (remaining as f64) < own.max(1.0) * 2.0 {
        return false;
    }
    ctx.reopens.fetch_add(1, Ordering::SeqCst) < ctx.max_reopens
}

/// Tek akış susarsa ne kadar beklenir. Boyutu bilinen dosya baştan yeniden istenebilir, kısa
/// beklenir; boyutu bilinmeyen (canlı yayın, o an üretilen dosya) uzun susabilir.
const SINGLE_QUIET: Duration = Duration::from_secs(30);
const SINGLE_QUIET_UNSIZED: Duration = Duration::from_secs(60);
/// Takılan ya da kopan tek akış en çok bu kadar kez baştan istenir.
const SINGLE_RETRIES: usize = 2;

/// Aralık desteklemeyen veya boyutu bilinmeyen sunucular: tek akış, baştan sona. Boyutu bilinen
/// dosyada geçici hata indirmeyi düşürmez: sunucu kaldığı yerden veremediği için baştan istenir.
async fn single_stream(
    http: &Http,
    probe: &mut Probe,
    headers: &[(String, String)],
    part: &PartFile,
    received: &AtomicU64,
    flags: (
        &AtomicBool,
        &AtomicBool,
        Option<&crate::manager::throttle::TokenBucket>,
    ),
    report: &impl Fn(Progress),
) -> Result<u64, DownloadError> {
    let mut tries = 0;
    loop {
        match single_stream_once(http, probe, headers, part, received, flags, report).await {
            Err(e) if probe.size.is_some() && tries < SINGLE_RETRIES && is_transient(&e) => {
                sleep_or_cancel(BACKOFF[tries], flags.0).await;
                if flags.0.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused);
                }
                tries += 1;
            }
            r => return r,
        }
    }
}

async fn single_stream_once(
    http: &Http,
    probe: &mut Probe,
    headers: &[(String, String)],
    part: &PartFile,
    received: &AtomicU64,
    // Duraklatma, "durdur ve sakla" bayrakları ve canlı hız sınırlayıcı.
    (cancel, keep, limiter): (
        &AtomicBool,
        &AtomicBool,
        Option<&crate::manager::throttle::TokenBucket>,
    ),
    report: &impl Fn(Progress),
) -> Result<u64, DownloadError> {
    let resp = match probe.full_body.take() {
        Some(r) => r,
        None => {
            let send = http.req(probe.url.clone()).headers(headers).send();
            match or_cancel(cancel, tokio::time::timeout(FIRST_BYTE_LIMIT, send)).await {
                None => return Err(DownloadError::Paused),
                Some(r) => r.map_err(|_| {
                    DownloadError::Network(Code::Stalled, "sunucu yanıt vermedi".into())
                })??,
            }
        }
    };
    if !resp.status().is_success() {
        return Err(DownloadError::Status(resp.status().as_u16()));
    }
    part.set_len(0)?;
    let mut offset = 0u64;
    let mut speed = SpeedWindow::new(0);
    let mut unpack = Unpack::new(packing(&resp).filter(|_| probe.packed));
    let broken = |e: std::io::Error| {
        DownloadError::Network(
            Code::ConnReset,
            format!("sıkıştırılmış yanıt açılamadı: {e}"),
        )
    };
    let mut stream = resp.bytes_stream();
    let quiet = if probe.size.is_some() {
        SINGLE_QUIET
    } else {
        SINGLE_QUIET_UNSIZED
    };
    loop {
        let next = tokio::time::timeout(quiet, stream.next());
        // "Durdur ve sakla": gelen kısım dosya olur (hiç veri yoksa yalnızca duraklar).
        let kept = |offset: u64| keep.load(Ordering::Relaxed) && offset > 0;
        let Some(item) = or_cancel(cancel, next).await else {
            if kept(offset) {
                return Ok(offset);
            }
            return Err(DownloadError::Paused);
        };
        let Some(chunk) =
            item.map_err(|_| DownloadError::Network(Code::Stalled, "bağlantı takıldı".into()))?
        else {
            break;
        };
        let chunk = chunk?;
        // Sınır varsa parça dilim dilim, her dilim jetonunu bekledikten sonra yazılır.
        for piece in chunk.chunks(pace_step(limiter)) {
            // Duraklatılsa da ağdan gelen ve kotaya sayılan dilim önce yazılır.
            let paused = match limiter {
                Some(lim) => {
                    let wait = lim.reserve(piece.len());
                    !wait.is_zero() && or_cancel(cancel, tokio::time::sleep(wait)).await.is_none()
                }
                None => false,
            };
            let data = unpack.feed(piece).map_err(broken)?;
            part.write_at(&data, offset)?;
            offset += data.len() as u64;
            received.fetch_add(piece.len() as u64, Ordering::Relaxed);
            let bps = speed.update(offset);
            report(Progress {
                downloaded: offset,
                total: probe.size,
                bytes_per_sec: bps,
                connections: 1,
                name: None,
                detail: Some(LiveDetail {
                    items: None,
                    stage: None,
                    resumable: false,
                    protocol: probe.protocol.clone(),
                    done_ranges: vec![(0, offset)],
                    conns: vec![LiveConn {
                        id: 0,
                        start: 0,
                        pos: offset,
                        end: probe.size.unwrap_or(offset),
                        bps,
                    }],
                }),
            });
            if paused {
                if kept(offset) {
                    return Ok(offset);
                }
                return Err(DownloadError::Paused);
            }
        }
        if cancel.load(Ordering::Relaxed) {
            if kept(offset) {
                return Ok(offset);
            }
            return Err(DownloadError::Paused);
        }
    }
    let rest = unpack.finish().map_err(broken)?;
    part.write_at(&rest, offset)?;
    offset += rest.len() as u64;
    if let Some(size) = probe.size
        && offset != size
    {
        return Err(DownloadError::Network(
            Code::ConnReset,
            format!("{offset} / {size} bayt alındı"),
        ));
    }
    Ok(offset)
}

#[cfg(test)]
mod single_use_tests {
    use super::may_be_single_use;

    #[test]
    fn only_addresses_with_a_secret_look_single_use() {
        let one = |u: &str| may_be_single_use(&reqwest::Url::parse(u).unwrap());
        for u in [
            "https://a.example/get.php?id=5&token=abc",
            "https://a.example/f.zip?X-Amz-Signature=00&X-Amz-Expires=60",
            "https://a.example/d/9f8a7c6b5d4e3f2a1b0c/f.zip",
            "https://a.example/dl?f=Zk3Jq81LmPz0aQ7x",
        ] {
            assert!(one(u), "{u}");
        }
        for u in [
            "https://a.example/pub/linux-6.12.4.tar.xz",
            "https://a.example/ubuntu-24.04.1-desktop-amd64.iso",
            "https://a.example/files/annual-report-final-2026/f.pdf?lang=tr&page=2",
            "https://a.example/2026/12/25/video.mp4",
        ] {
            assert!(!one(u), "{u}");
        }
    }
}
