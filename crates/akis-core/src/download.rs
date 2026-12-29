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
use crate::net::{Finished, IdlePolicy, Network, Spare};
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
/// Kuyruk en az bu kadar susunca ikinci kez istenir.
const HEDGE_QUIET: Duration = Duration::from_millis(200);
/// Payını bitirmiş bağlantının susan kuyruk için bakma aralığı.
const HEDGE_POLL: Duration = Duration::from_millis(30);
/// Akış okunurken bu aralıkla uyanılır (susma ve yavaşlık denetimi).
const TICK: Duration = Duration::from_millis(500);
/// Yoklama dosyanın bu kadar başını ister; yanıt indirmenin ilk parçası olur. Bundan küçük
/// dosyalar tek istekte iner.
const PROBE_HEAD: u64 = 2 << 20;
/// Yeni ve otomatik indirmelerde ilk yanıt küçük bir arşivi de kapsasın.
const AUTO_HEAD: u64 = 4 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstRange {
    Bounded(u64),
    /// Tek bağlantı yeterliyse ilk yanıt kesilmeden dosyanın sonuna kadar akar.
    Adaptive,
    /// İkinci isteği reddedebilecek bağlantılar için mevcut uyumluluk yolu.
    SingleUse,
}

impl FirstRange {
    fn head_limit(self) -> u64 {
        match self {
            Self::Bounded(n) => n,
            Self::Adaptive => AUTO_HEAD,
            Self::SingleUse => PROBE_HEAD,
        }
    }
}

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
/// İlk yanıt yazılırken TCP'nin ilk hızlanma evresini ölçümün dışında bırak.
const STARTUP_WARMUP: Duration = Duration::from_millis(75);
/// Bağlantılar iki katına çıkınca hız en az bu kadar arttıysa sayıyla birlikte artıyordur.
const EARLY_SCALE: f64 = 1.6;
/// Yeni bağlantılar bu sürede veri almazsa (bölünecek iş kalmadı) deneme bırakılır.
const AUTO_WAIT: Duration = Duration::from_secs(5);
/// Tam bağlantı sayısında toplam hız dayanağın bu oranının altına düşerse (sunucu çok
/// bağlantıyı cezalandırıyor) bağlantılar azaltılır.
const RAMP_WORSE: f64 = 0.5;
/// Tek akışın hızı az önceki iyi hızın bu oranının altına inerse çökmüş sayılır.
const FLOW_COLLAPSED: f64 = 0.35;
/// Hepsi bodur kalan bağlantıların yanına en az bu kadar taze bağlantı açılır ([`refresh`]).
const REFRESH: usize = 3;
/// Taze olanlarla birlikte varılacak sayı. Ağır yolda (zlib.net, tek akış 217 KB/sn) her bağlantı aynı
/// ağır hızla büyür: 1,5 MB 4 bağlantıyla 5,2 sn, 8 bağlantıyla 2,8 sn.
const REFRESH_TOTAL: usize = DEFAULT_CONNECTIONS;
/// Bağlantılar açıldıktan sonra bodurluk bu süre boyunca gözlenir.
const REFRESH_WATCH: Duration = Duration::from_millis(2500);
/// Hiç tanınmayan uzak sunucuda küçük dosyanın paylaştırılacağı en çok bağlantı.
pub const FAN_UNKNOWN: usize = 4;
/// Yavaş başlangıcı paylaşılacak en büyük dosya. Asıl sınır hattın hızı × gidiş dönüştür
/// ([`Fan::shares`]); bu, çok hızlı hatta da ilk yanıtın sınırını aşmamak için.
const FAN_SMALL: u64 = FAN_LARGE;
/// Bundan büyük dosya uzak sunucudan baştan hazır bağlantılarla iner: tek akışın hızını orada
/// hat değil gidiş dönüş ve paket kaybı sınırlar.
const FAN_LARGE: u64 = 16 << 20;
/// Paylaşılacak dosya, bir gidiş dönüşte hatta sığanın en çok bu kadar katı. Yavaş başlangıçta
/// yoldaki veri en çok dosyanın yarısıdır: üç katına dek taşan kısım kuyruğa sığar. Ölçülen
/// (1 kat / 3 kat / sınırsız, ortanca sn): sqlite.org 1,84/1,63/–, gawk (Avustralya)
/// 3,75/3,41/3,37, haproxy.org 1,00/1,03/1,31.
const FAN_LINES: f64 = 3.0;
/// TCP + TLS (en az iki gidiş dönüş) bundan kısaysa paylaşmak, kazandırdığından fazlasını
/// kayıpla geri verebilir.
const FAN_CONNECT: Duration = Duration::from_millis(120);
/// TCP'nin ilk turda gönderdiği veri (RFC 6928: 10 parça).
const FIRST_WINDOW: u64 = 14_000;
/// Sondaki susan parça en çok bu kadarsa boştaki bağlantıdan ikinci kez istenir.
const HEDGE_MAX: u64 = 512 << 10;
/// Boştaki bağlantı ikinci kez istediği parçayı en çok bu kadar bekler.
const HEDGE_LIMIT: Duration = Duration::from_millis(2500);
/// Yeniden kullanılan bağlantının ilk kurulumu bundan uzun sürdüyse sunucu uzaktır.
const FAN_SETUP: Duration = Duration::from_millis(240);

/// Bu kadar boş kalan bağlantı yeniden yavaş başlar: gönderici, gidiş dönüşten en az 200 ms uzun
/// susunca (Linux'ta en kısa RTO payı) penceresini küçültür.
const IDLE_WINDOW: Duration = Duration::from_millis(200);
/// Linux'un en kısa RTO payı (200 ms) ve ölçüm payı.
const RTO_MARGIN: Duration = Duration::from_millis(220);

/// `carried` bayt taşımış bağlantının, son verisinden `idle` sonra ilk turda gönderebileceği veri.
/// Yavaş başlangıçta pencere taşınan veri kadardır; susan gönderici onu her RTO'da yarıya indirir
/// (RFC 2861). zlib.net'te 380 KB taşımış bağlantı 0,15 / 0,3 / 0,6 / 1,0 / 1,5 sn boşluktan sonra
/// ilk turda 383 / 191 / 191 / 95 / 47 KB verdi.
fn cooled(carried: u64, idle: Duration, rtt: Duration) -> u64 {
    let halvings = idle.as_micros() / (rtt + RTO_MARGIN).as_micros();
    (carried >> halvings.min(63)).max(FIRST_WINDOW)
}

/// Sonraki indirmeye kalan kurulum süresi: açık bağlantının kısa yanıtı `known`'ı küçültmez, bir
/// kerelik gecikme de onu büyütmez.
fn cold_setup(known: Duration, answered: Duration) -> Duration {
    if answered < known * 3 / 5 {
        known
    } else {
        known.min(answered)
    }
}

/// Paylaşılan dosyada ötekiler ilk bağlantıdan bu kadar tur önce bitsin. İlk yanıt dosyanın
/// tamamını taşır: payı bitince sunucu gereksiz veriyi yollamayı sürdürür, o sırada ötekilerin
/// son paketleri yoldaysa hat taşar ve onlar düşer. sqlite.org, 2,8 MB, 4 bağlantı (n=8, ortanca):
/// birlikte biterse 1,68, 0,4 tur önce 1,17, 0,8 tur önce 1,22, tek bağlantı 1,37 sn.
/// Hattı dolduramayacak küçük dosyada oranla azalır: orada taşma yoktur, ötekilerin az veri
/// taşıması ise sonraki dosyaya soğuk bağlantı bırakır (Debian, 57 KB: ikincisi 0,18 yerine 0,21).
const FAN_EARLY: f64 = 0.4;
/// Fazladan bağlantı bundan az tur kazandırıyorsa açılmaz: veri çok parçaya bölününce hepsi soğuk
/// kalır ve sonraki dosya yavaşlar.
const FAN_NEAR: f64 = 0.2;
/// Paylaşmak en az bu kadar tur kazandırmalı.
const FAN_GAIN: f64 = 0.3;
/// Isınmış bağlantılarda maliyet yalnız isteğin kendisidir; paylaşmak, içlerinden biri önceki
/// dosyada kayıp görüp yavaş büyüyorsa da korur.
const FAN_GAIN_OPEN: f64 = 0.1;

/// Yavaş başlangıçta her bağlantı her gidiş dönüşte ikiye katlanır: `size` bayt `n` bağlantıyla
/// kaç turda iner? İlk bağlantı `lead` tur öndedir (ötekiler boyut öğrenilince istenir). En iyiye
/// yakın en küçük `n` ve ilk bağlantının payı; kazandırmıyorsa `None`. `window`: ilk bağlantının
/// ve ötekilerin her birinin ilk turda gönderebildiği. `line`: bir gidiş dönüşte hatta sığan.
/// Isınmış bağlantıların (`window` ilk pencereden büyük) kurulum maliyeti yoktur: hepsi kullanılır.
fn fan_plan(
    size: u64,
    max: usize,
    lead: u32,
    window: (u64, u64),
    line: f64,
) -> Option<(usize, f64)> {
    if size == 0 || window.0 == 0 || window.1 == 0 {
        return None;
    }
    let size = size as f64;
    let first = window.0 as f64;
    let early = FAN_EARLY * (size / line.max(1.0)).min(1.0);
    let delay = f64::from(lead) + early;
    let solo = (1.0 + size / first).log2();
    if solo <= delay {
        return None;
    }
    // k turunda w0(2^k − 1) + (n−1)w1(2^(k−delay) − 1) bayt gelir.
    // Yardımcılar başlamadan biten işleri yukarıda eledik. Böylece her n
    // için 30 ikili arama adımı yerine k doğrudan hesaplanabilir.
    let discount = (-delay).exp2();
    let rounds = |n: usize| {
        let others = (n - 1) as f64 * window.1 as f64;
        ((size + first + others) / (first + others * discount)).log2()
    };
    let max = max.min(MAX_CONNECTIONS);
    if max < 2 {
        return None;
    }
    let best = rounds(max);
    let (n, gain) = if window.1 > FIRST_WINDOW {
        (max, FAN_GAIN_OPEN)
    } else {
        ((2..=max).find(|&n| rounds(n) <= best + FAN_NEAR)?, FAN_GAIN)
    };
    let k = rounds(n);
    (k + gain <= solo).then(|| (n, ((k.exp2() - 1.0) * first / size).min(1.0)))
}

/// Uzak sunucuda ilk yanıt beklenirken kurulan boş bağlantılar (yalnızca TCP + TLS). İstek
/// ancak boyut, aralık desteği ve sürüm bilgisi öğrenilince gider; gerekmezse kapanırlar.
struct Fan {
    network: Network,
    trusted: Vec<String>,
    extra: usize,
    /// İlk bağlantının kurulumu uzun sürdü.
    far: Option<Arc<tokio::sync::Notify>>,
    resolved: Option<Arc<tokio::sync::Notify>>,
    connect_us: Option<Arc<AtomicU64>>,
    /// Bağlantı az önce başka bir indirmeyi taşıdı.
    reused: Option<Reused>,
    /// Bağlantı tıklamadan önce kuruldu ([`Network::warm`]), üzerinden istek geçmedi: ilk yanıt tek
    /// gidiş dönüştür, sonradan kurulanlar iki tur geriden gelir.
    warm: bool,
    /// Dizi ([`DownloadOptions::series`]): dosya bölünmez, hazır bağlantılar yalnız sigortadır.
    whole: bool,
    /// Önceki indirmeyi paylaşan, boşta bekleyen bağlantılar.
    mates: Mutex<Vec<Finished>>,
    open: Mutex<Option<(url::Origin, Vec<SpareTask>)>>,
}

/// Önceki indirmeden devralınan bağlantı.
#[derive(Clone, Copy)]
struct Reused {
    /// İlk kurulduğundaki yanıt süresi.
    cold: Duration,
    /// İki indirme arasında boş kaldığı süre.
    idle: Duration,
    /// Taşıdığı veri.
    carried: u64,
    /// Yanında bekleyen, önceki dosyayı paylaşmış bağlantı sayısı.
    mates: usize,
    /// O bağlantıların her birinin en az taşıdığı veri ve en uzun boş kalma süresi.
    shared: (u64, Duration),
}

impl Reused {
    /// Yanıt ilk kuruluştakinden belirgin kısa: bağlantı hâlâ açık. Sunucu kapattıysa süre yine
    /// uzundur ve bağlantı yenidir.
    fn open(&self, answered: Duration) -> bool {
        answered < self.cold * 3 / 5
    }

    /// Açık ve penceresi hâlâ büyük. Boş kalan göndericinin penceresi kapanır (RFC 5681, 4.1).
    fn hot(&self, answered: Duration) -> bool {
        self.open(answered) && self.idle < IDLE_WINDOW
    }
}

type SpareTask = tokio::task::JoinHandle<Option<Spare>>;

impl Fan {
    fn capacity(opts: &DownloadOptions) -> usize {
        opts.fan.min(opts.connections).saturating_sub(1)
    }

    /// Bir önceki dosyanın sıcak bağlantıları sıradaki istek için hazırsa
    /// onlarla yarışan yeni TLS kurulumlarını başlatma. Tek bir yardımcı
    /// veya son birkaç baytı taşıyan bir istemci bunun için yeterli değil.
    fn fresh_count(&self, ready: usize) -> usize {
        if ready >= 2
            && self.reused.is_some_and(|r| {
                r.idle < IDLE_WINDOW && r.shared.1 < IDLE_WINDOW && r.shared.0 >= 2 * FIRST_WINDOW
            })
        {
            return 0;
        }
        self.extra.saturating_sub(ready)
    }

    fn open(&self, url: &reqwest::Url) {
        let mut open = self.open.lock().unwrap();
        if open.as_ref().is_some_and(|(o, _)| *o == url.origin()) {
            return;
        }
        // Yalnız kök adres: istemciye dosyanın yolu ya da sorgusu verilmez.
        let mut root = url.clone();
        root.set_path("/");
        root.set_query(None);
        root.set_fragment(None);
        let mates = std::mem::take(&mut *self.mates.lock().unwrap());
        debug_assert!(mates.len() <= self.extra);
        let fresh = self.fresh_count(mates.len());
        // Isınmış olanlar önde: küçük dosyayı yalnız onlar paylaşır.
        let mut tasks: Vec<SpareTask> = mates
            .into_iter()
            .map(|m| {
                let (client, stash) = (m.client, m.stash.unwrap_or_default());
                tokio::spawn(async move { Some(Spare { client, stash }) })
            })
            .collect();
        tasks.extend((0..fresh).map(|_| {
            let (network, trusted, root) =
                (self.network.clone(), self.trusted.clone(), root.clone());
            tokio::spawn(async move { network.spare_client(root, &trusted).await })
        }));
        if let Some((_, old)) = open.replace((url.origin(), tasks)) {
            old.iter().for_each(|t| t.abort());
        }
    }

    /// Ölçülen gidiş dönüş paylaşmaya değecek kadar uzun mu.
    fn worthwhile(&self) -> bool {
        self.connect_us
            .as_ref()
            .is_none_or(|us| Duration::from_micros(us.load(Ordering::Acquire)) >= FAN_CONNECT)
    }

    /// `size` baytın süresini yavaş başlangıç mı belirler? Dosya bir gidiş dönüşte hattan
    /// geçebilecek verinin (hız × gidiş dönüş) [`FAN_LINES`] katından büyükse bağlantılar son
    /// turda birlikte hattı taşırır; kayıp, kazanılan turdan pahalıdır.
    fn shares(&self, size: u64, url: &reqwest::Url, answered: Duration) -> bool {
        if self.whole
            || self.reused.is_some_and(|r| r.hot(answered)) && self.windows(answered).1 > 1
        {
            return false;
        }
        size <= FAN_SMALL && size as f64 <= FAN_LINES * self.line(url, answered)
    }

    /// Bir gidiş dönüşte hatta sığan veri (hız × gidiş dönüş).
    fn line(&self, url: &reqwest::Url, answered: Duration) -> f64 {
        // İlk yanıt en az TCP, TLS ve istek turlarını, bağlantı ise TCP ve TLS turlarını sayar;
        // ad çözümleme ya da sunucunun düşünme payı gidiş dönüşü olduğundan uzun gösteremesin.
        let turns = if url.scheme() == "https" { 2 } else { 1 };
        let first = if self.ready(answered) { 1 } else { turns + 1 };
        let rtt = match self
            .connect_us
            .as_ref()
            .map(|us| us.load(Ordering::Acquire))
        {
            Some(us) if us > 0 => (Duration::from_micros(us) / turns).min(answered / first),
            None => answered / first,
            _ => answered / 4,
        };
        self.network.line_speed() * rtt.as_secs_f64()
    }

    /// İlk istek hazır bir bağlantıdan gitti: yanıtı tek gidiş dönüştür.
    fn ready(&self, answered: Duration) -> bool {
        self.warm || self.reused.is_some_and(|r| r.open(answered))
    }

    /// Kaç bağlantı kullanılabilir, ötekiler ilkinden kaç tur geriden gelir; ilkinin ve ötekilerin
    /// ilk turda gönderebileceği veri. Önceki dosyayı paylaşanlar hâlâ ılıksa yalnız onlar kullanılır.
    fn windows(&self, answered: Duration) -> (usize, u32, (u64, u64)) {
        if let Some(r) = (self.reused).filter(|r| r.mates > 0 && r.open(answered)) {
            // İstek sunucuya, son veri istemciye yarımşar turda varır; ötekiler ilk yanıtı da bekler.
            let first = cooled(r.carried, r.idle + answered, answered);
            let others = cooled(r.shared.0, r.shared.1 + 2 * answered, answered);
            // Pencere küçülse de bütün yardımcılar açıksa ilk istek
            // yalnız bir tur öndedir. Yeni TLS kurulumu için tur ekleme.
            if others > FIRST_WINDOW || self.fresh_count(r.mates) == 0 {
                return (r.mates.min(self.extra) + 1, 1, (first, others));
            }
        }
        // Tek başına kalan ılık bağlantıya güvenilmez: önceki dosyada kayıp gördüyse penceresi
        // katlanarak değil doğrusal büyür (zlib.net'te ölçüldü: 1,33 yerine 1,72 sn).
        let lead = 1 + u32::from(self.ready(answered));
        (usize::MAX, lead, (FIRST_WINDOW, FIRST_WINDOW))
    }

    /// `url`'in sunucusunda hazır bekleyen (ya da kurulmakta olan) bağlantı sayısı.
    fn waiting(&self, url: &reqwest::Url) -> usize {
        let open = self.open.lock().unwrap();
        (open.as_ref().filter(|(o, _)| *o == url.origin())).map_or(0, |(_, t)| t.len())
    }

    fn take(&self, url: &reqwest::Url) -> Vec<SpareTask> {
        let mut open = self.open.lock().unwrap();
        if open.as_ref().is_some_and(|(o, _)| *o == url.origin()) {
            return open.take().map(|(_, t)| t).unwrap_or_default();
        }
        Vec::new()
    }
}

impl Drop for Fan {
    fn drop(&mut self) {
        if let Some((_, tasks)) = self.open.get_mut().unwrap() {
            tasks.iter().for_each(|t| t.abort());
        }
    }
}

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
    /// Çağıran, sonucu bildirmeden önce kaydını bu aygıta tam eşitlemeyle yazar.
    pub(crate) record_device: Option<u64>,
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
    /// Otomatik bağlantı sayısı: bağlantı eklemek hızı artırıyorsa bu sayıya kadar
    /// çıkılır, artırmıyorsa geri dönülür. `None`: sayı sabittir.
    pub auto_max: Option<usize>,
    /// Uzak sunucuda küçük dosyanın yavaş başlangıcını paylaşacak en çok bağlantı (ilk dahil).
    pub fan: usize,
    /// Aynı sunucudan süren ya da bekleyen başka indirme var. Paylaşılan ilk yanıt yarıda
    /// bırakıldığından HTTP/1.1'de en hızlanmış bağlantı kapanır; dizide o bağlantı saklanır.
    pub series: bool,
    /// Önceki otomatik ölçümde bu sunucuda yarar sağlayan bağlantı sayısı.
    pub best_connections: Option<usize>,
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
    /// Kuruluysa dosya, tarayıcı indirmeyi onaylayana kadar asıl adını almaz.
    pub hold: Option<Arc<crate::manager::hold::Hold>>,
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
    /// Şu ana kadar gelen bayt (canlı sayaç) ve dosyanın boyu; ilk yanıt gelince dolar.
    #[serde(skip)]
    pub live: Option<(Arc<AtomicU64>, Option<u64>)>,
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
    /// Küçük dosyayı paylaşan ek istek reddedildi ve ilk yanıt bu arada bırakılmıştı.
    #[serde(skip)]
    pub fan_refused: bool,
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
            record_device: None,
            plan: PlanConfig::default(),
            trusted_certs: Vec::new(),
            mirrors: Vec::new(),
            ignore_mtime: false,
            mark_origin: true,
            server_time: false,
            ramp: false,
            ramp_jump: false,
            auto_max: None,
            fan: FAN_UNKNOWN,
            series: false,
            best_connections: None,
            keep: Arc::default(),
            ftp_active: false,
            report: Arc::default(),
            limiter: None,
            http3: false,
            hold: None,
            max_server_wait: MAX_SERVER_WAIT,
        }
    }

    /// Uzak HTTP/2 sunucusunda dört açık akış çoğu zaman hattı doldurur.
    /// Varsayılan sekize doğrudan çıkmak yerine önce bu hızı ölç.
    fn connection_plan(&self, protocol: &str, ttfb: Duration) -> (usize, Option<usize>) {
        let max = if self.allow_more_connections {
            MAX_CONNECTIONS_UNLOCKED
        } else {
            MAX_CONNECTIONS
        };
        let mut start = self.connections.clamp(1, max);
        if start == DEFAULT_CONNECTIONS
            && self.auto_max.is_some_and(|n| n >= start)
            && self.best_connections.is_none_or(|n| n < start)
            && protocol == "HTTP/2"
            && ttfb >= RAMP_FAR
            && self.mirrors.is_empty()
            && !self.plan.sequential
        {
            start = RAMP_START;
        }
        (
            start,
            self.auto_max.map(|n| n.min(max)).filter(|n| *n > start),
        )
    }

    /// Kısa bir HTTP/2 aktarımında kalan birkaç MiB için yeni TCP/TLS
    /// oturumları açmak yerine ilk bağlantıda iki akış kullan.
    fn initial_streams(&self, conns: usize, size: u64, cached_h2: bool) -> usize {
        if cached_h2
            && size <= 4 * AUTO_HEAD
            && self.connections == DEFAULT_CONNECTIONS
            && self.auto_max.is_some()
            && self.best_connections.is_none()
        {
            conns.min(2)
        } else {
            conns
        }
    }
}

/// İndirmenin istemcisi: TCP (HTTP/2, 1.1) ve kurulduysa dosyanın sunucusuna HTTP/3 (#1).
/// Bütün istekler [`Http::req`] ile kurulur: yönlendirmeler orada izlenir, sunucuların verdiği
/// çerezler indirme boyunca ortaktır.
#[derive(Clone)]
pub(crate) struct Http {
    tcp: reqwest::Client,
    first_timeout: Option<Arc<AtomicBool>>,
    // Bir kez, aynı küçük HTTP/1.1 kaynağının ilk yanıt başlıkları için.
    idle_watch: Option<Arc<IdleWatch>>,
    small_http1: bool,
    fan: Option<Arc<Fan>>,
    /// İlk bağlantının yedeğinin yeri ([`Network::reserve`]).
    stash: Option<crate::net::Stashed>,
    h3: Option<crate::manager::http3::H3>,
    jar: Arc<crate::cookies::Jar>,
    login: Arc<crate::auth::Known>,
    allow_insecure_http: bool,
}

struct IdleWatch {
    armed: AtomicBool,
    limit: Duration,
}

impl Http {
    fn new(opts: &DownloadOptions) -> Result<Self, DownloadError> {
        let tcp = opts
            .network
            .client_stepwise(&opts.trusted_certs)
            .map_err(net_error)?;
        Ok(Self::from_tcp(opts, tcp))
    }

    fn from_tcp(opts: &DownloadOptions, tcp: reqwest::Client) -> Self {
        Self {
            tcp,
            first_timeout: None,
            idle_watch: None,
            small_http1: false,
            fan: None,
            stash: None,
            h3: None,
            jar: Arc::default(),
            login: Arc::default(),
            allow_insecure_http: opts.allow_insecure_http,
        }
    }

    /// Önizleme tam adrese aittir. Başarılı bir indirmeden kalansa
    /// yalnızca aynı kökendeki sıradaki anonim isteğe devredilebilir.
    /// Her iki durumda da yeni bir çerez deposu ve giriş durumu kurulur.
    fn start(
        opts: &DownloadOptions,
        url: &reqwest::Url,
        use_inspection: bool,
    ) -> Result<(Self, Option<Duration>), DownloadError> {
        // Üzerinden hiç istek geçmemiş bağlantı ([`Network::warm`]) kimseyi tanıtmaz: tarayıcının
        // gönderdiği başlıklarla da kullanılır.
        let anonymous = Self::anonymous(opts);
        if Self::can_reuse_connection(opts, url) {
            let previous = if use_inspection && anonymous {
                opts.network.take_inspection(url)
            } else {
                None
            };
            let reusable = previous
                .map(|(client, setup, small)| {
                    // Önizleme yalnız başlıkları aldı, sonra kullanıcıyı bekledi: açık olsa da
                    // penceresi küçüktür.
                    let carried = Reused {
                        cold: setup,
                        idle: IDLE_WINDOW,
                        carried: 0,
                        mates: 0,
                        shared: (0, Duration::ZERO),
                    };
                    (
                        client,
                        setup,
                        small,
                        false,
                        Some(carried),
                        false,
                        None,
                        Vec::new(),
                    )
                })
                .or_else(|| {
                    if may_be_single_use(url) || !anonymous && !opts.network.has_warm(url) {
                        None
                    } else {
                        opts.network.take_idle(url).map(|mut t| {
                            // Hız tahminine yalnızca kullanılabilecek bağlantılar girsin.
                            t.mates.truncate(Fan::capacity(opts));
                            // Hiç kullanılmamış bağlantının penceresi kapalıdır.
                            let carried = (!t.unused).then_some(Reused {
                                cold: t.setup,
                                idle: t.idle,
                                carried: t.carried,
                                mates: t.mates.len(),
                                shared: (
                                    t.mates.iter().map(|m| m.carried).min().unwrap_or(0),
                                    (t.mates.iter().map(|m| m.at.elapsed()).max())
                                        .unwrap_or_default(),
                                ),
                            });
                            (
                                t.client,
                                t.setup,
                                t.small_http1,
                                t.same_small,
                                carried,
                                t.unused,
                                t.stash,
                                t.mates,
                            )
                        })
                    }
                });
            if let Some((tcp, setup, small_http1, same_small, carried, unused, stash, mates)) =
                reusable
            {
                let mut http = Self::from_tcp(opts, tcp);
                http.stash = stash;
                http.small_http1 = small_http1;
                if use_inspection && url.scheme() == "https" && setup >= FAN_SETUP {
                    // `warm` süreyi yanıtın turuyla birlikte (3/2) saklar.
                    http.fan =
                        Self::fan(opts, None, carried, unused.then_some(setup * 2 / 3), mates);
                }
                if same_small
                    && use_inspection
                    && !opts.http3
                    && url.query().is_none()
                    && setup <= Duration::from_secs(1)
                {
                    http.idle_watch = Some(Arc::new(IdleWatch {
                        armed: AtomicBool::new(true),
                        limit: setup.saturating_mul(5).max(Duration::from_secs(2)),
                    }));
                    http.first_timeout = Some(Arc::new(AtomicBool::new(false)));
                }
                return Ok((http, Some(setup)));
            }
        }
        // Yeni istemci hiçbir kimlik taşımaz: tarayıcıdan gelen başlıklar (Referer, çerez)
        // hızlı kurulumu ve boş bağlantıları kapatmaz.
        if use_inspection
            && url.scheme() == "https"
            && !opts.http3
            && !may_be_single_use(url)
            && opts.mirrors.is_empty()
            && matches!(
                opts.network.config().proxy,
                crate::net::Proxy::System | crate::net::Proxy::None
            )
        {
            let first = opts
                .network
                .take_download_client(&opts.trusted_certs)
                .map_err(net_error)?;
            let mut http = Self::from_tcp(opts, first.client);
            http.first_timeout = Some(first.timed_out);
            http.stash = Some(first.stash);
            http.fan = Self::fan(
                opts,
                Some((first.far, first.resolved, first.connect_us)),
                None,
                None,
                Vec::new(),
            );
            return Ok((http, None));
        }
        Ok((Self::new(opts)?, None))
    }

    fn fan(
        opts: &DownloadOptions,
        first: Option<(
            Arc<tokio::sync::Notify>,
            Arc<tokio::sync::Notify>,
            Arc<AtomicU64>,
        )>,
        reused: Option<Reused>,
        warm: Option<Duration>,
        mates: Vec<Finished>,
    ) -> Option<Arc<Fan>> {
        let extra = Fan::capacity(opts);
        if extra == 0 || opts.auto_max.is_none() || opts.plan.sequential {
            return None;
        }
        let (far, resolved, connect_us) = match first {
            Some((a, b, c)) => (Some(a), Some(b), Some(c)),
            None => (
                None,
                None,
                warm.map(|w| Arc::new(AtomicU64::new(w.as_micros() as u64))),
            ),
        };
        Some(Arc::new(Fan {
            network: opts.network.clone(),
            trusted: opts.trusted_certs.clone(),
            extra,
            far,
            resolved,
            connect_us,
            reused,
            warm: warm.is_some(),
            whole: opts.series,
            mates: Mutex::new(mates),
            open: Mutex::default(),
        }))
    }

    // Uzun süre boşta kalan hızlı HTTP/2 bağlantısında başlıklar erken
    // gelebilir ama gövde akışı yeniden hızlanırken daha çok zaman kaybolur.
    // Yalnız kısa sürede kurulabilen, hızlı olduğu ölçülmüş akışları erken bırak.
    fn short_idle(protocol: &str, setup: Duration, size: u64, elapsed: Duration) -> bool {
        protocol == "HTTP/2"
            && setup <= 2 * RAMP_FAR
            && size >= AUTO_HEAD
            && Startup::fast_stream(size as f64 / elapsed.as_secs_f64().max(0.001))
    }

    // NTLM gibi bağlantıya bağlı kimlik doğrulamaları ayrı istemci kullanır.
    fn anonymous(opts: &DownloadOptions) -> bool {
        opts.headers
            .iter()
            .all(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
    }

    fn can_reuse_inspection(opts: &DownloadOptions, url: &reqwest::Url) -> bool {
        Self::anonymous(opts) && Self::can_reuse_connection(opts, url)
    }

    fn can_reuse_connection(opts: &DownloadOptions, url: &reqwest::Url) -> bool {
        url.username().is_empty()
            && url.password().is_none()
            && opts.trusted_certs.is_empty()
            && opts.mirrors.is_empty()
            && matches!(
                opts.network.config().proxy,
                crate::net::Proxy::System | crate::net::Proxy::None
            )
    }

    /// Aynı HTTP/3 bağlantısı ve çerezlerle başka bir TCP istemcisi (işçinin kendi bağlantısı).
    fn with_tcp(&self, tcp: reqwest::Client) -> Self {
        Self {
            tcp,
            fan: None,
            stash: None,
            ..self.clone()
        }
    }

    fn with_spare(&self, spare: Spare) -> Self {
        Self {
            stash: Some(spare.stash),
            ..self.with_tcp(spare.client)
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
        let request = self.tcp.get(url.clone()).headers(headers).send();
        let sending = async {
            let Some(fan) = &self.fan else {
                return request.await;
            };
            let Some(far) = &fan.far else {
                // Önce asıl GET'i ilerlet. Hazır bağlantıda istek, yardımcı
                // TLS görevleri zamanlanmadan önce sokete verilebilsin.
                tokio::pin!(request);
                tokio::select! {
                    biased;
                    r = &mut request => return r,
                    _ = std::future::ready(()) => fan.open(url),
                }
                return request.await;
            };
            if let (Some(resolved), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))) =
                (&fan.resolved, url.host())
            {
                resolved.notify_one();
            }
            tokio::pin!(request);
            tokio::select! {
                biased;
                r = &mut request => return r,
                _ = far.notified() => fan.open(url),
            }
            request.await
        };
        if let (Some(watch), Some(expired)) = (&self.idle_watch, &self.first_timeout)
            && watch.armed.swap(false, Ordering::AcqRel)
        {
            // Yönlendirme, giriş, yanıt gövdesi ve sonraki aralıkları kapsamaz.
            return match tokio::time::timeout(watch.limit, sending).await {
                Ok(result) => Ok(result?),
                Err(_) => {
                    expired.store(true, Ordering::Release);
                    Err(DownloadError::Network(
                        Code::Timeout,
                        "Boştaki bağlantı yanıt vermedi.".into(),
                    ))
                }
            };
        }
        Ok(sending.await?)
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
    fn small_http1(&self) -> bool {
        self.protocol == "HTTP/1.1"
            && self.size.is_some_and(|n| (1..=AUTO_HEAD).contains(&n))
            && !self.packed
            && self.digests.is_empty()
    }

    /// Dosyanın tamamını taşıyan 200 yanıtı, hazır bekleyen bağlantılarla paylaşılsın mı.
    fn whole_can_share(&self, fan: &Fan, answered: Duration) -> bool {
        let (Some(size), Some(resp)) = (self.size, &self.full_body) else {
            return false;
        };
        let spares = fan.waiting(&self.url);
        let (most, lead, window) = fan.windows(answered);
        self.protocol == "HTTP/1.1"
            && !self.packed
            && self.digests.is_empty()
            && self.etag.as_deref().is_some_and(usable_in_if_range)
            && resp.headers().get_all(header::ETAG).iter().count() == 1
            && spares > 0
            && fan.worthwhile()
            && fan.shares(size, &self.url, answered)
            && fan_plan(
                size,
                (spares + 1).min(most),
                lead,
                window,
                fan.line(&self.url, answered),
            )
            .is_some()
    }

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

/// Bazı CDN'ler If-Range içeren istekleri her seferinde asıl sunucuya yollar.
/// Önbellekten gelen sürümü yalnızca tek, güçlü bir ETag ile yerelde doğrulayabiliriz.
fn cached_with_strong_tag(headers: &header::HeaderMap) -> bool {
    let hit = headers
        .get(header::AGE)
        .is_some_and(|v| !v.is_empty() && v.as_bytes().iter().all(u8::is_ascii_digit))
        || headers
            .get("cf-cache-status")
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"HIT"));
    let mut tags = headers.get_all(header::ETAG).iter();
    hit && tags
        .next()
        .and_then(|v| v.to_str().ok())
        .is_some_and(|tag| {
            usable_in_if_range(tag)
                && tag[1..tag.len() - 1]
                    .bytes()
                    .all(|b| b == b'!' || (b'#'..=b'~').contains(&b))
        })
        && tags.next().is_none()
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
/// Yalnız HTTP/1.1 bağlantısını boşaltmak için tek baytlık yanıt tüketilebilir.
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
    let (http, setup) = Http::start(opts, &url, false)?;
    let t0 = Instant::now();
    let p = tokio::time::timeout(
        INSPECT_TIMEOUT,
        probe(&http, &url, &opts.headers, FirstRange::Bounded(0)),
    )
    .await
    .map_err(|_| {
        DownloadError::Network(Code::Timeout, "sunucu 20 saniyede yanıt vermedi".into())
    })??;
    let elapsed = t0.elapsed();
    let ttfb_ms = elapsed.as_millis() as u64;
    if p.url == url && p.ranges && Http::can_reuse_inspection(opts, &url) {
        opts.network.remember_inspection(
            &url,
            http.tcp,
            elapsed.max(setup.unwrap_or_default()),
            p.small_http1(),
        );
    }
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
            probe(
                &Http::new(opts)?,
                &url,
                &opts.headers,
                FirstRange::Bounded(0),
            ),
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
    mut opts: DownloadOptions,
    progress: Option<watch::Sender<Progress>>,
    cancel: Arc<AtomicBool>,
) -> Result<Outcome, DownloadError> {
    let result = run_once(opts.clone(), progress.clone(), cancel.clone()).await;
    let refused = std::mem::take(&mut opts.report.lock().unwrap().fan_refused);
    if result.is_err() && refused && !cancel.load(Ordering::Relaxed) {
        opts.fan = 1;
        return run_once(opts, progress, cancel).await;
    }
    result
}

async fn run_once(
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
    if url.scheme() == "https" && !may_be_single_use(&url) {
        opts.network.join_warming(&url).await;
    }
    let (mut http, setup_time) = Http::start(&opts, &url, true)?;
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
    let head = if !resuming && may_be_single_use(&url) {
        FirstRange::SingleUse
    } else if !resuming
        && opts.auto_max.is_some()
        && !opts.plan.sequential
        && opts.mirrors.is_empty()
    {
        if url.scheme() == "https" && Startup::eligible(&opts) {
            FirstRange::Adaptive
        } else {
            FirstRange::Bounded(AUTO_HEAD)
        }
    } else {
        FirstRange::Bounded(PROBE_HEAD)
    };
    let head_limit = head.head_limit();
    let reused = setup_time.is_some() && http.h3.is_none() && !may_be_single_use(&url);
    let first_timeout = http.first_timeout.clone();
    let mut probe = with_retry(
        &cancel,
        &opts.report,
        opts.max_server_wait,
        reused,
        first_timeout.as_deref(),
        || {
            // Süresi dolmuş havuzu bırak. Yenileme de normal deneme
            // bütçesinden düşer, ikinci kez kısa sınır uygulanmaz.
            let reset = if http.idle_watch.is_some()
                && first_timeout
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                http.idle_watch = None;
                http.first_timeout = None;
                opts.network
                    .client_stepwise(&opts.trusted_certs)
                    .map(|c| {
                        http.tcp = c;
                        http.stash = None;
                    })
                    .map_err(net_error)
            } else {
                Ok(())
            };
            let transport = http.clone();
            let address = &url;
            let headers = &opts.headers;
            async move {
                reset?;
                probe(&transport, address, headers, head).await
            }
        },
    )
    .await?;
    // Yeni işçiler yine TCP/TLS kuracak. İlk bağlantının kısalan yanıt
    // süresi, planlayıcıya sunucu yakındaymış izlenimi vermesin.
    let answered = t0.elapsed();
    let ttfb = answered.max(setup_time.unwrap_or_default());
    // Açık aralığa 200 dönen sunucu (sqlite.org) sınırlı aralığı çoğu zaman verir. Paylaşmak tur
    // kazandırıyorsa 200 yanıtı dosyanın başı sayılır; sunucu ek isteği reddederse o bitirir.
    // Sınırlı isteğin kendisi 200 döndüyse aynı denemeyi yineleme.
    let whole_shared = head == FirstRange::Adaptive
        && !http.small_http1
        && !resuming
        && probe.url == url
        && !opts.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
        && http
            .fan
            .as_ref()
            .is_some_and(|f| probe.whole_can_share(f, answered));
    if whole_shared {
        probe.head_body = probe.full_body.take().zip(probe.size);
        // Tam gövdeyi ilk işçi okuyabilir. Devam desteğini ancak doğrulanmış
        // bir 206 yanıtı gelince raporla.
    }
    // Sonraki indirmeye kurulumun süresi kalır: açık bağlantının kısa yanıtı onu küçültmez,
    // bir kerelik gecikme de kalıcı olmaz.
    let cold = setup_time.map_or(answered, |s| cold_setup(s, answered));
    // Sıradaki indirmeye kalacak bağlantının taşıdığı veri ve onun yanındakiler.
    let (mut carried, mut mates) = (0, Vec::new());
    let wait_for_range = matches!(
        (&probe.head_body, probe.size),
        (Some((_, n)), Some(size))
            if size > *n || size > head_limit && opts.connections > 1
    ) || whole_shared;
    {
        let mut r = opts.report.lock().unwrap();
        r.ttfb_ms = Some(t0.elapsed().as_millis() as u64);
        r.ranges = Some(probe.ranges);
        r.endless = probe.size.is_none() && !probe.packed;
        // Tam uzunlukta bir ilk yanıt için ikinci istek hiç yapılmayabilir.
        // Uzantı bu durumda ilerlemeyi görünce devri tamamlayabilmeli.
        let continuous = head == FirstRange::Adaptive
            && !may_be_single_use(&probe.url)
            && matches!((&probe.head_body, probe.size), (Some((resp, n)), Some(size))
                if *n == size && resp.content_length().is_none_or(|len| len == size));
        r.unconfirmed = wait_for_range && !continuous;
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
    opts.report.lock().unwrap().live = Some((received.clone(), probe.size));
    let (conns, auto_max) = opts.connection_plan(&probe.protocol, ttfb);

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

    let (size, prefix) = match (probe.size, probe.ranges || whole_shared) {
        (Some(size), true) => {
            if resume.is_empty() {
                part.set_len(size)?;
            }
            let if_range = probe.if_range(opts.ignore_mtime);
            let mut main = Source::new(probe.url.clone(), opts.headers.clone(), if_range, false);
            // Sürdürme, ayna, tek kullanımlık adres ve özel koşullarda sunucu doğrular.
            if resume.is_empty()
                && !resuming
                && head != FirstRange::SingleUse
                && opts.mirrors.is_empty()
                && !opts
                    .headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("if-range"))
                && probe
                    .head_body
                    .as_ref()
                    .is_some_and(|(r, _)| cached_with_strong_tag(r.headers()))
            {
                main.check_etag = AtomicBool::new(true);
            }
            // Güçlü etiketle doğrulanan CDN yanıtlarında ikinci aralık da
            // aynı bağlantıda akabilir. Diğer bağlantılar bağımsız kalır.
            let cached = main.check_etag.load(Ordering::Relaxed);
            let share_h2 = head_limit == AUTO_HEAD
                && resume.is_empty()
                && probe.protocol == "HTTP/2"
                && ttfb >= RAMP_FAR
                && (size <= 64 << 20 || (cached && conns >= RAMP_START));
            let startup = if head_limit == AUTO_HEAD
                && !resuming
                && resume.is_empty()
                && size > head_limit
                && probe
                    .head_body
                    .as_ref()
                    .is_some_and(|(_, n)| *n >= head_limit && *n <= size)
                && !may_be_single_use(&probe.url)
            {
                Startup::for_transfer(&opts, &probe.protocol, probe.url.scheme(), size, ttfb)
            } else {
                Startup::Immediate
            };
            let conns = opts.initial_streams(conns, size, share_h2 && cached);
            // Uzak sunucu: boş bağlantılar hazır. Sürüm bilgisi olmayan dosya parçalanmaz;
            // ilk yanıt dosyanın tamamını taşımalı ki sunucu ek isteği reddederse o bitirsin.
            let whole_open = probe.head_body.as_ref().is_some_and(|(_, n)| *n == size);
            let opened = http.fan.take();
            let mut spares = match opened {
                Some(ref fan)
                    if whole_open
                        && fan.worthwhile()
                        && resume.is_empty()
                        && !resuming
                        && main.if_range.is_some()
                        && !opts.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0) =>
                {
                    fan.take(&probe.url)
                }
                _ => Vec::new(),
            };
            let small = opened
                .as_ref()
                .is_some_and(|f| f.shares(size, &probe.url, answered));
            let ((most, lead, window), line) = (opened.as_ref())
                .map_or(((1, 1, (FIRST_WINDOW, FIRST_WINDOW)), 1.0), |f| {
                    (f.windows(answered), f.line(&probe.url, answered))
                });
            // Arada kalan boyda dosyayı ilk akış taşır; bir hazır bağlantı, akış susarsa ya da
            // ikinci bağlantı denenecekse diye bekler.
            let fan = match spares.len() + 1 {
                1 => None,
                n if small => fan_plan(size, n.min(most), lead, window, line),
                n if size > FAN_LARGE => Some((n, 0.0)),
                _ => None,
            };
            // JoinHandle'ı bırakmak kurulumu durdurmaz. Kullanılmayacak TLS
            // görevlerini hemen iptal et, çalışan işçilerin önüne geçmesinler.
            if let Some((count, _)) = fan {
                for spare in spares.drain(count.saturating_sub(1)..) {
                    spare.abort();
                }
            }
            let startup = if fan.is_some() {
                Startup::Immediate
            } else {
                startup
            };
            let mut sources = vec![main];
            if !opts.mirrors.is_empty() {
                sources.extend(check_mirrors(&http, &sources[0], &opts, size, &cancel).await);
            }
            // Beklenen özet varsa dosyayı son hâliyle yeniden doğrula.
            // İlk yanıta sığan küçük dosyalarda da tamamlanmış MiB'ları
            // son ağ paketini beklerken doğrula.
            let small_auto = head == FirstRange::Adaptive && size > 1 << 20 && size <= AUTO_HEAD;
            let pipeline = (size >= 64 << 20 || startup.compare() || small_auto)
                && resume.is_empty()
                && !resuming
                && opts.expected_sha256.is_none()
                && probe.digests.is_empty();
            let mut plan = plan_for(opts.plan, ttfb);
            if fan.is_some() && small {
                plan.min_split = 16 << 10;
            }
            // Özetin son aralığı beklememesi için baştan sırayla iş dağıt.
            // Uzak önbellekte istek maliyetini büyük parçalarla sınırla.
            let near = ttfb < Duration::from_millis(10);
            // Çok büyük, doğrulanabilir aralıklarda ikinci işçi dosyanın
            // yarısına sıçramasın. Özet okuyucusu ağ ile birlikte ilerlesin.
            // Önbellek dışındayken If-Range denetimi aynen korunur.
            let large_remote = size >= 512 << 20
                && ((cached && probe.protocol == "HTTP/2")
                    || (startup.compare()
                        && probe.url.scheme() == "https"
                        && probe.etag.as_deref().is_some_and(usable_in_if_range)));
            if pipeline
                && size >= 64 << 20
                && head_limit == AUTO_HEAD
                && conns > 1
                && (near || large_remote)
                && fan.is_none()
            {
                plan.sequential = true;
                plan.chunk = if near { 32 << 20 } else { 64 << 20 };
            }
            let planner = Arc::new(Mutex::new(Planner::new(size, plan, &resume)));
            let ctx = Ctx {
                head: Arc::new(Mutex::new(probe.head_body.take())),
                head_limit,
                fan,
                spares: Arc::new(Mutex::new(spares.into())),
                finished: Arc::default(),
                seg_seen: Arc::default(),
                hedged: Arc::default(),
                pace: Arc::default(),
                raced: Arc::default(),
                // Denemede ikinci işçi bağımsız bir bağlantı kullanmalı.
                share_h2: share_h2 && !startup.compare() && fan.is_none(),
                startup,
                recent_speed: if startup.compare()
                    && probe.protocol == "HTTP/2"
                    && probe.url == url
                    && Http::can_reuse_inspection(&opts, &url)
                    && ttfb <= 2 * RAMP_FAR
                {
                    opts.network.recent_speed(&url)
                } else {
                    None
                },
                wake: Arc::new(tokio::sync::Notify::new()),
                hash_ready: pipeline.then(|| Arc::new(tokio::sync::Notify::new())),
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
                wait_for_range: Arc::new(AtomicBool::new(wait_for_range)),
                whole_shared,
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
                auto_max,
                ttfb,
                limiter: opts.limiter.clone(),
                multiplexed: probe.protocol == "HTTP/2",
                on_spare: false,
                lossy: Arc::default(),
            };
            let checkpoint = Arc::new(Checkpoint::new(part.clone(), state_path.clone()));
            let reporter = {
                let waiting = ctx.wait_for_range.clone();
                let (planner, received, name, protocol) = (
                    planner.clone(),
                    received.clone(),
                    file_name.clone(),
                    probe.protocol.clone(),
                );
                let tx = progress.clone();
                let checkpoint = checkpoint.clone();
                let state = (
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
                                    resumable: !whole_shared || !waiting.load(Ordering::SeqCst),
                                    protocol: protocol.clone(),
                                    done_ranges: ranges.clone(),
                                    conns,
                                }),
                            });
                        }
                        tick += 1;
                        if tick.is_multiple_of(4) {
                            checkpoint.start(ResumeState {
                                url: state.0.clone(),
                                size,
                                etag: state.1.clone(),
                                last_modified: state.2.clone(),
                                done: ranges,
                            });
                        }
                    }
                })
            };
            let (result, hash) = if let Some(ready) = ctx.hash_ready.as_deref() {
                with_prefix_hash(drive(&ctx, conns), ctx.part.path(), ready, || {
                    ctx.planner.lock().unwrap().written_prefix()
                })
                .await
            } else {
                (drive(&ctx, conns).await, None)
            };
            // İptal, sıradaki beklemede etkili olur: o ana dek yeni kayıt başlatabilir.
            reporter.abort();
            let _ = reporter.await;
            checkpoint.finish().await;
            drop(checkpoint);
            ctx.finish_report();
            if whole_shared {
                probe.ranges = !ctx.wait_for_range.load(Ordering::SeqCst);
            }
            // Paylaşılan ilk yanıt yarıda bırakıldı. HTTP/1.1'de o bağlantı kapanır; sıradaki
            // indirmeye, isteği tam biten bağlantı kalsın.
            if probe.protocol == "HTTP/1.1" {
                let mut done: Vec<_> = std::mem::take(&mut *ctx.finished.lock().unwrap())
                    .into_values()
                    .collect();
                done.sort_by_key(|f| f.carried);
                // En çok taşıyanın penceresi en geniştir: sıradaki ilk istek ondan gider.
                if let Some(best) = done.pop() {
                    http.tcp = best.client;
                    http.stash = best.stash;
                    carried = best.carried;
                    mates = done;
                }
            }
            let done_ranges = planner.lock().unwrap().done_ranges();
            let rs = ResumeState {
                url: probe.url.to_string(),
                size,
                etag: probe.etag.clone(),
                last_modified: probe.last_modified.clone(),
                done: done_ranges,
            };
            if let Err(e) = result {
                // Paylaşımı kendimiz denedik: sunucu ek isteğe başka yanıt verdi diye tek
                // bağlantıyla inecek dosya düşmesin. Baştan, tek yanıttan alınır.
                if ctx.sharing_small()
                    && matches!(
                        e,
                        DownloadError::Changed | DownloadError::BadRange | DownloadError::Status(_)
                    )
                {
                    opts.report.lock().unwrap().fan_refused = true;
                    part.set_len(0)?;
                    let _ = std::fs::remove_file(&state_path);
                    drop(ctx);
                    drop(part);
                    let _ = std::fs::remove_file(
                        opts.dir
                            .join(format!("{file_name}{}", storage::PART_SUFFIX)),
                    );
                    return Err(e);
                }
                if part.order_writes().is_ok() {
                    save_resume(&state_path, &rs);
                }
                return Err(e);
            }
            (size, hash)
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
            // Düz 200 yanıtında ilk denemenin yazılan kısmı doğrulanabilir.
            let pipeline = head == FirstRange::Adaptive
                && !probe.packed
                && probe.size.is_some_and(|n| n > 1 << 20)
                && opts.expected_sha256.is_none()
                && probe.digests.is_empty();
            single_stream(
                &mut http,
                &mut probe,
                &opts,
                &part,
                (&received, pipeline),
                (&cancel, &opts.keep, opts.limiter.as_deref()),
                &report,
            )
            .await?
        }
    };

    let transferred = received.load(Ordering::Relaxed);
    let transfer_time = t0.elapsed().saturating_sub(ttfb);
    // SHA-256 her zaman; sunucu başka özet bildirdiyse o da aynı okumada.
    let mut algos = vec![checksum::Algo::Sha256];
    algos.extend(probe.digests.iter().map(|(a, _)| *a));
    // Diske yazdırma (fsync) ile özet aynı anda ve çalışma iş parçacıklarının dışında: özet
    // sayfa önbelleğinden okur, ikisi birbirini beklemez (büyük dosyada bitiş beklemesi kısalır).
    let syncing = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || part.prepare_publish(size))
    };
    let hashing = {
        let path = part.path().to_path_buf();
        tokio::task::spawn_blocking(move || match prefix {
            Some(hash) => hash.finish(size),
            None => checksum::hash_file(&path, &algos, None),
        })
    };
    fn joined<T>(r: Result<std::io::Result<T>, tokio::task::JoinError>) -> std::io::Result<T> {
        r.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
    }
    let sums = joined(hashing.await)?;
    let sync = joined(syncing.await)?;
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
    // Onay beklemek hızdan sayılmaz.
    let took = t0.elapsed();
    let mut file_name = file_name;
    if let Some(hold) = &opts.hold {
        match hold.approved(&cancel).await {
            Some(chosen) => file_name = chosen.unwrap_or(file_name),
            None => return Err(DownloadError::Paused),
        }
    }
    let path = storage::publish_synced(
        part.path(),
        &opts.dir,
        &file_name,
        &finish,
        sync,
        opts.record_device,
    )?;
    if transferred >= 8 << 20 && !opts.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0) {
        opts.network
            .record_line(transferred as f64 / transfer_time.as_secs_f64().max(0.001));
    }
    let _ = std::fs::remove_file(&state_path);
    if probe.url == url
        && http.h3.is_none()
        && Http::can_reuse_inspection(&opts, &url)
        && !may_be_single_use(&url)
    {
        let policy = if head != FirstRange::Adaptive {
            IdlePolicy::Standard
        } else if Http::short_idle(&probe.protocol, cold, size, took) {
            if !opts.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0) {
                opts.network
                    .record_speed(&url, size as f64 / took.as_secs_f64().max(0.001));
            }
            IdlePolicy::FastH2 {
                carried: transferred,
            }
        } else if probe.small_http1() {
            if !probe.ranges || whole_shared || http.small_http1 {
                IdlePolicy::SmallHttp1
            } else {
                IdlePolicy::RangedHttp1
            }
        } else {
            IdlePolicy::Standard
        };
        let wary = {
            let r = opts.report.lock().unwrap();
            r.limit.is_some() || r.rate_limited || r.fan_refused
        };
        if wary || probe.protocol != "HTTP/1.1" || cold < FAN_SETUP {
            mates.clear();
        } else if !opts.series
            && let Some(stash) = &http.stash
        {
            opts.network.reserve(&url, stash.clone());
        }
        let kept = Finished {
            client: http.tcp,
            stash: http.stash,
            carried,
            at: Instant::now(),
        };
        opts.network.keep_idle(&url, kept, mates, cold, policy);
        if !wary
            && !opts.series
            && matches!(policy, IdlePolicy::FastH2 { carried } if carried >= crate::net::HEAVY_H2)
        {
            opts.network.renew_heavy(&url);
        }
    }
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
    let p = probe(
        &Http::new(opts)?,
        &url,
        &opts.headers,
        FirstRange::Bounded(0),
    )
    .await?;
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

/// Aktarım sürerken devam kaydı. Diski beklemek indirmeyi durdurmasın diye arkada yazılır.
pub(crate) struct Checkpoint {
    part: Arc<PartFile>,
    path: PathBuf,
    gate: Arc<Mutex<Gate>>,
}

#[derive(Default)]
struct Gate {
    busy: bool,
    closed: bool,
    /// Yavaş diskte yazdırma, indirmenin kendi yazmalarının önüne geçmesin.
    rest_until: Option<Instant>,
}

impl Checkpoint {
    pub(crate) fn new(part: Arc<PartFile>, path: PathBuf) -> Self {
        Self {
            part,
            path,
            gate: Arc::default(),
        }
    }

    /// Önceki yazma sürüyorsa ya da az önce uzun sürdüyse atlanır; sıradaki tur daha yenisini
    /// yazar.
    pub(crate) fn start(&self, state: ResumeState) {
        let mut gate = self.gate.lock().unwrap();
        if gate.busy || gate.closed || gate.rest_until.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let Ok(file) = self.part.handle() else { return };
        gate.busy = true;
        let (path, gate) = (self.path.clone(), self.gate.clone());
        tokio::task::spawn_blocking(move || {
            let from = Instant::now();
            let ordered = storage::order(&file).is_ok();
            drop(file);
            let mut gate = gate.lock().unwrap();
            if ordered && !gate.closed {
                save_resume(&path, &state);
            }
            gate.busy = false;
            gate.rest_until = Some(Instant::now() + from.elapsed() * 4);
        });
    }

    /// Bundan sonra kayıt yazılmaz: geç kalan kayıt, tamamlanan dosyanın yanında kalmasın.
    /// Süren uzun yazdırma beklenmez, yalnız başlamış kaydın yazılması biter.
    pub(crate) async fn finish(&self) {
        let gate = self.gate.clone();
        let _ = tokio::task::spawn_blocking(move || gate.lock().unwrap().closed = true).await;
    }
}

/// Devam kaydı. İçeriği, adı yerine konmadan önce diske iner: yoksa elektrik kesilince ad durur,
/// içi boş kalır (NTFS) ve indirme baştan başlar.
pub(crate) fn save_resume(path: &Path, s: &ResumeState) {
    use std::io::Write as _;
    if let Ok(text) = serde_json::to_vec(s) {
        let tmp = path.with_extension("json.tmp");
        let written = std::fs::File::create(&tmp).and_then(|mut f| {
            f.write_all(&text)?;
            storage::order(&f)
        });
        if written.is_ok() {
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
    first: FirstRange,
) -> Result<Probe, DownloadError> {
    let head = first.head_limit();
    let ask = || http.req(url.clone()).headers(headers);
    let part = |n: u64| ask().header(header::RANGE, format!("bytes=0-{}", n.saturating_sub(1)));
    // Bazı HTTP/1.1 sunucuları 0- isteğini yok sayar ama açıkça bitiş
    // verilince aralık sunar. Eski boyuta güvenme, yeni yanıtı doğrula.
    let mut resp = if first == FirstRange::Adaptive && http.small_http1 {
        part(AUTO_HEAD).send().await?
    } else if !matches!(first, FirstRange::Bounded(_)) {
        let open = ask().header(header::RANGE, "bytes=0-").send().await?;
        // Bazı sunucular açık aralığı "dosyanın tamamı" sayıp 200 döner ama parça da verir.
        // Otomatik kipte 200 zaten kullanılabilir bir gövdedir, onu atıp
        // yeni bir aralık istemek ilk yanıt gecikmesini ikiye katlardı.
        let gives_parts = first == FirstRange::SingleUse
            && open.status() == StatusCode::OK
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
    // Okunmadan bırakılan HTTP/1.1 gövdesi bağlantıyı havuzdan düşürür.
    // Aralığı yok sayan veya veriyi geciktiren sunucuyu beklemeyiz.
    if head == 0
        && status == StatusCode::PARTIAL_CONTENT
        && resp.version() == reqwest::Version::HTTP_11
        && resp.content_length() == Some(1)
        && content_range(&resp) == Some((0, 0))
    {
        let _ = tokio::time::timeout(Duration::from_millis(20), resp.chunk()).await;
    }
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
    reused: bool,
    first_timeout: Option<&AtomicBool>,
    mut f: F,
) -> Result<T, DownloadError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, DownloadError>>,
{
    let mut attempt = 0;
    let mut waits = BACKOFF.into_iter();
    loop {
        let Some(r) = or_cancel(cancel, f()).await else {
            return Err(DownloadError::Paused);
        };
        match r {
            Ok(v) => return Ok(v),
            Err(e) if attempt < BACKOFF.len() && is_transient(&e) => {
                // Sunucu boştaki TCP bağlantısını ilk GET ile aynı anda kapatabilir.
                // Havuz kopan bağlantıyı atar. İlk denemeyi bekletmeden kullan,
                // toplam deneme sayısını artırma. HTTP yanıtlarına bu yol uygulanmaz.
                // İlk kurulum veya aynı küçük dosyanın boştaki bağlantısı için
                // kısa süre dolduysa en az iki saniye zaten geçti.
                // Okuma zaman aşımı veya sunucu cevabı bu işareti üretmez.
                let connect_timeout = matches!(e, DownloadError::Network(Code::Timeout, _))
                    && first_timeout.is_some_and(|flag| flag.load(Ordering::Acquire));
                if attempt == 0
                    && (connect_timeout
                        || (reused && matches!(e, DownloadError::Network(Code::ConnReset, _))))
                {
                    attempt += 1;
                    continue;
                }
                let mut wait = waits.next().expect("yeniden deneme sınırı");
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
    /// Doğrulamayı yerelde yap. Bir yanıtta etiket eksikse tüm işçiler If-Range'e döner.
    check_etag: AtomicBool,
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
            check_etag: AtomicBool::new(false),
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
    head_limit: u64,
    /// Uzak sunucuda hazır bağlantılarla başlangıç: bağlantı sayısı ve küçük dosyada ilk
    /// yanıtın payı (büyük dosyada 0: eşit).
    fan: Option<(usize, f64)>,
    // İşçiler ve kuyruk kurtarma aynı sırayla, önce hazır istemciyi alır.
    spares: Arc<Mutex<std::collections::VecDeque<SpareTask>>>,
    /// Segmentlere son verinin geldiği an (`started`'dan ms) ve yanıttaki en uzun aralık (ms);
    /// kuyruk sigortası bakar.
    seg_seen: Arc<Mutex<HashMap<SegId, (u64, u64)>>>,
    /// Kuyruğu ikinci kez istenmiş segmentler: her kuyruk en çok bir kez.
    hedged: Arc<Mutex<Vec<SegId>>>,
    /// Son parçaların ölçüm başlangıcı: zaman (ms) ve o andaki konum ([`hedge_tail`]).
    pace: Arc<Mutex<HashMap<SegId, (u64, u64)>>>,
    /// Susmadığı hâlde ağır aktığı için ikinci kez istenen bayt; dosyanın 1/200'ünü aşmaz.
    raced: Arc<AtomicU64>,
    /// Payını bitirmiş boş bağlantının istemcisi.
    finished: Arc<Mutex<HashMap<usize, Finished>>>,
    /// Orta boy dosyada ikinci aralık, yoklamanın açık HTTP/2 bağlantısından hemen istenir.
    share_h2: bool,
    startup: Startup,
    recent_speed: Option<f64>,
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
    /// Uzantıya devirden bağımsız olarak ek aralığın kabulünü bekle.
    wait_for_range: Arc<AtomicBool>,
    /// İlk yanıt 200 ise sınırlı istek kabul edilmeden sürdürme vaat edilmez.
    whole_shared: bool,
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
    hash_ready: Option<Arc<tokio::sync::Notify>>,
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
    /// HTTP/2: bırakılan yanıt bağlantıyı kapatmaz.
    multiplexed: bool,
    /// Bu işçi ilk isteğini boş duran bağlantıdan gönderiyor.
    on_spare: bool,
    /// Bağlantılar kayıp yüzünden açıldı: sayıları sunucuya değil yolun o anki hâline aittir.
    lossy: Arc<AtomicBool>,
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

    /// Bu hızdaki bağlantı veri alan bir başkasından çok hızlı mı. Fazla bağlantılar çekilirken işini
    /// önce bitiren, yani en iyi olan ayrılmasın: ezilmiş akışların kalanını o alır.
    fn outpaces(&self, own: f64) -> bool {
        let rates = self.rates.lock().unwrap();
        rates.values().any(|r| *r > 0.0 && own >= *r * 4.0)
    }

    /// İlk yanıt süresi yeni bağlantıda DNS, TCP ve TLS'i de kapsar: gidiş dönüş onun yaklaşık
    /// dörtte biridir.
    fn rtt(&self) -> Duration {
        self.ttfb / 4
    }

    /// Veri geliyor. Tamamen susan akışı kendi süre sınırları yeniden ister.
    fn trickling(&self) -> bool {
        let quiet = self.rtt().max(Duration::from_millis(200)).as_millis() as u64;
        self.now_ms()
            .saturating_sub(self.last_any_ms.load(Ordering::Relaxed))
            < quiet
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Kalan tek parça kısa ve son turdaki hızla (`got` bayt) birkaç turda bitmeyecek kadar uzun.
    fn short_tail(&self, got: u64) -> bool {
        self.sources.len() == 1
            && self
                .planner
                .lock()
                .unwrap()
                .tails(HEDGE_MAX)
                .first()
                .is_some_and(|(_, pos, end)| end - pos > (4 * got).max(FIRST_WINDOW))
    }

    /// Küçük dosya paylaşılıyor ve dosyanın tamamı ilk yanıttan da gelebilir.
    fn sharing_small(&self) -> bool {
        self.fan.is_some_and(|(_, head)| head > 0.0)
    }

    // Tek bağlantıya dönerken yararlı ilk yanıtı koru. Yeni açılan
    // bağlantı çekilsin, böylece sıradaki boşluk aynı yanıttan okunabilir.
    fn shed_stream(&self, first: bool) -> bool {
        self.over_cap()
            && !(first && self.startup.compare() && self.cap.load(Ordering::SeqCst) == 1)
    }

    fn end_trial(&self, previous: usize) {
        if previous == 1 && self.startup.compare() {
            // Kullanıcının sıralı kipi ölçüme girmez. Burada yalnızca
            // otomatik olarak seçilen 32/64 MiB dağıtımını kapatıyoruz.
            self.planner.lock().unwrap().finish_contiguous();
        }
        self.cap.store(previous, Ordering::SeqCst);
        self.wake.notify_waiters();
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
        if self.lossy.load(Ordering::Relaxed) {
            r.best = None;
        }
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

/// Yalnızca ilk turun kararı. Hız örneği gerçek dosyadan gelir, ayrı bir
/// ölçüm isteği, kopya veri veya kullanıcı onayı gerekmez.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Startup {
    Immediate,
    Sample,
    Compare { preferred_one: bool },
}

impl Startup {
    fn eligible(opts: &DownloadOptions) -> bool {
        opts.connections == DEFAULT_CONNECTIONS
            && opts.auto_max.is_some_and(|n| n >= DEFAULT_CONNECTIONS)
            && opts
                .best_connections
                .is_none_or(|n| n < DEFAULT_CONNECTIONS)
    }

    fn for_transfer(
        opts: &DownloadOptions,
        protocol: &str,
        scheme: &str,
        size: u64,
        ttfb: Duration,
    ) -> Self {
        if !Self::eligible(opts) {
            return Self::Immediate;
        }
        if matches!(protocol, "HTTP/2" | "HTTP/3") || (protocol == "HTTP/1.1" && scheme == "https")
        {
            return Self::Compare {
                preferred_one: opts.best_connections == Some(1),
            };
        }
        // Yakın, hızlı yerel kaynakta büyük dosya diske paralel yazılabilir.
        if ttfb < Duration::from_millis(10)
            && size >= 64 << 20
            && !opts.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
        {
            return Self::Immediate;
        }
        Self::Sample
    }

    fn compare(self) -> bool {
        matches!(self, Self::Compare { .. })
    }

    // Aynı bağlantı hâlâ hızlanıyorsa TCP'nin doğal hız artışını
    // sonraki bağlantının katkısı sanma. Kısa bir paket grubunu da ele.
    fn accelerating(first: (Duration, u64), second: (Duration, u64)) -> bool {
        first.0 >= EARLY_CHECK / 4
            && second.0 >= EARLY_CHECK / 4
            && second.1 >= 64 << 10
            && second.1 as f64 * first.0.as_secs_f64()
                >= first.1 as f64 * second.0.as_secs_f64() * AUTO_GAIN
    }

    fn fast_stream(rate: f64) -> bool {
        rate * AUTO_MEASURE.as_secs_f64() >= AUTO_HEAD as f64
    }

    // Yeni bağlantı aynı kökende yakın zamanda görülen hızın çok
    // gerisinde kalırsa bir işçi daha dene. İlk ölçüm tek başına yetmez.
    fn can_recover_speed(
        self,
        recent: Option<f64>,
        left: u64,
        rate: f64,
        ttfb: Duration,
        limit: u64,
    ) -> bool {
        let Some(peak) = recent else { return false };
        if !matches!(
            self,
            Self::Compare {
                preferred_one: false
            }
        ) || limit > 0
            || !Self::fast_stream(rate)
            || rate * AUTO_GAIN * AUTO_GAIN >= peak
        {
            return false;
        }
        let remaining = left as f64 / rate;
        let best = left as f64 / peak.min(2.0 * rate);
        remaining > AUTO_MIN_LEFT
            && remaining - best >= (ttfb + trial_settle(ttfb) + AUTO_MEASURE).as_secs_f64()
    }

    /// Akış daha ilk andan itibaren yavaşsa önceki tepe hızını aynı
    /// dosyada göremeyiz. Yalnız yakın zamanda gerçekten ölçülen hatta,
    /// iki tam pencere ve denemeyi karşılayan süre varsa bir işçi dene.
    fn below_line(self, measured: Option<f64>, left: u64, speed: f64, ttfb: Duration) -> bool {
        matches!(
            self,
            Self::Compare {
                preferred_one: false
            }
        ) && Self::fast_stream(speed)
            && measured.is_some_and(|line| speed * AUTO_GAIN < line)
            && h2_trial_worthwhile(left as f64 / speed, ttfb, trial_settle(ttfb))
    }

    fn worth_expanding(self, left: u64, rate: f64, ttfb: Duration, limit: u64) -> bool {
        if left < 1 << 20 || (limit > 0 && rate >= 0.85 * limit as f64) {
            return false;
        }
        if rate <= 0.0 {
            return true;
        }
        let eta = left as f64 / rate;
        match self {
            Self::Compare { preferred_one } => {
                // Bir ölçüm penceresinde başlangıç parçasını dolduran akışı
                // bölmek pahalıdır: hız artmazsa ikinci işçiyi kapatıp yarım
                // kalan aralığı da yeniden istemek gerekir.
                let settle = trial_settle(ttfb);
                // Aynı sunucuda önceki deneme kazandırmadıysa bu bilgi
                // hızlı akışta da ek denemenin eşiğini yükseltsin.
                let cost = 1 + u8::from(preferred_one) + u8::from(Self::fast_stream(rate));
                let budget = eta / f64::from(cost);
                h2_trial_worthwhile(budget, ttfb, settle)
            }
            _ => eta > (ttfb.as_secs_f64() * 3.0).max(0.5),
        }
    }
}

/// Kısa ilk örnekle sonraki uzun pencereyi bayt sayısıyla değil hızla
/// karşılaştır. İki zayıf pencere öncesindeki iyi hız üçüncüde unutulur.
#[derive(Default)]
struct StartupRates {
    last: Option<(Duration, u64)>,
    older: f64,
    stable: f64,
    limited: bool,
}

impl StartupRates {
    fn rate((span, bytes): (Duration, u64)) -> f64 {
        bytes as f64 / span.as_secs_f64().max(0.001)
    }

    // İki tam pencerenin daha düşük hızı gerçek bir dayanak sağlar.
    // Tek paket patlaması veya kullanıcı sınırı hız kaybı sayılmaz.
    fn record_stable(&mut self, sample: (Duration, u64), limit: u64) {
        if limit != 0 {
            self.stable = 0.0;
            self.limited = true;
        } else if self.limited {
            self.limited = false;
        } else if let Some(prev) = self.last
            && prev.0 >= AUTO_MEASURE
            && sample.0 >= AUTO_MEASURE
        {
            self.stable = self.stable.max(Self::rate(prev).min(Self::rate(sample)));
        }
    }

    /// Tamamlanmış iki pencerenin daha hızlısı. Hâlâ hızlanan akışı ve
    /// kullanıcının koyduğu sınırı ağdaki yavaşlama sanma.
    fn steady_rate(&self, sample: (Duration, u64), limit: u64) -> Option<f64> {
        let last = self.last?;
        if limit != 0
            || self.limited
            || last.0 < AUTO_MEASURE
            || sample.0 < AUTO_MEASURE
            || Startup::accelerating(last, sample)
        {
            return None;
        }
        let current = Self::rate(sample).max(Self::rate(last));
        (current > 0.0).then_some(current)
    }

    fn sustained_drop(&self, sample: (Duration, u64), limit: u64) -> Option<f64> {
        self.steady_rate(sample, limit)
            .filter(|&rate| rate * AUTO_GAIN * AUTO_GAIN < self.stable)
    }

    /// Son iki pencerenin iyisi.
    fn peak(&self) -> f64 {
        self.older.max(self.last.map_or(0.0, Self::rate))
    }

    fn observe(&mut self, sample: (Duration, u64)) -> Option<f64> {
        let last = self.last.replace(sample)?;
        let previous = Self::rate(last);
        let peak = self.older.max(previous).max(Self::rate(sample));
        self.older = previous;
        // İlk hızlanma ikinci pencereye de taşabilir. Bu sırada yeni
        // bağlantı açarsak doğal hız artışını ona mal etmiş oluruz.
        (!Startup::accelerating(last, sample)).then_some(peak)
    }
}

/// Beklemenin ardından veri yeniden hızla akıyorsa eski sessizlik yüzünden
/// işi bölme. Yalnız zaten eldeki örnekleri kullan, ek bir tur bekleme.
fn recovered(
    samples: &std::collections::VecDeque<(Instant, u64)>,
    window: Duration,
    peak: f64,
) -> bool {
    let Some(&(now, total)) = samples.back() else {
        return false;
    };
    samples
        .iter()
        .rev()
        .find(|(time, _)| now - *time >= window)
        .is_some_and(|&(time, base)| {
            StartupRates::rate((now - time, total.saturating_sub(base))) >= peak * 0.5
        })
}

/// İlk işçi bu sırada yazmaya devam eder. Kısa iş bitince zamanlayıcıyı
/// bekleme. Hız sonradan düşerse veya kullanıcı sınırı kaldırırsa tekrar bak.
/// Dönen: akışın hızı ve çöküp çökmediği ([`flow_collapsed`]).
async fn sample_first(
    ctx: &Ctx,
    first: &tokio::task::JoinHandle<Result<(), DownloadError>>,
) -> Option<(f64, bool)> {
    let size = ctx.planner.lock().unwrap().size();
    let mut from = Instant::now();
    let mut base = 0;
    let mut warming = true;
    let mut window = EARLY_CHECK;
    let mut midpoint = None;
    let mut rates = StartupRates::default();
    let mut recent: std::collections::VecDeque<(Instant, u64)> = Default::default();
    let quick = RAMP_CHECK.max(ctx.rtt() * 2);
    let mut growth = Growth::new(ctx.rtt());
    let line = ctx.network.line_speed();
    loop {
        tokio::select! {
            _ = tokio::time::sleep(RAMP_POLL) => {}
            _ = ctx.wake.notified() => {}
        }
        if first.is_finished()
            || ctx.cancel.load(Ordering::Relaxed)
            || ctx.limit_hit.load(Ordering::Relaxed)
            || ctx.sole.load(Ordering::Relaxed)
        {
            return None;
        }
        let now = Instant::now();
        let bytes = ctx.received.load(Ordering::Relaxed);
        let left = size.saturating_sub(bytes);
        if left < 1 << 20 || ctx.planner.lock().unwrap().is_complete() {
            return None;
        }
        // Akış çöktü (kayıptan sonra tek paketten yeniden başlayan gönderici): kalan süreyi
        // geçmişteki iyi hızla hesaplayıp ölçümün bitmesini beklemek saniyelere mal olur.
        recent.push_back((now, bytes));
        while recent.get(1).is_some_and(|(at, _)| now - *at >= quick) {
            recent.pop_front();
        }
        if ctx.startup.compare()
            && ctx.limiter.as_ref().is_none_or(|l| l.rate_bps() == 0)
            && ctx.ttfb >= RAMP_FAR
            && let Some(rate) = growth.stunted(bytes, left, line, now)
        {
            return Some((rate, true));
        }
        if ctx.startup.compare()
            && ctx.limiter.as_ref().is_none_or(|l| l.rate_bps() == 0)
            && let Some(&(at, had)) = recent.front()
            && now - at >= quick
            && ctx.trickling()
        {
            let rate = StartupRates::rate((now - at, bytes - had));
            let peak = rates.peak();
            if flow_collapsed(rate, peak, left) && !recovered(&recent, quick / 2, peak) {
                return Some((rate.max(1.0), true));
            }
        }
        let span = now - from;
        if warming && span >= STARTUP_WARMUP && bytes < ctx.head_limit / 2 {
            warming = false;
            from = now;
            base = bytes;
            continue;
        }
        if rates.last.is_none() && span >= EARLY_CHECK / 2 && midpoint.is_none() {
            midpoint = Some((span, bytes));
        }
        // İlk parça erken bittiyse kuyruk için gecikmeden karar ver.
        // İlk ölçümden sonra tek bir paket arası boşluğu kalıcı bir
        // yavaşlama sayma. Özellikle ilk aralığın devamı bir RTT sürebilir.
        if span < window && (rates.last.is_some() || bytes < ctx.head_limit) {
            continue;
        }
        let sample = (span, bytes.saturating_sub(base));
        let rate = StartupRates::rate(sample);
        let limit = ctx.limiter.as_ref().map_or(0, |l| l.rate_bps());
        window = AUTO_MEASURE.max(ctx.ttfb.min(Duration::from_secs(2)));
        if ctx.startup.compare() && rates.last.is_none() {
            let rising = midpoint.is_some_and(|(half, at)| {
                Startup::accelerating((half, at - base), (span - half, bytes - at))
            });
            // Kararlı ve yavaş akışta bağlantı başına sınır olasılığı
            // yüksek. İkinci ölçüm için tüm saniyeyi bekleme.
            if rate > 0.0 && !Startup::fast_stream(rate) && !rising {
                window = RAMP_CHECK.max(ctx.ttfb.min(window));
            }
        }
        let reference = if ctx.startup.compare() {
            // Sürekli düşüşte de deneme maliyeti, kalan süre, kullanıcı
            // sınırı ve öğrenilmiş tek bağlantı tercihi kontrol edilir.
            if let Some(speed) = rates.sustained_drop(sample, limit)
                && ctx
                    .startup
                    .can_recover_speed(Some(rates.stable), left, speed, ctx.ttfb, limit)
            {
                return Some((speed, false));
            }
            if let Some(speed) = rates.steady_rate(sample, limit)
                && ctx
                    .startup
                    .below_line(ctx.network.measured_line(), left, speed, ctx.ttfb)
            {
                return Some((speed, false));
            }
            rates.record_stable(sample, limit);
            rates.observe(sample)
        } else {
            let previous = rates.last.replace(sample).map_or(rate, StartupRates::rate);
            Some(previous.max(rate))
        };
        if let Some(speed) = reference
            && (ctx.startup.worth_expanding(left, speed, ctx.ttfb, limit)
                || (span >= AUTO_MEASURE
                    && ctx.startup.can_recover_speed(
                        ctx.recent_speed
                            .into_iter()
                            .chain((rates.stable > 0.0).then_some(rates.stable))
                            .reduce(f64::max),
                        left,
                        speed,
                        ctx.ttfb,
                        limit,
                    )))
        {
            return Some((speed, false));
        }
        if !ctx.startup.compare() && limit == 0 {
            return None;
        }
        warming = false;
        from = now;
        base = bytes;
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
            matches!(&*ctx.head.lock().unwrap(), Some((_, n)) if *n >= size && size <= ctx.head_limit)
        };
        let allowed = conns;
        let fan = self::first_round(ctx.fan, rounds);
        let small = fan.is_some() && ctx.sharing_small();
        let conns = match fan {
            Some((n, _)) if small => n,
            _ if whole => 1,
            _ => conns,
        };
        let ramping = !small
            && !ctx.limit_hit.load(Ordering::Relaxed)
            && ((ctx.ramp && conns > RAMP_START)
                || (conns == RAMP_START && ctx.auto_max.is_some()));
        let observe = rounds == 0 && conns > 1 && ctx.startup != Startup::Immediate;
        let compare = observe && ctx.startup.compare();
        let start = match ramping {
            _ if compare => 2,
            _ if small => fan.map_or(1, |(n, _)| n).min(conns),
            // Büyük dosya: hazır bağlantılar ilk işçilerindir, basamak onlar yüzünden küçülmez.
            _ if fan.is_some() => fan.map_or(1, |(n, _)| n).max(RAMP_START_FAR).min(conns),
            // Sunucu bu sayıyı daha önce kaldırdı: basamak beklenmez, ceza denetimi sürer.
            true if ctx.ttfb >= RAMP_FAR && ctx.ramp_jump => conns,
            true if ctx.ttfb >= RAMP_FAR => RAMP_START_FAR.min(conns),
            true => RAMP_START,
            false => conns,
        };
        let launch = if observe { 1 } else { start };
        ctx.running.store(launch, Ordering::SeqCst);
        let initial = {
            let mut p = ctx.planner.lock().unwrap();
            // Yoklama dosyanın başını getirdiyse o kısım ilk işçinin: istek beklemeden akar.
            let head = ctx.head.lock().unwrap().take();
            let head_seg = head.as_ref().and_then(|(_, n)| {
                // Tüm dosyayı taşıyan ilk yanıtı varsayımsal bir işçi için
                // bölme. Gerekirse Planner::next kalan işi ölçülen hızla böler.
                let shares = if compare && *n == p.size() {
                    launch
                } else {
                    start
                };
                let own = match fan {
                    Some((_, head)) if small => ((p.size() as f64 * head) as u64)
                        .next_multiple_of(4096)
                        .min(*n),
                    _ => p.head_share(ctx.head_limit, shares).min(*n),
                };
                p.reserve_head(own, start)
            });
            // Yoklama ilk işçiyi zaten meşgul eder. Kalan alanı yalnız boş
            // işçilere böl, fazladan parça ayırıp sonra geri bırakma.
            let own = usize::from(head_seg.is_some());
            // Sonra açılacak bağlantılar işi bunlardan böler ([`Planner::grow`]).
            let mut v = p.initial(launch - own);
            if let Some(h) = head_seg {
                *ctx.head.lock().unwrap() = head;
                v.insert(0, h);
            }
            v
        };
        let mut tasks: Vec<_> = (0..launch)
            .map(|i| spawn_worker(ctx, i, initial.get(i).copied()))
            .collect();
        let sample = if observe {
            sample_first(ctx, &tasks[0]).await
        } else {
            None
        };
        // Akışı çökerten yolda (kayıp) tek bir yeni bağlantı da çökebilir: basamak 4'ten.
        let start = match sample {
            Some((_, true)) => RAMP_START.min(conns),
            _ => start,
        };
        if let Some((rate, _)) = sample {
            // Başın sonuna bu arada gelinmiş olabilir. Yalnız boş alanı
            // dağıt; tamamı atanmışsa yeni işçi süren parçayı güvenle böler.
            let extra = {
                let mut p = ctx.planner.lock().unwrap();
                p.grow(rate);
                p.initial(start - 1)
            };
            ctx.running.fetch_add(start - 1, Ordering::SeqCst);
            tasks.extend((1..start).map(|i| spawn_worker(ctx, i, extra.get(i - 1).copied())));
        }
        let stunted = sample.is_some_and(|(_, stunted)| stunted);
        if stunted {
            ctx.lossy.store(true, Ordering::Relaxed);
        }
        let mut fresh = Vec::new();
        {
            let watch = refresh(ctx, &mut fresh);
            let steer = async {
                if tasks.len() == 1 && rounds == 0 {
                    guard_single(ctx, &mut tasks, allowed).await;
                }
                if compare && let Some((rate, _)) = sample {
                    ramp(ctx, &mut tasks, conns, Some(rate), stunted).await;
                } else if ramping && (!observe || sample.is_some()) {
                    ramp(ctx, &mut tasks, conns, None, stunted).await;
                }
            };
            tokio::pin!(watch, steer);
            tokio::select! {
                _ = &mut steer => {
                    // Tek akışta gözlenecek yeni bağlantı kalmadı.
                    if rounds == 0 && ctx.running.load(Ordering::SeqCst) > 1 {
                        watch.await;
                    }
                }
                _ = &mut watch, if rounds == 0 => steer.await,
            }
        }
        tasks.append(&mut fresh);
        let mut first_error = None;
        for mut t in tasks {
            loop {
                // Bütün baytlar yazıldıysa susan bir bağlantı ya da yeniden denemeden önce
                // bekleyen bir işçi indirmenin bitişini geciktirmez.
                let woken = ctx.wake.notified();
                tokio::pin!(woken);
                woken.as_mut().enable();
                if !t.is_finished() && ctx.planner.lock().unwrap().is_complete() {
                    t.abort();
                }
                tokio::select! {
                    r = &mut t => {
                        if let Ok(Err(e)) = r {
                            first_error.get_or_insert(e);
                        }
                        break;
                    }
                    _ = woken => {}
                }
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

/// Uzak sunucudan tek akışla inen dosya sustuysa (kayıptan sonra sunucunun beklemesi saniyelere
/// uzayabilir) kalan kısmı hazır bekleyen bağlantı ister. Akış toparlanırsa kendi payını
/// bitirir; toparlanmazsa payını kuyruk sigortası kurtarır.
async fn guard_single(
    ctx: &Ctx,
    tasks: &mut Vec<tokio::task::JoinHandle<Result<(), DownloadError>>>,
    allowed: usize,
) {
    // Yakın sunucuda hazır bağlantı yoktur; bodur akış orada da görülür ve yenileri açılır.
    let ready = !ctx.spares.lock().unwrap().is_empty();
    let more = match ctx.auto_max {
        Some(_) if !ctx.limit_hit.load(Ordering::Relaxed) => RAMP_START - 1,
        _ => RAMP_START.min(allowed).saturating_sub(1),
    };
    if !ready && (more == 0 || ctx.sources[0].if_range.is_none()) {
        return;
    }
    let limit = (ctx.rtt() * 3).max(Duration::from_millis(400)).as_millis() as u64;
    let mut flow = Flow::new(ctx.rtt());
    let mut growth = Growth::new(ctx.rtt());
    let line = ctx.network.line_speed();
    loop {
        tokio::select! {
            _ = tokio::time::sleep(HEDGE_POLL) => {}
            _ = ctx.wake.notified() => {}
        }
        if tasks[0].is_finished()
            || ctx.cancelled()
            || ctx.retried.load(Ordering::Relaxed) > 0
            || ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
            || ctx.planner.lock().unwrap().is_complete()
        {
            return;
        }
        let quiet = ctx
            .now_ms()
            .saturating_sub(ctx.last_any_ms.load(Ordering::Relaxed));
        let received = ctx.received.load(Ordering::Relaxed);
        let collapsed = flow.collapsed(received, Instant::now());
        if received == 0 {
            continue;
        }
        if collapsed.is_some_and(|got| ctx.short_tail(got)) {
            race_tail(ctx).await;
            return;
        }
        let left = ctx.planner.lock().unwrap().size().saturating_sub(received);
        if let Some(rate) = growth.stunted(received, left, line, Instant::now()) {
            // Bölünemeyecek kadar az iş kaldı: yeni işçiler boşta beklerdi.
            if ready && left <= HEDGE_MAX {
                race_tail(ctx).await;
                return;
            }
            ctx.lossy.store(true, Ordering::Relaxed);
            // Hazır bağlantıların hepsi işi paylaşır; her biri kendi yavaş başlangıcını yapar.
            let n = ctx.spares.lock().unwrap().len().max(more);
            ctx.planner.lock().unwrap().grow(rate);
            ctx.running.fetch_add(n, Ordering::SeqCst);
            tasks.extend((1..=n).map(|i| spawn_worker(ctx, i, None)));
            return;
        }
        if !ready {
            continue;
        }
        // Baştan beri ağır akan bağlantı da (kayıptan sonra penceresi küçük kalmış) beklenmez.
        let slow = slow_tail(
            Duration::from_millis(ctx.now_ms()),
            received,
            ctx.planner.lock().unwrap().size(),
        );
        if quiet < limit && !slow {
            continue;
        }
        let rest = {
            let mut p = ctx.planner.lock().unwrap();
            let Some(id) = p.segments().first().map(|s| s.id) else {
                return;
            };
            p.split_after(id, HEDGE_MAX / 4)
        };
        if let Some(rest) = rest {
            ctx.running.fetch_add(1, Ordering::SeqCst);
            tasks.push(spawn_worker(ctx, 1, Some(rest)));
        }
        return;
    }
}

/// Bodur akış: ilk pencerede paket yitiren gönderici yavaş başlangıçtan erken çıkar, tur başına
/// birkaç paketle sürünür ve saniyelerce hızlanmaz. Sağlıklı akış her gidiş dönüşte ikiye
/// katlanır; art arda turlar katlanmıyor ve küçük kalıyorsa beklemek boşunadır.
struct Growth {
    span: Duration,
    /// Tur sınırlarındaki toplam bayt; ilk veriyle başlar.
    marks: [u64; 3],
    last_rate: f64,
    at: Option<Instant>,
}

impl Growth {
    /// Bu gidişle en az bu kadar saniyelik iş kalmış olmalı.
    const WORTH: f64 = 1.2;

    fn new(rtt: Duration) -> Self {
        Self {
            // Tıkalı hatta ölçülen ilk yanıt gidiş dönüşü olduğundan uzun gösterir.
            span: rtt.clamp(Duration::from_millis(100), Duration::from_millis(250)),
            marks: [0; 3],
            last_rate: 0.0,
            at: None,
        }
    }

    /// Bodursa akışın hızı (bayt/sn). `line`: hattın bilinen hızı; onun yanında yavaş kalmayan
    /// akışa ve kısa sürede bitecek işe karışılmaz.
    fn stunted(&mut self, received: u64, left: u64, line: f64, now: Instant) -> Option<f64> {
        if received == 0 {
            return None;
        }
        let at = *self.at.get_or_insert(now);
        if self.marks[2] == 0 {
            self.marks[2] = received;
            return None;
        }
        if now.duration_since(at) < self.span {
            return None;
        }
        let span = now.duration_since(at);
        self.at = Some(now);
        let [oldest, before, current] = self.marks;
        self.marks = [before, current, received];
        let last = received.saturating_sub(current);
        let rate = last as f64 / span.as_secs_f64();
        let previous = std::mem::replace(&mut self.last_rate, rate);
        // Hızlı bağlantıda bir paket aralığı tek başına kalıcı kayıp sayılmaz.
        // Üç tam tur ölç, önceki tur da yavaşsa kurtarma bağlantılarını aç.
        if oldest == 0 || previous > line / 4.0 {
            return None;
        }
        // Veri tur başına bir küme hâlinde gelir ve tur, `span`'den uzun olabilir: tek pencere bir
        // kümeyi kaçırıp sağlıklı akışı durmuş gösterir. İki pencereye ise en az bir küme düşer ve
        // yavaş başlangıçta her küme o ana dek gelenin hepsinden büyüktür.
        let flat = u128::from(received) * 5 < u128::from(before) * 9;
        // Sıfır tur susmadır; onun kendi sınırları var.
        (last > 0 && flat && rate <= line / 8.0 && left as f64 >= rate * Self::WORTH)
            .then_some(rate)
    }
}

/// Yolda kısa süren yoğun kayıp aynı anda açılan bağlantıların hepsini bodur bırakabilir. Eski
/// bağlantı kaybı saniyelerce unutmaz, yenisi temiz başlar: toplam hız da büyümüyorsa bir kez
/// birkaç taze bağlantı açılır. Sürenler kesilmez; taze olan işi onlardan böler.
async fn refresh(ctx: &Ctx, fresh: &mut Vec<tokio::task::JoinHandle<Result<(), DownloadError>>>) {
    if ctx.auto_max.is_none()
        || ctx.ttfb < RAMP_FAR
        || ctx.sources.len() != 1
        || ctx.sources[0].if_range.is_none()
    {
        return;
    }
    let line = ctx.network.line_speed();
    let mut began: Option<Instant> = None;
    // Yalnız açılanlardan sonra gelen veri sayılır: önceki akışın getirdiği, büyümeyi gizler.
    let mut growth: Option<(Growth, u64)> = None;
    loop {
        // Denetimle bekleyiş arasında biten dosya bir yoklama aralığı kadar bekletilmez.
        let woken = ctx.wake.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();
        let have = ctx.running.load(Ordering::SeqCst);
        if ctx.cancelled()
            || have == 0
            || ctx.limit_hit.load(Ordering::Relaxed)
            || ctx.sole.load(Ordering::Relaxed)
            || ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
            || ctx.planner.lock().unwrap().is_complete()
        {
            return;
        }
        if have > 1 {
            let spent = began.get_or_insert_with(Instant::now).elapsed();
            if spent > REFRESH_WATCH {
                return;
            }
            // Ölçüm, açılanlar da veri alırken başlar.
            let settled = ctx.live.load(Ordering::SeqCst) >= have
                || spent >= ctx.ttfb.max(Duration::from_millis(400));
            if settled || growth.is_some() {
                let received = ctx.received.load(Ordering::Relaxed);
                let left = ctx.planner.lock().unwrap().size().saturating_sub(received);
                let (growth, base) =
                    growth.get_or_insert_with(|| (Growth::new(ctx.rtt()), received));
                let stunted = growth.stunted(received - *base, left, line, Instant::now());
                if let Some(rate) = stunted {
                    ctx.lossy.store(true, Ordering::Relaxed);
                    ctx.planner.lock().unwrap().relieve(rate / have as f64);
                    let n = REFRESH_TOTAL.saturating_sub(have).max(REFRESH);
                    ctx.running.fetch_add(n, Ordering::SeqCst);
                    fresh.extend((have..have + n).map(|i| spawn_worker(ctx, i, None)));
                    return;
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(RAMP_POLL) => {}
            _ = woken => {}
        }
    }
}

/// Akışın son gidiş dönüşte getirdiği veri; eskisinin yanında çok azsa hız çökmüştür.
struct Flow {
    span: Duration,
    seen: std::collections::VecDeque<(Instant, u64)>,
    best: u64,
}

impl Flow {
    fn new(rtt: Duration) -> Self {
        Self {
            // Yavaş başlangıçta turlar arasında bir gidiş dönüşe yakın sessizlik olağandır.
            // Yakında TCP kaybı ~200 ms'de kendisi yeniler; o duraklama çökme değildir.
            span: (rtt * 5 / 4).max(Duration::from_millis(250)),
            seen: [(Instant::now(), 0)].into(),
            best: 0,
        }
    }

    /// Kayıptan sonra gönderici yeniden tek paketten başlar: saniyede megabaytlar akarken tur
    /// başına birkaç KB'a düşer. Çöktüyse son turda gelen bayt.
    fn collapsed(&mut self, received: u64, now: Instant) -> Option<u64> {
        self.seen.push_back((now, received));
        while self.seen.len() > 2 && now.duration_since(self.seen[1].0) >= self.span {
            self.seen.pop_front();
        }
        let (at, before) = self.seen[0];
        if now.duration_since(at) < self.span {
            return None;
        }
        let got = received.saturating_sub(before);
        self.best = self.best.max(got);
        (self.best >= 16 * FIRST_WINDOW && got <= self.best / 16 && got <= 2 * FIRST_WINDOW)
            .then_some(got)
    }
}

/// Tek akışın çöken kısa kuyruğunu hazır bağlantılar parça parça ikinci kez ister; asıl akış da
/// sürer, önce bitiren yazılır. Parçalar bellekte toplanır, eksiksiz değilse hiçbiri yazılmaz.
async fn race_tail(ctx: &Ctx) {
    let spares = std::mem::take(&mut *ctx.spares.lock().unwrap());
    let Some((seg, from, end)) = ctx.planner.lock().unwrap().tails(HEDGE_MAX).pop() else {
        return;
    };
    let src = &ctx.sources[0];
    let Some(tag) = src.if_range.as_deref() else {
        return;
    };
    let n = (spares.len() as u64).min((end - from).div_ceil(FIRST_WINDOW));
    let part = (end - from).div_ceil(n.max(1));
    let jobs = futures_util::future::try_join_all(spares.into_iter().zip(0..n).map(
        |(spare, i)| async move {
            let Ok(Some(spare)) = spare.await else {
                return Err(String::new());
            };
            let (a, b) = (from + i * part, (from + (i + 1) * part).min(end));
            let http = ctx.http.with_spare(spare);
            let bytes = get_range(&http, &src.url, &src.headers, Some(tag), (a, b)).await?;
            (bytes.len() as u64 == b - a)
                .then_some(bytes)
                .ok_or_else(String::new)
        },
    ));
    tokio::pin!(jobs);
    let parts = loop {
        tokio::select! {
            r = &mut jobs => break r,
            _ = ctx.wake.notified() => {}
            _ = tokio::time::sleep(CANCEL_POLL) => {}
        }
        // Asıl akış toparlandı ya da indirme durdu: ikinci yanıtlar bırakılır.
        if ctx.cancelled() || ctx.planner.lock().unwrap().remaining(seg).is_none() {
            return;
        }
    };
    if let Ok(parts) = parts {
        commit_tail(ctx, seg, from, end, &parts.concat());
    }
}

/// İkinci kez istenen kuyruğu, asıl bağlantının henüz almadığı yerinden sonuna dek yazar.
fn commit_tail(ctx: &Ctx, seg: SegId, from: u64, end: u64, bytes: &[u8]) -> bool {
    ctx.received
        .fetch_add(bytes.len() as u64, Ordering::Relaxed);
    if let Some(l) = &ctx.limiter {
        l.reserve(bytes.len());
    }
    if bytes.len() as u64 != end - from {
        return false;
    }
    let Some(acc) = ctx.planner.lock().unwrap().rescue(seg, end) else {
        return false;
    };
    let at = (acc.offset - from) as usize;
    let written = ctx.part.write_at(&bytes[at..], acc.offset);
    ctx.planner
        .lock()
        .unwrap()
        .finish_write(acc, written.is_ok());
    if let Some(ready) = &ctx.hash_ready {
        ready.notify_one();
    }
    ctx.retried.fetch_add(1, Ordering::Relaxed);
    ctx.wake.notify_waiters();
    true
}

/// Okuyucuyu yeni bir denemeye geçmeden önce durdur ve bekle.
async fn with_prefix_hash<T>(
    job: impl std::future::Future<Output = T>,
    path: &std::path::Path,
    ready: &tokio::sync::Notify,
    written: impl Fn() -> u64,
) -> (T, Option<checksum::PrefixHash>) {
    let (done, stop) = tokio::sync::oneshot::channel();
    tokio::join!(
        async {
            let result = job.await;
            let _ = done.send(());
            result
        },
        hash_during_transfer(path, ready, written, stop)
    )
}

/// Tek okuyucu, en fazla 1 MiB tampon. Boşta ağ beklerken disk iş parçacığı
/// tutmaz. Arka planda okuma başarısız olursa normal tam dosya denetimi yapılır.
async fn hash_during_transfer(
    path: &std::path::Path,
    ready: &tokio::sync::Notify,
    written: impl Fn() -> u64,
    mut stop: tokio::sync::oneshot::Receiver<()>,
) -> Option<checksum::PrefixHash> {
    let mut state: Option<checksum::PrefixHash> = None;
    let mut pos = 0;
    loop {
        if stop.try_recv().is_ok() {
            return state;
        }
        let end = written();
        if end.saturating_sub(pos) < 1 << 20 {
            tokio::select! {
                _ = &mut stop => return state,
                _ = ready.notified() => {}
            }
            continue;
        }
        // İptal edilirse uzun bir kuyruk okuması yüzünden beklenmesin.
        let to = end.min(pos + (32 << 20));
        let path = path.to_owned();
        state = tokio::task::spawn_blocking(move || {
            let mut hash = match state {
                Some(hash) => hash,
                None => checksum::PrefixHash::open(&path).ok()?,
            };
            hash.advance(to).ok()?;
            Some(hash)
        })
        .await
        .ok()
        .flatten();
        state.as_ref()?;
        pos = to;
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

/// Yeni TCP bağlantıları kurup hızlarını ölçmek zaman alır. Dört bağlantıyla
/// başlayan HTTP/2 indirmesinde sırf denemek için süren istekleri bölmeyelim.
/// %25 hız artışı kalan sürenin %20'sini kazandırır. Bu kazanç ölçüm süresini
/// karşılamalı ve denemeden sonra da iş kalmalı.
fn h2_trial_worthwhile(remaining_secs: f64, ttfb: Duration, settle: Duration) -> bool {
    let trial_secs = (ttfb + settle + AUTO_MEASURE).as_secs_f64();
    let saving = (remaining_secs - AUTO_MIN_LEFT) * (1.0 - 1.0 / AUTO_GAIN);
    saving >= trial_secs
}

fn trial_settle(ttfb: Duration) -> Duration {
    (ttfb * 5).clamp(Duration::from_millis(500), Duration::from_secs(2))
}

/// İlk denemeden sonra hat koşulları değişebilir. Bir hızlı patlama
/// veya bir yavaş aralık yeniden denemeye yetmez. İki tam pencereyi
/// önceki iki pencerenin birlikte gördüğü hızla karşılaştır.
#[derive(Default)]
struct SustainedRate {
    last: Option<f64>,
    best: f64,
}
impl SustainedRate {
    fn retry(&mut self, rate: f64, left: u64) -> Option<f64> {
        let prev = self.last.replace(rate)?;
        self.best = self.best.max(prev.min(rate));
        let current = prev.max(rate);
        (current > 0.0
            && current < self.best * 0.60
            && left >= 64 << 20
            && left as f64 >= current * 12.0)
            .then_some(current)
    }
}

/// Hız, az önceki iyi hızın çok altına indi ve bu gidişle kalan iş yeni bir bağlantının
/// kurulmasına değecek kadar uzun sürecek.
fn flow_collapsed(rate: f64, peak: f64, left: u64) -> bool {
    peak > 0.0 && rate < peak * FLOW_COLLAPSED && left as f64 >= rate * AUTO_MIN_LEFT
}

/// Büyük indirmede ikinci deneme yalnızca açık bir ilk akışta yapılır. Çöken akışta
/// ([`flow_collapsed`], dayanak `peak`) dosya küçük de olsa yapılır; `big` değilse yalnız o.
/// Düşüş sırasında bağlantı kopmuşsa kurtarmayı normal yeniden denemeye bırak.
async fn recovery_rate(
    ctx: &Ctx,
    tasks: &[tokio::task::JoinHandle<Result<(), DownloadError>>],
    mut peak: f64,
    big: bool,
) -> Option<f64> {
    let mut history = SustainedRate::default();
    let mut second: Option<(Instant, u64)> = None;
    let mut sample = None;
    loop {
        tokio::select! {
            _=tokio::time::sleep(Duration::from_millis(200))=>{},
            _=ctx.wake.notified()=>{}
        }
        if ctx.cancel.load(Ordering::Relaxed)
            || ctx.limit_hit.load(Ordering::SeqCst)
            || ctx.sole.load(Ordering::SeqCst)
            || tasks.iter().all(|t| t.is_finished())
            || ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
            || ctx.retried.load(Ordering::Relaxed) > 0
            || ctx.reopens.load(Ordering::Relaxed) > 0
        {
            return None;
        }
        let left = {
            let plan = ctx.planner.lock().unwrap();
            plan.size().saturating_sub(plan.done_bytes())
        };
        if left < 1 << 20 {
            return None;
        }
        if ctx.running.load(Ordering::SeqCst) != 1 || ctx.live.load(Ordering::SeqCst) != 1 {
            sample = None;
            second = None;
            history = SustainedRate::default();
            continue;
        }
        let now = Instant::now();
        let total = ctx.received.load(Ordering::Relaxed);
        let (from, base) = *second.get_or_insert((now, total));
        if now - from >= AUTO_MEASURE {
            let speed = total.saturating_sub(base) as f64 / (now - from).as_secs_f64();
            if ctx.trickling() && flow_collapsed(speed, peak, left) {
                // Sıfır hız "ölçülmedi" demektir.
                return Some(speed.max(1.0));
            }
            peak = peak.max(speed);
            second = Some((now, total));
        }
        let (start, bytes) = *sample.get_or_insert((now, total));
        let elapsed = now - start;
        if elapsed >= 2 * AUTO_MEASURE {
            let speed = total.saturating_sub(bytes) as f64 / elapsed.as_secs_f64();
            if big && let Some(rate) = history.retry(speed, left) {
                return Some(rate);
            }
            sample = Some((now, total));
        }
    }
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
    conns: usize,
    first_rate: Option<f64>,
    stunted: bool,
) {
    let start = tasks.len();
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
    let settle = trial_settle(ctx.ttfb);
    // Dört bağlantı zaten ilk basamakta. Doğrudan otomatik kipin hız ölçümüyle başla.
    let mut phase = if let Some(base) = first_rate.filter(|r| *r > 0.0) {
        Phase::Trial {
            prev: 1,
            base,
            at: Instant::now(),
            early: false,
        }
    } else if conns == RAMP_START || first_rate.is_some() {
        Phase::Base
    } else {
        Phase::Reference
    };
    let mut spawned = start;
    let mut retried_slowdown = false;
    let mut level = conns;
    let mut reference: f64 = 0.0;
    // Tek bağlantının hızı: ilk örnek ve ölçülen değer.
    let mut alone: Option<(Instant, u64)> = None;
    let mut single: f64 = 0.0;
    let mut connecting_rate: f64 = 0.0;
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
                if now - t >= EARLY_CHECK {
                    connecting_rate = single;
                }
            }
        }
        // Ölçüm, hedef sayıdaki bağlantıların hepsi veri alır olunca başlar.
        let ready = match phase {
            Phase::Down { .. } => ctx.running.load(Ordering::SeqCst) <= level,
            Phase::Trial { prev: 1, .. } if retried_slowdown => {
                ctx.live.load(Ordering::SeqCst) >= 2
            }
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
                let max = ctx.auto_max.unwrap_or(conns);
                let left = {
                    let p = ctx.planner.lock().unwrap();
                    p.size() - p.done_bytes()
                };
                if have >= max || rate <= 0.0 || (left as f64) < rate * AUTO_MIN_LEFT {
                    return;
                }
                if have == RAMP_START {
                    if rate < single * AUTO_GAIN {
                        ctx.report.lock().unwrap().best = Some(have);
                        return;
                    }
                    if !h2_trial_worthwhile(left as f64 / rate, ctx.ttfb, settle) {
                        return;
                    }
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
                if ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0) {
                    // Kullanıcı ölçüm sırasında sınır koydu. Sunucuya bu
                    // kısıtlı hızı öğretmeden deneme öncesi sayıya dön.
                    ctx.end_trial(prev);
                    return;
                }
                // İkinci bağlantı henüz veri almamışken görülen hız da
                // ilkine aittir. TCP'nin hızlanmasını denemeye yazma.
                let base = if prev == 1 {
                    base.max(connecting_rate)
                } else {
                    base
                };
                if rate >= base * AUTO_GAIN {
                    ctx.report.lock().unwrap().best = Some(ctx.running.load(Ordering::SeqCst));
                    phase = Phase::Base;
                    continue;
                }
                // Tek başına kalacak akış kaybın ezdiği akıştır: ötekiler kesilirse dosyayı saniyelerce
                // o sürükler. Ölçüm sunucuyu değil yolu gösterdi; sayı da öğrenilmez.
                if prev == 1 && stunted && rate <= ctx.network.line_speed() / 8.0 {
                    return;
                }
                // Fazlası işe yaramadı: eklenenler çekilir, sunucu boşuna meşgul edilmez.
                ctx.report.lock().unwrap().best = Some(prev);
                // Uzak sunucuda akan bağlantıyı kesmek pahalıdır: yoldaki veri atılır, kalanı
                // yeniden hızlanan bağlantılar taşır (gcc 92 MB: 10 → 3 MB/sn). Zararı
                // görülmediyse eklenenler işlerini bitirir; öğrenilen sayı yine `prev`'dir.
                if prev > 1 && ctx.ttfb >= RAMP_FAR && !ctx.multiplexed && rate >= base * 0.9 {
                    return;
                }
                ctx.end_trial(prev);
                let size = ctx.planner.lock().unwrap().size();
                // Deneme kendi başına hızı çökertmişse yalnız akış ondan sonra da çökükse.
                let big = size >= 128 << 20
                    && rate >= base * RAMP_WORSE
                    && matches!(
                        ctx.startup,
                        Startup::Compare {
                            preferred_one: false
                        }
                    );
                if prev == 1
                    && !retried_slowdown
                    && ctx.startup.compare()
                    && let Some(slower) = recovery_rate(ctx, tasks, base.max(rate), big).await
                {
                    retried_slowdown = true;
                    connecting_rate = 0.0;
                    samples.clear();
                    ctx.cap.store(usize::MAX, Ordering::SeqCst);
                    spawn_up_to(tasks, &mut spawned, RAMP_START.min(conns), slower);
                    phase = Phase::Trial {
                        prev: 1,
                        base: slower,
                        at: Instant::now(),
                        early: false,
                    };
                    continue;
                }
                // Tek örnekte düşen hız kalıcı bir sunucu sınırı değildir.
                // Açık retler (429/503) işçinin kendi yolunda öğrenilir.
                if prev > 1 && rate < base * RAMP_WORSE {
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
        let spare = (i > 0)
            .then(|| ctx.spares.lock().unwrap().pop_front())
            .flatten();
        if let Some(spare) = spare {
            ctx.on_spare = true;
            match spare.await {
                Ok(Some(c)) => ctx.http = ctx.http.with_spare(c),
                // Kurulamadı: küçük dosyada payı ilk yanıt getirir.
                _ if ctx.sharing_small() => {
                    if let Some(a) = first {
                        ctx.planner.lock().unwrap().abort(a.seg);
                    }
                    ctx.running.fetch_sub(1, Ordering::SeqCst);
                    ctx.wake.notify_waiters();
                    return Ok(());
                }
                _ => {
                    if let Ok(c) = ctx.network.client_stepwise(&ctx.trusted_certs) {
                        ctx.http = ctx.http.with_tcp(c);
                    }
                }
            }
        } else if i > 0 && !(i == 1 && ctx.share_h2) {
            // Ayarlar başta denetlendi; burada kurulamazsa ortak istemciyle devam edilir.
            if let Ok(c) = ctx.network.client_stepwise(&ctx.trusted_certs) {
                ctx.http = ctx.http.with_tcp(c);
            }
        }
        worker(ctx, i, first).await
    })
}

/// Boş bağlantılar yalnızca ilk turda vardır.
fn first_round(fan: Option<(usize, f64)>, rounds: usize) -> Option<(usize, f64)> {
    fan.filter(|_| rounds == 0)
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

async fn worker(
    mut ctx: Ctx,
    index: usize,
    mut next: Option<Assignment>,
) -> Result<(), DownloadError> {
    let mut failures = 0usize;
    // Son isteği sorunsuz bitti: bağlantısı açık ve hızlanmış.
    let mut warm = false;
    // Son işteki hızı (bayt/sn).
    let mut own = 0.0f64;
    let mut running = Running {
        n: ctx.running.clone(),
        retired: false,
    };
    loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        if ctx.over_cap()
            && !ctx.outpaces(own)
            && running.try_retire(ctx.cap.load(Ordering::SeqCst))
        {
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
                    let rate = |id| rates.get(&id).copied().unwrap_or(0.0);
                    let a = if warm {
                        p.next_open(ctx.rtt().as_secs_f64(), own, rate)
                    } else {
                        p.next(rate)
                    };
                    (a, !p.is_complete() && p.active_segments() > 0)
                };
                match asg {
                    Some(a) => a,
                    // Bölünecek iş henüz yok ama segmentler sürüyor: hızlar ölçülünce tekrar bak.
                    None if waiting => {
                        if warm && hedge_tail(&ctx, index).await {
                            continue;
                        }
                        let poll = if warm { HEDGE_POLL } else { IDLE_POLL };
                        tokio::select! {
                            _ = tokio::time::sleep(poll) => {}
                            _ = ctx.wake.notified() => {}
                        }
                        continue;
                    }
                    None => return Ok(()),
                }
            }
        };
        let source = ctx.pick(index);
        let from_start = asg.start == 0;
        // Açık duran yanıt yeni parçalara geçebilir: yarım kalırsa son parçası bırakılır.
        let mut seg = asg.seg;
        let got = AtomicU64::new(0);
        let asked = Instant::now();
        // Yarıda kalan istek bağlantıyı kapatır; ancak bitince yeniden saklanır.
        let before = ctx
            .finished
            .lock()
            .unwrap()
            .remove(&index)
            .map_or(0, |f| f.carried);
        let mut result = fetch(&ctx, source, asg, &mut seg, &got).await;
        // Boş bağlantı istekten önce kapanmış ya da sunucu paylaşımı istemiyor olabilir. Küçük
        // dosyada ilk yanıt zaten hepsini taşıyor; büyükte bir kez yeni bağlantıyla denenir.
        if std::mem::take(&mut ctx.on_spare) && got.load(Ordering::Relaxed) == 0 {
            result = match result {
                Err(Fail::Error(e, _)) if ctx.sharing_small() && !ctx.cancelled() => {
                    Err(Fail::Refused(e))
                }
                Err(Fail::Error(DownloadError::Network(..), _)) if !ctx.cancelled() => {
                    Err(Fail::Reopen)
                }
                r => r,
            };
        }
        if result.is_err() {
            ctx.planner.lock().unwrap().abort(seg);
            ctx.rates.lock().unwrap().remove(&seg);
        }
        // HTTP/1.1'de yanıtı yarıda bırakılan bağlantı kapanır: dosyanın tamamını isteyen ilk
        // yanıt ve sonu başkasına verilen parçalar.
        let cut = ctx.planner.lock().unwrap().was_cut(seg);
        let whole = index == 0 && from_start;
        let open = result.is_ok() && (ctx.multiplexed || !(whole || cut));
        if index > 0 && open {
            ctx.finished.lock().unwrap().insert(
                index,
                Finished {
                    client: ctx.http.tcp.clone(),
                    stash: ctx.http.stash.clone(),
                    carried: before + got.load(Ordering::Relaxed),
                    at: Instant::now(),
                },
            );
        }
        ctx.wake.notify_waiters();
        // Sınır: işçi çekilir, işi diğerlerine kalır; canlı akış zirvesi sınır olarak öğrenilir.
        if matches!(result, Err(Fail::Limit(..))) && running.try_retire(1) {
            ctx.hit_limit();
            return Ok(());
        }
        warm = open;
        // Kısa parçada isteğin gidiş dönüşü ağır basar; ölçülmüş hız birden unutulmaz.
        let speed = got.load(Ordering::Relaxed) as f64 / asked.elapsed().as_secs_f64().max(1e-3);
        own = speed.max(own * 0.7);
        match result {
            Ok(()) => failures = 0,
            Err(Fail::Reopen | Fail::Shed) => {}
            Err(Fail::Refused(e)) => {
                if !running.try_retire(1) {
                    return Err(e);
                }
                if ctx.wait_for_range.load(Ordering::SeqCst) {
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

/// Kuyruk sigortası. Atanacak iş kalmadı ve bir segmentin son parçası, ağ bir gidiş dönüşte
/// getirebilecekken susuyor (son paketin kaybı saniyelere mal olabilir). Boştaki açık bağlantı
/// kalan aralığı yeniden ister; önce hangisi gelirse o yazılır. Yanıt bellekte toplanır ve tam
/// doğrulanmadan diske dokunmaz; dosya başına fazladan en çok birkaç yüz KB iner.
async fn hedge_tail(ctx: &Ctx, index: usize) -> bool {
    if ctx.limit_hit.load(Ordering::Relaxed)
        || ctx.sources.len() != 1
        || ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
    {
        return false;
    }
    let rtt = ctx.rtt();
    // Yavaş başlangıçta turlar arasında bir gidiş dönüşe yakın sessizlik olağandır.
    // Yakında TCP kaybı en geç ~200 ms'de kendisi yeniler; daha erken davranmak boşa trafiktir.
    let quiet_for = (rtt * 5 / 4).max(HEDGE_QUIET).as_millis() as u64;
    let Some((seg, from, end)) = ({
        let (tails, size) = {
            let p = ctx.planner.lock().unwrap();
            (p.tails(HEDGE_MAX), p.size())
        };
        let seen = ctx.seg_seen.lock().unwrap();
        let mut hedged = ctx.hedged.lock().unwrap();
        let now = ctx.now_ms();
        let mut pace = ctx.pace.lock().unwrap();
        let span = (rtt * 4).max(Duration::from_millis(500)).as_millis() as u64;
        let found = tails.into_iter().find(|&(id, pos, end)| {
            if hedged.contains(&id) {
                return false;
            }
            // İsteği ya da yanıtı yolda kaybolmuş parça: hiç veri gelmediği için bölünemez, sahibi
            // de saniyelerce bekler.
            // Kayıp görülmediyse yanıtsızlık sunucunun bağlantı sınırıdır (OVH) ve öğrenilmelidir.
            if !seen.contains_key(&id) && ctx.lossy.load(Ordering::Relaxed) {
                let (at, _) = *pace.entry(id).or_insert((now, pos));
                return now.saturating_sub(at) >= span * 3 / 2;
            }
            // Yavaş ama düzenli akan bağlantının olağan aralığı susma değildir.
            if seen
                .get(&id)
                .is_some_and(|(at, gap)| now.saturating_sub(*at) >= quiet_for.max(gap * 3 / 2))
            {
                return true;
            }
            // Damla damla akan son parça: bu gidişle bir ölçüm süresinden uzun sürecekse yarışılır.
            let (at, from) = *pace.entry(id).or_insert((now, pos));
            let took = now.saturating_sub(at);
            if took < span {
                return false;
            }
            pace.insert(id, (now, pos));
            let left = end - pos;
            let slow = left.saturating_mul(took) > (pos - from).saturating_mul(2 * span);
            let raced = ctx.raced.load(Ordering::Relaxed);
            // `hedged` kilidi tutulurken: bütçe iki işçiye birden verilmez.
            let allowed = slow && raced + left <= size / 200;
            if allowed {
                ctx.raced.store(raced + left, Ordering::Relaxed);
            }
            allowed
        });
        if let Some((id, ..)) = found {
            hedged.push(id);
        }
        found
    }) else {
        return false;
    };
    let src = &ctx.sources[ctx.pick(index)];
    let Some(tag) = src.if_range.as_deref() else {
        return false;
    };
    let mine = ctx.finished.lock().unwrap().remove(&index);
    let job = get_range(&ctx.http, &src.url, &src.headers, Some(tag), (from, end));
    tokio::pin!(job);
    let asked = Instant::now();
    let bytes = loop {
        tokio::select! {
            r = &mut job => break r,
            _ = ctx.wake.notified() => {}
            _ = tokio::time::sleep(CANCEL_POLL) => {}
        }
        // Kurtarma isteği de kayba uğrayabilir: bağlantı başka işe döner.
        if asked.elapsed() >= HEDGE_LIMIT {
            return false;
        }
        // Asıl bağlantı toparlandı ya da indirme durdu: ikinci yanıt bırakılır.
        if ctx.cancelled() || ctx.planner.lock().unwrap().remaining(seg).is_none() {
            return false;
        }
    };
    bytes.is_ok_and(|bytes| {
        if let Some(mut f) = mine {
            f.carried += bytes.len() as u64;
            f.at = Instant::now();
            ctx.finished.lock().unwrap().insert(index, f);
        }
        commit_tail(ctx, seg, from, end, &bytes)
    })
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
    while at < end && !ctx.cancel.load(Ordering::Relaxed) && !ctx.shed_stream(true) {
        {
            let mut p = ctx.planner.lock().unwrap();
            if let Some(a) = p.take_at(at, end) {
                return Some(a);
            }
            if ctx.sharing_small()
                && let Some(a) = p.take_unstarted(at, end)
            {
                return Some(a);
            }
        }
        if !ctx.wait_for_range.load(Ordering::SeqCst) || from.elapsed() >= FIRST_BYTE_LIMIT {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(RAMP_POLL) => {}
            _ = ctx.wake.notified() => {}
        }
    }
    None
}

// Yalnız hızlı, doğrulanabilir ilk akış için daha kısa sessizlik eşiği.
// Bir kez yeniden açıldıktan sonra standart beklemeler geçerlidir.
fn fast_idle_window(ttfb: Duration, gap: Duration) -> Duration {
    Duration::from_millis(750)
        .max(ttfb.saturating_mul(8))
        .max(gap.saturating_mul(8))
}

async fn fetch(
    ctx: &Ctx,
    si: usize,
    asg: Assignment,
    seg: &mut SegId,
    total: &AtomicU64,
) -> Result<(), Fail> {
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
        // Karar bu isteğe aittir. Başka işçi kip değiştirirse yoldaki yanıt yine denetlenir.
        let local_tag = src
            .if_range
            .as_deref()
            .filter(|_| src.check_etag.load(Ordering::Relaxed));
        if local_tag.is_none()
            && let Some(v) = &src.if_range
        {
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
            if let Some(expected) = local_tag {
                let mut tags = resp.headers().get_all(header::ETAG).iter();
                let Some(tag) = tags.next() else {
                    // Gövdeyi yazmadan koşullu isteğe dön. Bu kaynağın diğer istekleri de
                    // bundan sonra sunucuda doğrulanır.
                    src.check_etag.store(false, Ordering::Relaxed);
                    return Err(Fail::Reopen);
                };
                if tag.as_bytes() != expected.as_bytes() || tags.next().is_some() {
                    return Err(DownloadError::Changed.into());
                }
            } else if ctx.whole_shared {
                // If-Range ile gelen 206 etiket içermeyebilir. Varsa aynı olmalı.
                let mut tags = resp.headers().get_all(header::ETAG).iter();
                if tags.next().is_some_and(|tag| {
                    Some(tag.as_bytes()) != src.if_range.as_deref().map(str::as_bytes)
                }) || tags.next().is_some()
                {
                    return Err(DownloadError::Changed.into());
                }
            }
            if local_tag.is_some() || ctx.whole_shared {
                if resp.url() != &src.url
                    || total_from_range(&resp) != Some(ctx.planner.lock().unwrap().size())
                {
                    return Err(DownloadError::Changed.into());
                }
                if resp.headers().get_all(header::CONTENT_RANGE).iter().count() != 1
                    || content_range(&resp) != Some((asg.start, asg.end - 1))
                    || resp
                        .content_length()
                        .is_some_and(|n| n != asg.end - asg.start)
                    || packing(&resp).is_some()
                {
                    return Err(DownloadError::BadRange.into());
                }
            }
            ctx.wait_for_range.store(false, Ordering::SeqCst);
            let mut report = ctx.report.lock().unwrap();
            report.unconfirmed = false;
            if ctx.whole_shared {
                report.ranges = Some(true);
            }
        }
        resp
    };
    let _live = (!src.mirror).then(|| Live::new(ctx));

    let requested = Instant::now();
    let mut first_byte: Option<(Instant, u64)> = None;
    let mut got = 0u64;
    let mut longest_gap = Duration::ZERO;
    let mut last = requested;
    let mut last_slow_check = requested;
    let mut last_rate: Option<Instant> = None;
    let mut stream = resp.bytes_stream();
    // Her ağ bloğu için ayrı zamanlayıcı kurma. Gelen veri öncelikli,
    // sessizlik süresi en son tamamlanan yazmadan itibaren hesaplanır.
    let poll = tokio::time::sleep(STREAM_POLL);
    tokio::pin!(poll);
    loop {
        let item = tokio::select! {
            biased;
            item = stream.next() => item,
            _ = &mut poll => {
                poll.as_mut().reset(tokio::time::Instant::now() + STREAM_POLL);
                if ctx.cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused.into());
                }
                if ctx.shed_stream(open_to.is_some()) {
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
                    let fast_idle = quiet >= fast_idle_window(ctx.ttfb, longest_gap)
                        && open_to.is_some()
                        && got >= AUTO_HEAD
                        && ctx.startup.compare()
                        && src.check_etag.load(Ordering::Relaxed)
                        && src.if_range.as_deref().is_some_and(usable_in_if_range)
                        && ctx.running.load(Ordering::SeqCst) == 1
                        && ctx.retried.load(Ordering::Relaxed) == 0
                        && ctx.reopens.load(Ordering::Relaxed) == 0
                        && !ctx.limit_hit.load(Ordering::SeqCst)
                        && !ctx.sole.load(Ordering::SeqCst)
                        && !ctx.limiter.as_ref().is_some_and(|l| l.rate_bps() > 0)
                        && Startup::fast_stream(got as f64 /
                            last.saturating_duration_since(requested).as_secs_f64().max(0.001));
                    if !fast_idle {
                        continue;
                    }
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
            total.store(got, Ordering::Relaxed);
            let mut piece = piece;
            let done = loop {
                let acc = ctx
                    .planner
                    .lock()
                    .unwrap()
                    .begin_write(*seg, piece.len() as u64);
                if acc.len > 0 {
                    let result = ctx.part.write_at(&piece[..acc.len as usize], acc.offset);
                    ctx.planner
                        .lock()
                        .unwrap()
                        .finish_write(acc, result.is_ok());
                    result.map_err(|e| Fail::Error(e.into(), None))?;
                    // notify_one izin saklar. Okuyucu aradaki bildirimler
                    // birleşse de uyandığında tüm bitişik yazıları görür.
                    if let Some(ready) = &ctx.hash_ready
                        && (acc.stop || acc.offset >> 20 != (acc.offset + acc.len) >> 20)
                    {
                        ready.notify_one();
                    }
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
        let now_ms = ctx.now_ms();
        ctx.last_any_ms.store(now_ms, Ordering::Relaxed);
        if !stopped {
            ctx.seg_seen
                .lock()
                .unwrap()
                .insert(*seg, (now_ms, longest_gap.as_millis() as u64));
        }
        // Hız ilk bayttan itibaren ve en az RATE_WINDOW sonra bildirilir; ilk yanıt gecikmesi
        // hızı düşük gösterip gereksiz bölmeye yol açmasın.
        let (t0, base) = *first_byte.get_or_insert((last, got));
        let span = last.saturating_duration_since(t0);
        let own = (got - base) as f64 / span.as_secs_f64().max(1e-3);
        // Ortak hız tablosu en çok RATE_PUBLISH'te bir güncellenir: her parçada kilit almak
        // hızlı bağlantıda 16 işçiyi aynı kilitte sıraya sokuyordu.
        if span >= RATE_WINDOW
            && last_rate.is_none_or(|t| last.saturating_duration_since(t) >= RATE_PUBLISH)
        {
            last_rate = Some(last);
            ctx.rates.lock().unwrap().insert(*seg, own);
        }
        if stopped {
            ctx.rates.lock().unwrap().remove(seg);
            src.fails.store(0, Ordering::Relaxed);
            if span >= RATE_WINDOW {
                let mut r = ctx.recent.lock().unwrap();
                r.push_back((last, own));
                while r.len() > 16 {
                    r.pop_front();
                }
            }
            return Ok(());
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Paused.into());
        }
        if ctx.shed_stream(open_to.is_some()) {
            return Err(Fail::Shed);
        }
        // Diğerlerinden çok yavaş bağlantı bırakılıp yeniden açılır (C07).
        if span >= SLOW_MIN_AGE
            && last.saturating_duration_since(last_slow_check) >= Duration::from_secs(1)
        {
            last_slow_check = last;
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

struct StreamMeter<'a> {
    received: &'a AtomicU64,
    written: AtomicU64,
    ready: Option<tokio::sync::Notify>,
    recover: bool,
    /// Yardım isteklerinden gelen bayt.
    helped: AtomicU64,
    /// Gidiş dönüş kestirimi (ilk yanıt / 4).
    rtt: Duration,
    /// Aynısı, açık bulunmuş bağlantıda ilk yanıtın tek tur olduğu sayılarak.
    turn: Duration,
    /// Hattın bilinen hızı (bayt/sn).
    line: f64,
    /// Dosyayı bitiren yanıtın geldiği hazır bağlantı: ilk yanıt yarıda bırakıldığından
    /// sonraki indirmeye bu kalır.
    finisher: Mutex<Option<Spare>>,
}

// Birkaç yavaş başlangıç paketi için ikinci istek açma. En az iki
// saniye gözle ve belirgin bir kazanç olasılığı yoksa hiç deneme.
fn slow_tail(elapsed: Duration, offset: u64, size: u64) -> bool {
    let remaining = size.saturating_sub(offset);
    elapsed >= Duration::from_secs(2)
        && remaining >= 1 << 20
        && offset as f64 <= (256 << 10) as f64 * elapsed.as_secs_f64()
        && remaining as f64 * elapsed.as_secs_f64() >= offset as f64 * 8.0
}

/// Tek akışla inen küçük dosyanın sonu takıldı mı: hız baştan beri çok düşük, birden çökmüş ya
/// da son kurtarma da ilerletmemiş.
struct TailWatch {
    flow: Flow,
    /// Son kurtarma isteği: zamanı, o andaki konum ve bütün bağlantılardan gelen bayt.
    last: Option<(Instant, u64, u64)>,
    left: usize,
}

impl TailWatch {
    const POLL: Duration = Duration::from_millis(50);
    /// Aynı anda en çok bu kadar kurtarma isteği (ilk akışın yanında).
    const AT_ONCE: usize = 2;
    /// Kurtarma da kayba uğrayabilir: bu süre sonra akış hâlâ uzaksa bir istek daha.
    const AGAIN: Duration = Duration::from_millis(1500);

    fn new(rtt: Duration) -> Self {
        Self {
            flow: Flow::new(rtt),
            last: None,
            left: 3,
        }
    }

    fn stuck(&mut self, elapsed: Duration, offset: u64, size: u64, received: u64) -> bool {
        let collapsed = self.flow.collapsed(offset, Instant::now());
        let rest = size.saturating_sub(offset);
        if self.left == 0 || rest == 0 {
            return false;
        }
        let stuck = match self.last {
            None => {
                slow_tail(elapsed, offset, size)
                    || collapsed.is_some_and(|got| rest > (4 * got).max(FIRST_WINDOW))
            }
            // Bu gidişle en az iki `AGAIN` daha sürecek ve kurtarma da akmıyor: hepsinden gelen,
            // bir zamanlar tek turda gelenden az. Hattı yavaş olana boşa istek gönderilmez.
            Some((at, from, before)) => {
                at.elapsed() >= Self::AGAIN
                    && rest > 2 * (offset - from)
                    && received.saturating_sub(before) < self.flow.best
            }
        };
        if stuck {
            self.helped(offset, received);
        }
        stuck
    }

    /// Bir yardım isteği gitti; sonraki, bunun da akmadığı görülünce.
    fn helped(&mut self, offset: u64, received: u64) {
        self.left = self.left.saturating_sub(1);
        self.last = Some((Instant::now(), offset, received));
    }
}

/// Dosyanın `start`tan başlayan kısmı, eksiksiz.
struct Tail {
    start: u64,
    bytes: Vec<u8>,
    client: Option<Spare>,
}

impl Tail {
    fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    /// Sonuna ulaşan iki kısımdan uzunu; arayı dolduran kısım hazır kuyruğa eklenir.
    fn join(mut self, ready: Option<Self>) -> Self {
        match ready {
            Some(t) if self.end() == t.start => {
                self.bytes.extend_from_slice(&t.bytes);
                self
            }
            Some(mut t) if t.end() == self.start => {
                t.bytes.extend_from_slice(&self.bytes);
                t
            }
            Some(t) if t.start <= self.start => t,
            _ => self,
        }
    }
}

/// Bodur akış `rate` hızıyla sürerken kalanın neresinden sonrasını taze bağlantı istesin ki ikisi
/// birlikte bitsin: taze olan bir tur sonra başlar ve her turda ikiye katlanır.
fn split_stunted(offset: u64, size: u64, rate: f64, rtt: Duration) -> u64 {
    let left = size.saturating_sub(offset);
    (1..=30u32)
        .find_map(|k| {
            let fresh = ((1u64 << k) - 1) * FIRST_WINDOW;
            let slow = (rate * rtt.as_secs_f64() * f64::from(k + 1)) as u64;
            (fresh + slow >= left).then(|| offset + slow.min(left))
        })
        .unwrap_or(offset)
}

/// İlk 200 yanıtı yazılmaya devam eder. İkinci yanıt tamamen doğrulanmadan
/// diske dokunmaz. Yalnız aynı adresten, ilk istekle aynı başlıklarla; yönlendirilen yanıt atılır.
///
/// `spare`: ilk yanıt beklenirken kurulmuş boş bağlantı; TCP ve TLS turları beklenmez.
async fn recover_tail(
    http: &Http,
    spare: Option<SpareTask>,
    probe: &Probe,
    headers: &[(String, String)],
    // Dosyanın sonu ya da hazır kuyruğun başı.
    (offset, end): (u64, u64),
    // Bütün bağlantılardan ve yalnız yardımdan gelen bayt.
    (received, helped): (&AtomicU64, &AtomicU64),
    limiter: Option<&crate::manager::throttle::TokenBucket>,
) -> Option<Tail> {
    let size = probe
        .size
        .filter(|&n| offset < end && end <= n && n <= AUTO_HEAD)?;
    let etag = probe.etag.as_deref().filter(|v| usable_in_if_range(v))?;
    let ready = match spare {
        Some(task) => task.await.ok().flatten(),
        None => None,
    };
    let tcp = ready.as_ref().map_or(&http.tcp, |s| &s.client);
    let mut r = apply_headers(tcp.get(probe.url.clone()), headers)
        .header(header::ACCEPT_ENCODING, "identity")
        .header(header::RANGE, format!("bytes={offset}-{}", end - 1))
        .header(header::IF_RANGE, etag)
        .send()
        .await
        .ok()?;
    if r.status() != StatusCode::PARTIAL_CONTENT
        || r.url() != &probe.url
        || packing(&r).is_some()
        || is_html(&r)
        || r.headers().get_all(header::ETAG).iter().count() != 1
        || r.headers().get(header::ETAG)?.as_bytes() != etag.as_bytes()
        || r.headers().get_all(header::CONTENT_RANGE).iter().count() != 1
        || content_range(&r) != Some((offset, end - 1))
        || total_from_range(&r) != Some(size)
        || r.content_length() != Some(end - offset)
    {
        return None;
    }
    let target = (end - offset) as usize;
    let mut bytes = Vec::with_capacity(target);
    while let Some(chunk) = r.chunk().await.ok()? {
        received.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        helped.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        if let Some(lim) = limiter
            && (!lim.reserve(chunk.len()).is_zero() || !lim.unlimited())
        {
            return None;
        }
        if chunk.len() > target - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    (bytes.len() == target).then_some(Tail {
        start: offset,
        bytes,
        client: ready,
    })
}

/// Aralık desteklemeyen veya boyutu bilinmeyen sunucular: tek akış, baştan sona. Boyutu bilinen
/// dosyada geçici hata indirmeyi düşürmez: sunucu kaldığı yerden veremediği için baştan istenir.
async fn single_stream(
    http: &mut Http,
    probe: &mut Probe,
    opts: &DownloadOptions,
    part: &PartFile,
    (received, pipeline): (&AtomicU64, bool),
    flags: (
        &AtomicBool,
        &AtomicBool,
        Option<&crate::manager::throttle::TokenBucket>,
    ),
    report: &impl Fn(Progress),
) -> Result<(u64, Option<checksum::PrefixHash>), DownloadError> {
    let mut tries = 0;
    loop {
        let first = pipeline && tries == 0;
        let ttfb = Duration::from_millis(opts.report.lock().unwrap().ttfb_ms.unwrap_or(400));
        let meter = StreamMeter {
            received,
            written: AtomicU64::new(0),
            ready: first.then(tokio::sync::Notify::new),
            rtt: ttfb / 4,
            helped: AtomicU64::new(0),
            recover: first
                && probe.small_http1()
                && opts.best_connections != Some(1)
                && probe.url.as_str() == opts.url
                && !may_be_single_use(&probe.url)
                && probe.url.username().is_empty()
                && probe.url.password().is_none()
                && probe.etag.as_deref().is_some_and(usable_in_if_range)
                && probe
                    .full_body
                    .as_ref()
                    .is_some_and(|r| r.headers().get_all(header::ETAG).iter().count() == 1),
            turn: ttfb
                / match &http.fan {
                    Some(fan) if fan.reused.is_some_and(|r| r.open(ttfb)) => 1,
                    _ => 4,
                },
            line: opts.network.line_speed(),
            finisher: Mutex::default(),
        };
        let job = single_stream_once(http, probe, &opts.headers, part, &meter, flags, report);
        let (result, hash) = if let Some(ready) = &meter.ready {
            with_prefix_hash(job, part.path(), ready, || {
                meter.written.load(Ordering::Acquire)
            })
            .await
        } else {
            (job.await, None)
        };
        if let Some(spare) = meter.finisher.into_inner().unwrap() {
            http.tcp = spare.client;
            http.stash = Some(spare.stash);
        }
        match result {
            Err(e) if probe.size.is_some() && tries < SINGLE_RETRIES && is_transient(&e) => {
                sleep_or_cancel(BACKOFF[tries], flags.0).await;
                if flags.0.load(Ordering::Relaxed) {
                    return Err(DownloadError::Paused);
                }
                tries += 1;
            }
            r => return r.map(|size| (size, hash)),
        }
    }
}

async fn single_stream_once(
    http: &Http,
    probe: &mut Probe,
    headers: &[(String, String)],
    part: &PartFile,
    meter: &StreamMeter<'_>,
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
    let mut last_progress: Option<Instant> = None;
    let mut unpack = Unpack::new(packing(&resp).filter(|_| probe.packed));
    let broken = |e: std::io::Error| {
        DownloadError::Network(
            Code::ConnReset,
            format!("sıkıştırılmış yanıt açılamadı: {e}"),
        )
    };
    let mut stream = Some(resp.bytes_stream());
    let quiet = if probe.size.is_some() {
        SINGLE_QUIET
    } else {
        SINGLE_QUIET_UNSIZED
    };
    let started = Instant::now();
    let mut tail = meter.recover.then(|| TailWatch::new(meter.rtt));
    let mut spares = match &http.fan {
        Some(fan) if meter.recover => fan.take(&probe.url),
        _ => Vec::new(),
    }
    .into_iter();
    let mut rescue = futures_util::stream::FuturesUnordered::new();
    // Uzaktaki sunucuda bodur kalan akış da izlenir; bir kez bölünür.
    let far = meter.recover && meter.rtt * 4 >= RAMP_FAR;
    let mut growth = far.then(|| Growth::new(meter.turn));
    // Eksiksiz gelen kuyruk; ilk akış başına varınca dosya tamamlanır.
    let mut waiting: Option<Tail> = None;
    let whole = probe.size.unwrap_or(0);
    // İlk akıştan beklenen kısmın sonu: ötesi istendi ya da geldi, ikinci kez istenmez.
    let mut edge = whole;
    let mut flowing = (Instant::now(), 0);
    let mut again = 2;
    let mut waiting_since = None;
    let mut quiet_since = Instant::now();
    loop {
        if let Some(watch) = &mut tail
            && offset > 0
            && rescue.len() < TailWatch::AT_ONCE
            && limiter.is_none_or(|lim| lim.unlimited())
            && probe.size.is_some_and(|n| {
                watch.stuck(
                    started.elapsed(),
                    offset,
                    edge.min(n),
                    meter.received.load(Ordering::Relaxed),
                )
            })
        {
            rescue.push(recover_tail(
                http,
                spares.next(),
                probe,
                headers,
                (offset, edge),
                (meter.received, &meter.helped),
                limiter,
            ));
        }
        if let (Some(watch), Some(size)) = (&mut growth, probe.size)
            && rescue.is_empty()
            && waiting.is_none()
            && limiter.is_none_or(|lim| lim.unlimited())
            && let Some(rate) = watch.stunted(
                offset,
                size.saturating_sub(offset),
                meter.line,
                Instant::now(),
            )
        {
            growth = None;
            let start = split_stunted(offset, size, rate, meter.turn);
            edge = start;
            if let Some(watch) = &mut tail {
                watch.helped(offset, meter.received.load(Ordering::Relaxed));
            }
            rescue.push(recover_tail(
                http,
                spares.next(),
                probe,
                headers,
                (start, size),
                (meter.received, &meter.helped),
                limiter,
            ));
        }
        // Kuyruk hazır, ilk akış bir turdan uzundur başına varamadı: arayı, penceresi açılmış
        // olan ikinci bağlantı da ister.
        // Yavaş hatta ilk akış ilerliyordur; onun getireceği yeniden istenmez.
        if waiting_since.is_some_and(|(t, from): (Instant, u64)| {
            let gap = waiting
                .as_ref()
                .map_or(0, |w| w.start.saturating_sub(offset));
            t.elapsed() > meter.turn * 5 / 4 && gap <= HEDGE_MAX && gap > 2 * (offset - from)
        }) && rescue.is_empty()
            && limiter.is_none_or(|lim| lim.unlimited())
            && let Some((start, client)) = waiting
                .as_ref()
                .filter(|t| t.end() == whole)
                .and_then(|t| Some((t.start, t.client.clone()?)))
            && offset < start
        {
            waiting_since = None;
            rescue.push(recover_tail(
                http,
                Some(tokio::spawn(async move { Some(client) })),
                probe,
                headers,
                (offset, start),
                (meter.received, &meter.helped),
                limiter,
            ));
        }
        if waiting
            .as_ref()
            .is_some_and(|t| t.start <= offset && t.end() == whole)
            && !cancel.load(Ordering::Relaxed)
            && let Some(tail) = waiting.take()
        {
            // Yalnız hâlâ eksik kısım. Yazılmış ön ek değişmez.
            let skip = (offset - tail.start) as usize;
            part.write_at(&tail.bytes[skip..], offset)?;
            let end = tail.end();
            *meter.finisher.lock().unwrap() = tail.client;
            return Ok(end);
        }
        // Bundan ötesini yardım getiriyor: o aktıkça ilk akış okunmaz, aynı veri ikinci kez inmez.
        // Yardım susar ya da düşerse ilk akış kaldığı yerden sürer.
        let helped = meter.helped.load(Ordering::Relaxed);
        if helped != flowing.1 {
            flowing = (Instant::now(), helped);
        }
        let rest = offset >= edge
            && edge < whole
            && !rescue.is_empty()
            && helped > 0
            && flowing.0.elapsed() < TailWatch::AGAIN
            && !cancel.load(Ordering::Relaxed);
        if rest {
            quiet_since = Instant::now();
            // Yardım tutunduysa ilk yanıt bırakılır; durdurulan akış çekirdek tamponlarını
            // doldurmayı sürdürürdü.
            if helped >= 2 * FIRST_WINDOW {
                stream = None;
            }
        }
        if stream.is_none() {
            if cancel.load(Ordering::Relaxed) {
                return if keep.load(Ordering::Relaxed) && offset > 0 {
                    Ok(offset)
                } else {
                    Err(DownloadError::Paused)
                };
            }
            // Yardım yarıda kaldı: kalan kısım yeniden istenir.
            if rescue.is_empty() && waiting.as_ref().is_none_or(|t| t.end() < whole) {
                waiting = None;
                if again == 0 {
                    return Err(DownloadError::Network(
                        Code::Stalled,
                        "bağlantı takıldı".into(),
                    ));
                }
                again -= 1;
                edge = whole;
                rescue.push(recover_tail(
                    http,
                    spares.next(),
                    probe,
                    headers,
                    (offset, whole),
                    (meter.received, &meter.helped),
                    limiter,
                ));
            }
        }
        let item = async {
            match &mut stream {
                Some(s) => {
                    let left = quiet.saturating_sub(quiet_since.elapsed());
                    or_cancel(cancel, tokio::time::timeout(left, s.next())).await
                }
                None => std::future::pending().await,
            }
        };
        let next = tokio::select! {
            biased;
            item = item, if !rest => item,
            Some(result) = rescue.next(), if !rescue.is_empty() => {
                if let Some(tail) = result {
                    waiting_since = waiting.is_none().then(|| (Instant::now(), offset));
                    waiting = Some(tail.join(waiting.take()));
                } else if far
                    && rescue.is_empty()
                    && waiting.is_none()
                    && meter.helped.load(Ordering::Relaxed) > 0
                    && tail.as_ref().is_some_and(|w| w.left > 0)
                {
                    // Veri getiren yardım koptu; reddedilmedi. İlk akış hâlâ bodursa kalan yeniden
                    // bölünür, yoksa dosyayı saniyelerce o tek başına bitirir.
                    growth = Some(Growth::new(meter.turn));
                }
                if rescue.is_empty() {
                    edge = waiting
                        .as_ref()
                        .filter(|t| t.end() == whole)
                        .map_or(whole, |t| t.start);
                }
                continue;
            }
            // Akış susarken de bakılır.
            _ = tokio::time::sleep(TailWatch::POLL), if tail.is_some() => continue,
        };
        // "Durdur ve sakla": gelen kısım dosya olur (hiç veri yoksa yalnızca duraklar).
        let kept = |offset: u64| keep.load(Ordering::Relaxed) && offset > 0;
        let Some(item) = next else {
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
            let before = offset;
            offset += data.len() as u64;
            meter
                .received
                .fetch_add(piece.len() as u64, Ordering::Relaxed);
            if let Some(ready) = &meter.ready
                && before >> 20 != offset >> 20
            {
                meter.written.store(offset, Ordering::Release);
                ready.notify_one();
            }
            if paused || last_progress.is_none_or(|t| t.elapsed() >= RATE_PUBLISH) {
                last_progress = Some(Instant::now());
                let bps = speed.update(offset);
                report(Progress {
                    downloaded: offset,
                    total: probe.size,
                    bytes_per_sec: bps,
                    connections: 1 + rescue.len(),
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
            }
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
        quiet_since = Instant::now();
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
mod connection_tests {
    use super::*;

    #[tokio::test]
    async fn silent_reused_get_reconnects_once_before_body() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let root = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url: reqwest::Url = format!("http://{}/tiny.bin", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let mut opts = DownloadOptions::new(url.as_str(), root.path());
        opts.network = opts.network.with_proxy(crate::net::Proxy::None);
        opts.allow_insecure_http = true;
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            let mut buf = [0; 2048];
            assert!(first.read(&mut buf).await.unwrap() > 0);
            first
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n1")
                .await
                .unwrap();
            assert!(first.read(&mut buf).await.unwrap() > 0);
            // Bu bağlantı başlık göndermeden açık kalır.
            let (mut second, _) = listener.accept().await.unwrap();
            assert!(second.read(&mut buf).await.unwrap() > 0);
            second
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
        });
        let tcp = opts.network.client_stepwise(&[]).unwrap();
        let warm = tcp
            .get(url.clone())
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(&warm[..], b"1");
        opts.network.put_idle(
            &url,
            tcp,
            Duration::from_millis(100),
            IdlePolicy::RangedHttp1,
        );
        let out = tokio::time::timeout(Duration::from_secs(6), run(opts, None, Arc::default()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(out.path).unwrap(), b"ok");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn pooled_header_watch_needs_the_same_anonymous_resource() {
        let mut opts = DownloadOptions::new("https://example.org/tiny", ".");
        let url = reqwest::Url::parse(&opts.url).unwrap();
        let tcp = opts.network.client_stepwise(&[]).unwrap();
        for (prior, next, watch) in [
            ("tiny", "tiny", true),
            ("tiny", "other", false),
            ("tiny?x=1", "tiny?x=1", false),
        ] {
            opts.network.put_idle(
                &url.join(prior).unwrap(),
                tcp.clone(),
                Duration::from_millis(300),
                IdlePolicy::RangedHttp1,
            );
            let (h, _) = Http::start(&opts, &url.join(next).unwrap(), true).unwrap();
            assert_eq!(h.idle_watch.is_some(), watch);
            assert!(!h.small_http1);
        }
        opts.network.put_idle(
            &url,
            tcp,
            Duration::from_millis(300),
            IdlePolicy::SmallHttp1,
        );
        opts.headers.push(("Cookie".into(), "a=b".into()));
        let (h, _) = Http::start(&opts, &url, true).unwrap();
        assert!(h.idle_watch.is_none());
    }

    #[test]
    fn a_flow_that_never_doubles_is_stunted() {
        let t = Instant::now();
        let run = |totals: &[u64], left: u64| {
            let mut g = Growth::new(Duration::from_millis(165));
            totals.iter().enumerate().find_map(|(i, n)| {
                let now = t + Duration::from_millis(170 * i as u64);
                g.stunted(*n, left, 8e6, now).map(|_| i)
            })
        };
        // Hızlı akışta yalnızca bir duraksama ve ardından gerçek hız kaybı.
        assert_eq!(
            run(
                &[1_700_000, 3_400_000, 5_100_000, 5_150_000, 6_850_000],
                100_000_000
            ),
            None
        );
        assert_eq!(
            run(
                &[1_700_000, 3_400_000, 5_100_000, 5_150_000, 5_200_000],
                100_000_000
            ),
            Some(4)
        );
        // sqlite.org'da ölçülen akış: 3. turda anlaşılır.
        assert_eq!(
            run(&[25_000, 36_000, 48_000, 62_000, 76_000], 2_800_000),
            Some(3)
        );
        // Sağlıklı yavaş başlangıç, kalan işi az olan ve susan akış.
        assert_eq!(
            run(&[14_000, 42_000, 98_000, 210_000, 434_000], 2_800_000),
            None
        );
        assert_eq!(run(&[25_000, 36_000, 48_000, 62_000], 60_000), None);
        assert_eq!(
            run(&[25_000, 25_000, 25_000, 25_000, 25_000], 2_800_000),
            None
        );
        // Gidiş dönüş ölçüm aralığından uzun: kümeler pencerelerin arasında kayar (geos, 221 ms).
        for rtt in (100..=290).step_by(7) {
            for phase in (0..rtt).step_by(11) {
                let mut g = Growth::new(Duration::from_millis(200));
                for ms in (0..rtt * 7).step_by(25) {
                    let got = 14_000 * ((1u64 << ((ms + phase) / rtt + 1)) - 1);
                    let now = t + Duration::from_millis(ms);
                    assert_eq!(
                        g.stunted(got, 50_000_000, 8e6, now),
                        None,
                        "{rtt} {phase} {ms}"
                    );
                }
            }
        }
        // Tam pencereye ulaşmış akış turdan tura aynı kalır.
        assert_eq!(
            run(&[90_000, 290_000, 690_000, 1_090_000, 1_490_000], 5_000_000),
            None
        );
    }

    #[test]
    fn stunted_stream_leaves_most_of_the_rest_to_a_fresh_connection() {
        let rtt = Duration::from_millis(155);
        // Yavaş akış az, hızlı akış çok pay alır; bölünme noktası hep dosyanın içindedir.
        let slow = split_stunted(300_000, 2_826_319, 100e3, rtt);
        let fast = split_stunted(300_000, 2_826_319, 900e3, rtt);
        assert!((300_001..600_000).contains(&slow), "{slow}");
        assert!(slow < fast && fast < 2_826_319, "{fast}");
        assert!(split_stunted(2_800_000, 2_826_319, 900e3, rtt) <= 2_826_319);
    }

    #[test]
    fn a_gap_filler_joins_the_waiting_tail() {
        let part = |start: u64, n: usize, b: u8| Tail {
            start,
            bytes: vec![b; n],
            client: None,
        };
        let whole = part(10, 5, 1).join(Some(part(15, 5, 2)));
        assert_eq!((whole.start, whole.end()), (10, 20));
        assert_eq!(whole.bytes, [1, 1, 1, 1, 1, 2, 2, 2, 2, 2]);
        // Dosyanın sonuna ulaşan iki kısımdan uzunu kalır.
        let early = part(15, 5, 2).join(Some(part(10, 5, 1)));
        assert_eq!((early.start, early.end(), early.bytes[0]), (10, 20, 1));
        assert_eq!(part(10, 10, 1).join(Some(part(15, 5, 2))).start, 10);
        assert_eq!(part(15, 5, 1).join(Some(part(10, 10, 2))).start, 10);
    }

    #[test]
    fn slow_tail_leaves_normal_ramp_and_nearly_finished_files_alone() {
        let size = 2_826_319;
        assert!(!slow_tail(Duration::from_millis(1550), 163840, size));
        assert!(slow_tail(Duration::from_millis(2100), 212992, size));
        assert!(!slow_tail(Duration::from_secs(2), 1 << 20, size));
        assert!(!slow_tail(Duration::from_secs(20), size - 500_000, size));
    }

    #[tokio::test]
    async fn slow_whole_body_uses_one_validated_tail_without_replacing_written_bytes() {
        let body = akis_lab::content(2_826_319);
        let lab = akis_lab::start(
            body.clone(),
            akis_lab::Faults {
                slow_every: 2,
                slow_rate: 128 << 10,
                ..Default::default()
            },
        )
        .await;
        // İkinci soket yavaş, üçüncü soket sınırsız.
        let _first = tokio::net::TcpStream::connect(lab.addr).await.unwrap();
        let dir = crate::test_support::fixture("slow-whole");
        let mut opts = DownloadOptions::new(lab.url("data.bin"), dir.path());
        opts.allow_insecure_http = true;
        let mut http = Http::new(&opts).unwrap();
        let url = reqwest::Url::parse(&opts.url).unwrap();
        // İlk istekte aralığı yok sayan sunucunun 200 yanıtını üret.
        let mut p = probe(
            &http,
            &url,
            &[("If-Range".into(), "\"old\"".into())],
            FirstRange::Adaptive,
        )
        .await
        .unwrap();
        assert!(!p.ranges && p.full_body.is_some());
        let part = PartFile::claim(dir.path(), "data.bin").unwrap().unwrap();
        let received = AtomicU64::new(0);
        let cancel = AtomicBool::new(false);
        let job = single_stream(
            &mut http,
            &mut p,
            &opts,
            &part,
            (&received, true),
            (&cancel, &cancel, None),
            &|_| {},
        );
        let (size, _) = tokio::time::timeout(Duration::from_secs(8), job)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(size, body.len() as u64);
        assert_eq!(std::fs::read(part.path()).unwrap(), body);
        assert!(received.load(Ordering::Relaxed) >= size);
        let reqs = lab.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].header("if-range"), Some("\"lab-1\""));
        assert!(!reqs[1].header("range").unwrap().starts_with("bytes=0-"));
        p.etag = Some("\"changed\"".into());
        assert!(
            recover_tail(
                &http,
                None,
                &p,
                &[],
                (size / 2, size),
                (&received, &received),
                None
            )
            .await
            .is_none()
        );
    }

    #[tokio::test]
    async fn small_http1_reuse_checks_new_length_even_when_the_file_grows() {
        for size in [2 << 20, AUTO_HEAD + 777] {
            let lab = akis_lab::start(akis_lab::content(size), Default::default()).await;
            let mut opts = DownloadOptions::new(lab.url("small.zip"), ".");
            opts.allow_insecure_http = true;
            let url = reqwest::Url::parse(&opts.url).unwrap();
            let tcp = opts.network.client_stepwise(&[]).unwrap();
            opts.network.put_idle(
                &url,
                tcp,
                Duration::from_millis(600),
                IdlePolicy::SmallHttp1,
            );
            let (http, _) = Http::start(&opts, &url, true).unwrap();
            let p = probe(&http, &url, &[], FirstRange::Adaptive).await.unwrap();
            assert!(p.ranges);
            assert_eq!(p.size, Some(size));
            assert_eq!(p.small_http1(), size <= AUTO_HEAD);
            assert_eq!(p.head_body.unwrap().1, size.min(AUTO_HEAD));
            let reqs = lab.requests();
            assert_eq!(reqs.len(), 1);
            assert_eq!(reqs[0].header("range"), Some("bytes=0-4194303"));
        }
    }

    #[test]
    fn shorten_h2_reuse_only_when_reconnecting_is_cheap() {
        let quick = Duration::from_millis(75);
        let elapsed = Duration::from_secs(4);
        let size = 48 << 20;
        assert!(Http::short_idle("HTTP/2", quick, size, elapsed));
        assert!(!Http::short_idle("HTTP/1.1", quick, size, elapsed));
        assert!(!Http::short_idle("HTTP/2", quick, 1 << 20, quick));
        assert!(!Http::short_idle(
            "HTTP/2",
            Duration::from_millis(250),
            size,
            elapsed
        ));
        assert!(!Http::short_idle(
            "HTTP/2",
            quick,
            size,
            Duration::from_secs(24)
        ));
    }

    #[tokio::test]
    async fn only_the_first_pre_request_timeout_skips_backoff() {
        let cancel = AtomicBool::new(false);
        let report = Mutex::new(RunReport::default());
        let setup = AtomicBool::new(true);
        let mut calls = 0;
        let task = with_retry(
            &cancel,
            &report,
            MAX_SERVER_WAIT,
            false,
            Some(&setup),
            || {
                calls += 1;
                std::future::ready(Err::<(), _>(DownloadError::Network(
                    Code::Timeout,
                    String::new(),
                )))
            },
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(100), task)
                .await
                .is_err()
        );
        assert_eq!(calls, 2);
    }

    #[tokio::test]
    async fn immediate_reconnect_is_only_for_the_first_pooled_reset() {
        for (reused, code, expected) in [
            (false, Code::ConnReset, 1),
            (true, Code::Timeout, 1),
            (true, Code::ConnReset, 2),
        ] {
            let mut calls = 0;
            let cancel = AtomicBool::new(false);
            let report = Mutex::new(RunReport::default());
            let retry = with_retry(&cancel, &report, MAX_SERVER_WAIT, reused, None, || {
                calls += 1;
                std::future::ready(Err::<(), _>(DownloadError::Network(code, String::new())))
            });
            assert!(
                tokio::time::timeout(Duration::from_millis(100), retry)
                    .await
                    .is_err()
            );
            assert_eq!(calls, expected);
        }
        let report = Mutex::new(RunReport::default());
        let mut calls = 0;
        let result = with_retry(
            &AtomicBool::new(false),
            &report,
            Duration::from_secs(1),
            true,
            None,
            || {
                calls += 1;
                std::future::ready(Err::<(), _>(DownloadError::RateLimited {
                    status: 429,
                    wait: Some(Duration::from_secs(30)),
                }))
            },
        )
        .await;
        assert!(matches!(result, Err(DownloadError::RateLimited { .. })));
        assert_eq!(calls, 1);
        assert_eq!(report.lock().unwrap().retry_after_secs, Some(30));
    }

    #[test]
    fn startup_waits_for_rising_throughput_not_sparse_or_flat_samples() {
        let t = EARLY_CHECK / 2;
        assert!(Startup::accelerating((t, 200_000), (t, 400_000)));
        assert!(!Startup::accelerating((t, 200_000), (t * 2, 400_000)));
        assert!(!Startup::accelerating((t, 20), (t, 2_000)));
        assert!(!Startup::accelerating((t, 0), (Duration::ZERO, 100_000)));
    }

    #[test]
    fn long_steady_transfer_requires_an_observed_faster_line() {
        let net = Network::default();
        let auto = Startup::Compare {
            preferred_one: false,
        };
        let one = Startup::Compare {
            preferred_one: true,
        };
        let left = 150 << 20;
        let rtt = Duration::from_millis(80);
        let speed = 8_200_000.0;
        assert!(!auto.below_line(net.measured_line(), left, speed, rtt));
        net.record_line(11_500_000.0);
        let line = net.measured_line();
        assert!(auto.below_line(line, left, speed, rtt));
        assert!(!auto.below_line(line, left, 10_500_000.0, rtt));
        assert!(!auto.below_line(line, 45 << 20, speed, rtt));
        assert!(!one.below_line(line, left, speed, rtt));
        assert!(!Startup::Immediate.below_line(line, left, speed, rtt));
        let mut rates = StartupRates::default();
        let sample = (AUTO_MEASURE, 8_200_000);
        assert!(rates.steady_rate(sample, 0).is_none());
        rates.observe(sample);
        assert_eq!(rates.steady_rate(sample, 0), Some(speed));
        assert_eq!(rates.steady_rate(sample, 9_000_000), None);
        assert_eq!(rates.steady_rate((AUTO_MEASURE, 11_000_000), 0), None);
        assert_eq!(rates.steady_rate((RAMP_CHECK, 2_000_000), 0), None);
    }

    #[test]
    fn sustained_drop_requires_two_real_windows_and_a_useful_trial() {
        let mut r = StartupRates::default();
        let sample = |n| (AUTO_MEASURE, n);
        for n in [11_600_000, 11_500_000, 6_100_000] {
            assert!(r.sustained_drop(sample(n), 0).is_none());
            r.record_stable(sample(n), 0);
            r.observe(sample(n));
        }
        let slow = sample(5_900_000);
        let speed = r.sustained_drop(slow, 0).unwrap();
        assert_eq!(speed, 6_100_000.0);
        let plan = Startup::Compare {
            preferred_one: false,
        };
        let latency = Duration::from_millis(70);
        assert!(plan.can_recover_speed(Some(r.stable), 90 << 20, speed, latency, 0));
        assert!(!plan.can_recover_speed(Some(r.stable), 2 << 20, speed, latency, 0));
        assert!(r.sustained_drop(sample(11_500_000), 0).is_none());
        assert!(r.sustained_drop((RAMP_CHECK, 2_000_000), 0).is_none());
        assert!(r.sustained_drop(slow, 8_000_000).is_none());
        r.record_stable(slow, 8_000_000);
        assert!(r.sustained_drop(slow, 0).is_none());
    }

    #[test]
    fn do_not_split_a_fast_stream_based_on_tcp_startup() {
        let plan = Startup::Compare {
            preferred_one: false,
        };
        let left = 166 << 20;
        let latency = Duration::from_millis(70);
        // İlk ağ penceresi tek başına yanlış bir artış kararı verirdi.
        assert!(plan.worth_expanding(left, 6_400_000.0, latency, 0));
        assert!(!plan.worth_expanding(left, 11_500_000.0, latency, 0));
        assert!(plan.worth_expanding(1024 << 20, 11_500_000.0, latency, 0));
    }

    #[test]
    fn compare_rechecks_acceleration_and_recovers_from_a_short_dip() {
        let plan = Startup::Compare {
            preferred_one: false,
        };
        let mut rates = StartupRates::default();
        let mut expand = |span, bytes| {
            rates.observe((span, bytes)).is_some_and(|rate| {
                plan.worth_expanding(158 << 20, rate, Duration::from_millis(70), 0)
            })
        };
        // 2,5 → 5,8 → 11,6 MB/sn: ilk iki örneğin büyüğüyle erken açılırdı.
        assert!(!expand(EARLY_CHECK, 500_000));
        assert!(!expand(RAMP_CHECK, 2_320_000));
        assert!(!expand(AUTO_MEASURE, 11_600_000));
        assert!(!expand(AUTO_MEASURE, 6_000_000));
        assert!(!expand(AUTO_MEASURE, 6_000_000));
        assert!(!expand(AUTO_MEASURE, 11_600_000));
        // Düşüş kalıcıysa önceki hızlı örnek kararı engellememeli.
        assert!(!expand(AUTO_MEASURE, 6_000_000));
        assert!(!expand(AUTO_MEASURE, 6_000_000));
        assert!(expand(AUTO_MEASURE, 6_000_000));
    }

    #[test]
    fn compare_respects_an_unprofitable_trial_even_on_fast_servers() {
        let plan = Startup::Compare {
            preferred_one: true,
        };
        let latency = Duration::from_millis(70);
        assert!(!plan.worth_expanding(166 << 20, 6_400_000.0, latency, 0));
        assert!(plan.worth_expanding(1024 << 20, 6_400_000.0, latency, 0));
        let mut rates = StartupRates::default();
        assert_eq!(rates.observe((EARLY_CHECK, 200_000)), None);
        assert_eq!(rates.observe((RAMP_CHECK, 400_000)), Some(1_000_000.0));
    }

    #[test]
    fn big_transfer_retries_only_after_two_stable_high_and_two_low_windows() {
        let mut h = SustainedRate::default();
        let left = 300 << 20;
        for rate in [12e6, 5e6, 5e6, 5e6, 10e6, 10e6, 4e6, 10e6, 5e6] {
            assert_eq!(h.retry(rate, left), None);
        }
        assert_eq!(h.retry(5e6, left), Some(5e6));
        assert_eq!(h.retry(5e6, 50 << 20), None);
        assert_eq!(h.retry(0.0, 0), None);
        assert_eq!(h.retry(0.0, left), None);
    }
    #[test]
    fn sustained_slowdown_uses_the_current_file_without_trusting_a_burst() {
        let mut rates = StartupRates::default();
        let strategy = Startup::Compare {
            preferred_one: false,
        };
        let mut step = |span, bytes, limit| {
            let sample = (span, bytes);
            rates.record_stable(sample, limit);
            let speed = rates.observe(sample);
            speed.is_some_and(|rate| {
                strategy.can_recover_speed(Some(rates.stable), 100 << 20, rate, RAMP_FAR, limit)
            })
        };
        assert!(!step(EARLY_CHECK, 6_000_000, 0));
        for _ in 0..4 {
            assert!(!step(AUTO_MEASURE, 6_000_000, 0));
        }
        for _ in 0..2 {
            assert!(!step(AUTO_MEASURE, 11_000_000, 0));
        }
        for _ in 0..2 {
            assert!(!step(AUTO_MEASURE, 6_000_000, 0));
        }
        assert!(step(AUTO_MEASURE, 6_000_000, 0));
        assert!(!step(AUTO_MEASURE, 6_000_000, 6_000_000));
        for _ in 0..4 {
            assert!(!step(AUTO_MEASURE, 6_000_000, 0));
        }
    }

    #[test]
    fn steady_slowdown_reacts_only_if_a_second_stream_can_pay_for_itself() {
        let plan = Startup::Compare {
            preferred_one: false,
        };
        let test = |p: Startup, prior, left, rate, limit| {
            p.can_recover_speed(prior, left, rate, RAMP_FAR, limit)
        };
        let recent = Some(10_900_000.0);
        let left = 39_000_000;
        assert!(!plan.worth_expanding(left, 6_100_000.0, RAMP_FAR, 0));
        assert!(test(plan, recent, left, 6_100_000.0, 0));
        assert!(!test(plan, None, left, 6_100_000.0, 0));
        assert!(!test(plan, recent, left, 9_000_000.0, 0));
        assert!(!test(plan, recent, 12_000_000, 6_100_000.0, 0));
        assert!(!test(plan, recent, left, 6_100_000.0, 8_000_000));
        assert!(!test(
            Startup::Compare {
                preferred_one: true
            },
            recent,
            left,
            6_100_000.0,
            0
        ));
    }

    #[test]
    fn fast_idle_accounts_for_latency_and_packet_gaps() {
        let ms = Duration::from_millis;
        assert_eq!(fast_idle_window(ms(22), ms(45)), ms(750));
        assert_eq!(fast_idle_window(ms(150), ms(40)), ms(1200));
        assert_eq!(fast_idle_window(ms(70), ms(275)), ms(2200));
    }

    #[test]
    fn adaptive_start_uses_actual_rate_cost_and_caps() {
        let mut opts = DownloadOptions::new("https://example.org/file", ".");
        let mib = 1 << 20;
        let decide =
            |o: &DownloadOptions| Startup::for_transfer(o, "HTTP/2", "https", 48 * mib, RAMP_FAR);
        assert_eq!(decide(&opts), Startup::Immediate);
        opts.auto_max = Some(16);
        let plan = decide(&opts);
        assert!(plan.compare());
        assert!(!plan.worth_expanding(44 * mib, 10e6, RAMP_FAR, 0));
        assert!(plan.worth_expanding(44 * mib, 1e6, RAMP_FAR, 0));
        assert!(!plan.worth_expanding(44 * mib, 1e6, RAMP_FAR, 1_000_000));
        assert!(!plan.worth_expanding(mib - 1, 0.0, RAMP_FAR, 0));
        assert!(plan.worth_expanding(20 * mib, 1e6, RAMP_FAR, 0));
        assert!(!plan.worth_expanding(20 * mib, 1e6, Duration::from_secs(2), 0));
        opts.best_connections = Some(1);
        assert!(!decide(&opts).worth_expanding(20 * mib, 1e6, RAMP_FAR, 0));
        assert!(decide(&opts).worth_expanding(1024 * mib, 1e6, RAMP_FAR, 0));
        opts.connections = 3;
        assert_eq!(decide(&opts), Startup::Immediate);
        opts.connections = DEFAULT_CONNECTIONS;
        opts.auto_max = Some(2);
        assert_eq!(decide(&opts), Startup::Immediate);
    }

    #[test]
    fn h2_does_not_split_short_transfers_just_to_test_more_connections() {
        let ttfb = Duration::from_millis(170);
        let settle = ttfb * 5;
        assert!(!h2_trial_worthwhile(11.0, ttfb, settle));
        assert!(h2_trial_worthwhile(20.0, ttfb, settle));
        assert!(!h2_trial_worthwhile(
            20.0,
            Duration::from_millis(400),
            Duration::from_secs(2)
        ));
    }

    #[test]
    fn only_small_cached_h2_uses_two_streams_and_respects_limits() {
        let mut opts = DownloadOptions::new("https://example.org/file", ".");
        opts.auto_max = Some(16);
        assert_eq!(opts.initial_streams(4, 4 * AUTO_HEAD, true), 2);
        assert_eq!(opts.initial_streams(1, 4 * AUTO_HEAD, true), 1);
        assert_eq!(opts.initial_streams(4, 4 * AUTO_HEAD + 1, true), 4);
        assert_eq!(opts.initial_streams(4, 2 * AUTO_HEAD, false), 4);
        opts.best_connections = Some(4);
        assert_eq!(opts.initial_streams(4, 2 * AUTO_HEAD, true), 4);
        opts.best_connections = None;
        opts.auto_max = None;
        assert_eq!(opts.initial_streams(8, 2 * AUTO_HEAD, true), 8);
    }

    #[test]
    fn remote_h2_measures_four_first_without_exceeding_the_learned_limit() {
        let mut opts = DownloadOptions::new("https://example.org/file", ".");
        opts.auto_max = Some(16);
        assert_eq!(opts.connection_plan("HTTP/2", RAMP_FAR), (4, Some(16)));
        assert_eq!(opts.connection_plan("HTTP/1.1", RAMP_FAR), (8, Some(16)));
        assert_eq!(
            opts.connection_plan("HTTP/2", Duration::ZERO),
            (8, Some(16))
        );
        opts.auto_max = Some(8);
        assert_eq!(opts.connection_plan("HTTP/2", RAMP_FAR), (4, Some(8)));
        opts.best_connections = Some(8);
        assert_eq!(opts.connection_plan("HTTP/2", RAMP_FAR), (8, None));
        opts.best_connections = None;
        opts.auto_max = None;
        assert_eq!(opts.connection_plan("HTTP/2", RAMP_FAR), (8, None));
        opts.connections = 2;
        assert_eq!(opts.connection_plan("HTTP/2", RAMP_FAR), (2, None));
    }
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

#[cfg(test)]
mod fan_tests {
    use super::*;

    #[test]
    fn fan_shares_only_when_a_round_trip_is_saved() {
        // İlk pencereye sığan dosyada ikinci istek boşunadır.
        const LINE: f64 = 1.7e6;
        const COLD: (u64, u64) = (FIRST_WINDOW, FIRST_WINDOW);
        assert_eq!(fan_plan(FIRST_WINDOW, 4, 1, COLD, LINE), None);
        for size in (1..400u64).map(|i| i * 40_000) {
            if let Some((n, share)) = fan_plan(size, 4, 1, COLD, LINE) {
                // Öteki bağlantılar iki tur geriden gelince ilkinin payı büyür.
                assert!(
                    fan_plan(size, n, 2, COLD, LINE).is_none_or(|(m, late)| m < n || late > share)
                );
                assert!((2..=4).contains(&n), "{size}: {n}");
                // İlk bağlantı bir tur önde: payı eşit paydan büyük, ama tamamı değil.
                assert!(share > 1.0 / n as f64 && share < 1.0, "{size}: {share}");
            }
        }
        assert!(fan_plan(1_500_000, 4, 1, COLD, LINE).is_some());
        assert!(fan_plan(1_500_000, 4, 2, COLD, LINE).is_some());
        assert_eq!(fan_plan(1_500_000, 1, 1, COLD, LINE), None);
        // Hattı dolduramayan dosyada ötekiler ilkiyle birlikte biter, payları küçülmez.
        let (n, near) = fan_plan(56_748, 4, 1, COLD, 450e3).unwrap();
        assert_eq!(n, 3, "dördüncü bağlantı 0,14 tur kazandırır");
        let (_, full) = fan_plan(56_748, 4, 1, COLD, 50e3).unwrap();
        assert!(near < 0.66 && full > 0.72, "{near} {full}");
        // Ötekiler ilk bağlantıdan önce biter: payının ardından gelen gereksiz veri onların son
        // paketlerini düşürmesin.
        let (n, share) = fan_plan(2_826_319, 4, 1, COLD, LINE).unwrap();
        let turns = |bytes: f64| (bytes / FIRST_WINDOW as f64 + 1.0).log2();
        let own = turns(2_826_319.0 * share);
        let others = 1.0 + turns(2_826_319.0 * (1.0 - share) / (n - 1) as f64);
        assert!(
            n == 4 && (own - others - FAN_EARLY).abs() < 0.01,
            "{n} {own} {others}"
        );
        // Isınmış bağlantılar aynı dosyayı daha az turda, hepsi birlikte taşır.
        let (n, share) = fan_plan(1_500_000, 5, 1, (75_000, 75_000), LINE).unwrap();
        assert!(n == 5 && share > 0.2 && share < 0.5, "{n} {share}");
        assert_eq!(fan_plan(300_000, 5, 1, (300_000, 300_000), LINE), None);
        // İki turluk iş: ilkinin payı kendi iki turuna (penceresinin üç katı), ötekilerinki birer
        // pencereye sığar.
        let (n, share) = fan_plan(1_500_000, 4, 1, (380_000, 250_000), LINE).unwrap();
        let (first, other) = (1_500.0 * share, 1_500.0 * (1.0 - share) / 3.0);
        assert!(
            n == 4 && first > 750.0 && first <= 1140.0 && other <= 250.0,
            "{n} {first} {other}"
        );
    }

    #[test]
    fn idle_connections_cool_by_halves() {
        let ms = Duration::from_millis;
        let after = |gap| cooled(383_000, ms(gap) + ms(215), ms(215)) / 1000;
        assert_eq!([150, 300, 600, 1000].map(after), [383, 191, 191, 95]);
        assert_eq!(
            cooled(383_000, Duration::from_secs(60), ms(215)),
            FIRST_WINDOW
        );
    }

    #[test]
    fn sharing_follows_the_measured_line_and_round_trip() {
        let fan = |us: u64| Fan {
            network: Network::default(),
            trusted: Vec::new(),
            extra: 3,
            far: None,
            resolved: None,
            connect_us: Some(Arc::new(AtomicU64::new(us))),
            reused: None,
            warm: false,
            whole: false,
            mates: Mutex::default(),
            open: Mutex::default(),
        };
        let url = reqwest::Url::parse("https://a.example/f").unwrap();
        let ms = Duration::from_millis;
        let far = fan(400_000);
        assert!(far.worthwhile() && far.shares(1_500_000, &url, ms(620)));
        assert!(far.shares(4_500_000, &url, ms(620)) && !far.shares(5_500_000, &url, ms(620)));
        // Hızlı hatta aynı uzaklıkta daha büyük dosya da turlarla sınırlıdır.
        far.network.record_line(50e6);
        assert!(far.shares(15_000_000, &url, ms(620)));
        assert!(!far.shares(FAN_SMALL + 1, &url, ms(6200)));
        assert!(!fan(30_000).worthwhile());
        // Penceresi açık bağlantı soğuklarla paylaşmaz.
        let mut hot = fan(400_000);
        hot.connect_us = None;
        hot.reused = Some(Reused {
            cold: ms(620),
            idle: ms(150),
            carried: 300_000,
            mates: 0,
            shared: (300_000, ms(150)),
        });
        assert!(!hot.shares(1_500_000, &url, ms(210)));
        // Bölünen dosyadan kalan bağlantı yalnız kendi payı kadar ısınmıştır; ötekiler de
        // bekliyorsa sıradaki dosyayı hepsi taşır.
        let r = hot.reused.as_mut().unwrap();
        r.mates = 3;
        assert_eq!(hot.windows(ms(210)), (4, 1, (300_000, 150_000)));
        assert!(hot.shares(1_500_000, &url, ms(210)));
        assert!(!hot.shares(5_500_000, &url, ms(210)));
        assert_eq!(
            hot.windows(ms(620)),
            (usize::MAX, 1, (FIRST_WINDOW, FIRST_WINDOW))
        );
        // Sunucunun öğrenilen üst sınırı 4'ten 8'e çıktı. İlk yanıttan önce
        // dört gereksiz el sıkışma başlatma. Soğukta plan geçerliliğini korur.
        hot.extra = 7;
        assert_eq!(hot.fresh_count(3), 0);
        assert_eq!(hot.fresh_count(1), 6);
        assert_eq!(hot.fresh_count(0), 7);
        hot.reused.as_mut().unwrap().shared = (FIRST_WINDOW, ms(10));
        assert_eq!(hot.fresh_count(3), 4);
        hot.reused.as_mut().unwrap().shared = (300_000, IDLE_WINDOW);
        assert_eq!(hot.fresh_count(3), 4);
        hot.extra = 3;
        // Bağlantıların TCP penceresi kapansa da TLS zaten hazır.
        hot.reused.as_mut().unwrap().shared = (100_000, ms(1_500));
        assert_eq!(hot.windows(ms(210)).1, 1);
        hot.reused.as_mut().unwrap().mates = 1;
        assert_eq!(hot.windows(ms(210)).1, 2);
        hot.reused.as_mut().unwrap().mates = 0;
        // Sunucu boş bağlantıyı kapatmış: yeniden kurulan soğuktur.
        assert!(hot.shares(1_500_000, &url, ms(620)));
        assert!(!hot.ready(ms(620)) && hot.ready(ms(210)));
        // Uzun süre boş kalan bağlantı açık olsa da yeniden yavaş başlar.
        hot.reused.as_mut().unwrap().idle = ms(600);
        assert!(hot.shares(1_500_000, &url, ms(210)));
        // Tıklamadan önce kurulan, hiç kullanılmamış bağlantı da soğuktur.
        let mut warm = fan(400_000);
        warm.warm = true;
        assert!(warm.shares(1_500_000, &url, ms(210)));
        hot.whole = true;
        assert!(!hot.shares(1_500_000, &url, ms(620)));
    }

    #[test]
    fn one_late_answer_does_not_make_the_server_far() {
        let ms = Duration::from_millis;
        assert_eq!(cold_setup(ms(64), ms(21)), ms(64));
        assert_eq!(cold_setup(ms(64), ms(237)), ms(64));
        assert_eq!(cold_setup(ms(237), ms(150)), ms(150));
    }

    #[test]
    fn recovered_flow_does_not_split_after_a_brief_pause() {
        let t = Instant::now();
        let half = Duration::from_millis(200);
        let mut samples =
            std::collections::VecDeque::from([(t, 0), (t + half, 0), (t + half * 2, 1_100_000)]);
        let peak = 10e6;
        assert!(flow_collapsed(2.75e6, peak, 64 << 20));
        assert!(recovered(&samples, half, peak));
        samples[1].1 = 1_000_000;
        assert!(!recovered(&samples, half, peak));
    }

    #[test]
    fn collapse_is_a_sharp_fall_not_a_slow_server() {
        let rtt = Duration::from_millis(200);
        let t = Instant::now();
        let run = |steps: &[u64]| {
            let (mut f, mut sum) = (Flow::new(rtt), 0);
            (steps.iter().enumerate())
                .map(|(i, n)| {
                    sum += n;
                    f.collapsed(sum, t + Duration::from_millis(50 * i as u64))
                })
                .collect::<Vec<_>>()
        };
        // Baştan beri yavaş sunucu.
        assert!(run(&[8000; 60]).iter().all(Option::is_none));
        // Hızlanırken turlar arasındaki olağan boşluk (tur başına bir küme).
        let mut burst = Vec::new();
        for k in 0..8 {
            burst.extend([14_000u64 << k, 0, 0, 0]);
        }
        assert!(run(&burst).iter().all(Option::is_none));
        // Megabaytlardan tur başına 8 KB'a düşüş.
        burst.extend([0, 0, 8000, 0, 0, 0, 8000, 0]);
        assert!(run(&burst).last().unwrap().is_some_and(|got| got <= 16_000));
    }
}
