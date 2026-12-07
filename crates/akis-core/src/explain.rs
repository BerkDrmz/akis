//! Hata açıklayıcı (§13 madde 10): her hata kodu için insan diliyle neden ve düzeltme önerileri.
//!
//! Kod, hatanın üretildiği yerde (`DownloadError::code`) belirlenir ve kayıtla birlikte saklanır;
//! metinler buradan gelir. Böylece masaüstü, komut satırı ve ileride MCP aynı açıklamayı verir.

use serde::{Deserialize, Serialize};

/// Kararlı hata kodu (veritabanında metin olarak: `dns`, `forbidden`...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    BadUrl,
    Insecure,
    /// HTTP 401.
    Auth,
    /// HTTP 403.
    Forbidden,
    /// HTTP 404 / 410.
    NotFound,
    /// HTTP 407.
    ProxyAuth,
    /// HTTP 429 / 503.
    RateLimited,
    /// HTTP 5xx.
    Server,
    /// Diğer HTTP durumları.
    Http,
    BadRange,
    Changed,
    /// Yeni bağlantı aynı dosyayı vermiyor (C10 denetimi).
    LinkMismatch,
    LinkExpired,
    Checksum,
    Cert,
    /// Sertifikanın süresi dolmuş ya da henüz geçerli değil (çoğu zaman saat yanlış).
    CertTime,
    Proxy,
    Interface,
    Dns,
    DnsTemp,
    Timeout,
    ConnRefused,
    /// Bağlantı yarıda kesildi (sunucu, güvenlik duvarı ya da antivirüs).
    ConnReset,
    Offline,
    Stalled,
    Network,
    DiskFull,
    Permission,
    BadPath,
    Disk,
    Unknown,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::BadUrl => "bad_url",
            Code::Insecure => "insecure",
            Code::Auth => "auth",
            Code::Forbidden => "forbidden",
            Code::NotFound => "not_found",
            Code::ProxyAuth => "proxy_auth",
            Code::RateLimited => "rate_limited",
            Code::Server => "server",
            Code::Http => "http",
            Code::BadRange => "bad_range",
            Code::Changed => "changed",
            Code::LinkMismatch => "link_mismatch",
            Code::LinkExpired => "link_expired",
            Code::Checksum => "checksum",
            Code::Cert => "cert",
            Code::CertTime => "cert_time",
            Code::Proxy => "proxy",
            Code::Interface => "interface",
            Code::Dns => "dns",
            Code::DnsTemp => "dns_temp",
            Code::Timeout => "timeout",
            Code::ConnRefused => "conn_refused",
            Code::ConnReset => "conn_reset",
            Code::Offline => "offline",
            Code::Stalled => "stalled",
            Code::Network => "network",
            Code::DiskFull => "disk_full",
            Code::Permission => "permission",
            Code::BadPath => "bad_path",
            Code::Disk => "disk",
            Code::Unknown => "unknown",
        }
    }

    pub const ALL: [Code; 31] = [
        Code::BadUrl,
        Code::Insecure,
        Code::Auth,
        Code::Forbidden,
        Code::NotFound,
        Code::ProxyAuth,
        Code::RateLimited,
        Code::Server,
        Code::Http,
        Code::BadRange,
        Code::Changed,
        Code::LinkMismatch,
        Code::LinkExpired,
        Code::Checksum,
        Code::Cert,
        Code::CertTime,
        Code::Proxy,
        Code::Interface,
        Code::Dns,
        Code::DnsTemp,
        Code::Timeout,
        Code::ConnRefused,
        Code::ConnReset,
        Code::Offline,
        Code::Stalled,
        Code::Network,
        Code::DiskFull,
        Code::Permission,
        Code::BadPath,
        Code::Disk,
        Code::Unknown,
    ];

    /// Veritabanındaki metinden; bilinmeyen (daha yeni sürümün yazdığı) kod `Unknown` olur.
    pub fn parse(s: &str) -> Code {
        Code::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .unwrap_or(Code::Unknown)
    }

    /// HTTP durum kodundan.
    pub fn from_status(status: u16) -> Code {
        match status {
            401 => Code::Auth,
            403 => Code::Forbidden,
            404 | 410 => Code::NotFound,
            407 => Code::ProxyAuth,
            429 | 503 => Code::RateLimited,
            500..=599 => Code::Server,
            _ => Code::Http,
        }
    }

    /// Disk hatasından.
    pub fn from_io(e: &std::io::Error) -> Code {
        use std::io::ErrorKind as K;
        match e.kind() {
            K::StorageFull | K::QuotaExceeded | K::FileTooLarge => Code::DiskFull,
            K::PermissionDenied | K::ReadOnlyFilesystem => Code::Permission,
            K::InvalidFilename | K::InvalidInput | K::NotADirectory | K::IsADirectory => {
                Code::BadPath
            }
            _ => Code::Disk,
        }
    }
}

/// Tek tıkla yapılabilecek düzeltme. Arayüz her birini bir düğmeye bağlar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fix {
    /// Yeniden dene.
    Retry,
    /// Sayfadan yeni bağlantı al, doğrulanıp kaldığı yerden sürsün.
    NewLink,
    /// Site girişi ekle (kullanıcı adı, parola).
    SignIn,
    /// İndirmenin bağlantı ayarları (UA, Referer, çerez, bağlantı sayısı).
    ConnectionSettings,
    /// Sertifikayı incele, istenirse yalnızca bu parmak izine güven.
    Certificate,
    /// Sistemin tarih ve saat ayarları.
    Clock,
    /// Ağ ayarları (proxy, DNS, bağdaştırıcı).
    NetworkSettings,
    /// Eldeki kısmı sil, baştan indir.
    Restart,
    /// Başka klasöre taşı (Özellikler).
    Relocate,
    /// Klasörü göster.
    RevealFolder,
    /// "Neden indiremiyorum?" ağ teşhisi.
    Diagnose,
}

impl Fix {
    pub fn label(self) -> &'static str {
        match self {
            Fix::Retry => "Yeniden dene",
            Fix::NewLink => "Yeni bağlantı ver",
            Fix::SignIn => "Site girişi ekle",
            Fix::ConnectionSettings => "Bağlantı ayarları",
            Fix::Certificate => "Sertifikaya bak",
            Fix::Clock => "Saat ayarlarını aç",
            Fix::NetworkSettings => "Ağ ayarları",
            Fix::Restart => "Baştan indir",
            Fix::Relocate => "Başka klasöre taşı",
            Fix::RevealFolder => "Klasörü göster",
            Fix::Diagnose => "Bağlantıyı sına",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FixAction {
    pub kind: Fix,
    pub label: &'static str,
}

/// Bir hatanın açıklaması.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Explanation {
    pub code: Code,
    /// Kısa başlık: "Site adı bulunamadı".
    pub title: &'static str,
    /// Neden ve ne yapılabileceği, bir iki cümle.
    pub why: &'static str,
    /// Önerilen düzeltmeler; ilki birincil.
    pub fixes: Vec<FixAction>,
    /// Ağ teşhisi bu hatada işe yarar mı?
    pub network: bool,
}

/// Kodun açıklaması. Metinler kısa, suçlamasız ve yapılacak şeyi söyler.
pub fn explain(code: Code) -> Explanation {
    use Fix::*;
    let (title, why, fixes): (&str, &str, &[Fix]) = match code {
        Code::BadUrl => (
            "Adres geçersiz",
            "Bağlantı eksik ya da bozuk kopyalanmış görünüyor. Sayfadan bağlantıyı yeniden kopyalayın.",
            &[NewLink],
        ),
        Code::Insecure => (
            "Şifresiz bağlantı kullanılmadı",
            "Bu adres şifresiz (http://) ya da şifresiz bir adrese yönlendiriyor. Araya giren biri dosyayı değiştirebileceği için Akış bunu kullanmaz. Sitenin https:// bağlantısı varsa onu verin.",
            &[NewLink],
        ),
        Code::Auth => (
            "Site giriş istiyor",
            "Sunucu bu dosya için kullanıcı adı ve parola bekliyor. Girişi ekleyince Akış parolayı sistemin anahtar deposunda saklar ve yalnızca bu siteye gönderir.",
            &[SignIn, Retry],
        ),
        Code::Forbidden => (
            "Site isteği reddetti",
            "Sunucu dosyaya erişimi engelledi (HTTP 403). Çoğu zaman bağlantının süresi dolmuştur; bazı siteler de yalnızca tarayıcıdan ya da kendi sayfasından (Referer) gelen istekleri kabul eder.",
            &[NewLink, ConnectionSettings, Diagnose],
        ),
        Code::NotFound => (
            "Dosya sunucuda yok",
            "Adres artık bir dosya göstermiyor (HTTP 404). Dosya kaldırılmış ya da bağlantının süresi dolmuş olabilir; sayfadan yeni bağlantı alın.",
            &[NewLink],
        ),
        Code::ProxyAuth => (
            "Proxy giriş istiyor",
            "Aradaki proxy sunucusu kullanıcı adı ve parola bekliyor (HTTP 407). Proxy adresine kullanıcı adını ve parolayı ekleyin.",
            &[NetworkSettings, Diagnose],
        ),
        Code::RateLimited => (
            "Site şimdilik istek kabul etmiyor",
            "Sunucu çok fazla istek aldığını söylüyor. Akış siteyi bir süre dinlendirir; biraz sonra yeniden deneyin ya da bağlantı sayısını azaltın.",
            &[Retry, ConnectionSettings],
        ),
        Code::Server => (
            "Sunucuda sorun var",
            "Sunucu kendi tarafında bir hata bildirdi (HTTP 5xx). Bu genellikle geçicidir; biraz sonra yeniden deneyin.",
            &[Retry],
        ),
        Code::Http => (
            "Sunucu beklenmedik yanıt verdi",
            "Sunucu dosya yerine başka bir yanıt döndürdü. Bağlantı doğru mu, sayfadan yeniden kopyalayarak deneyin.",
            &[Retry, NewLink, Diagnose],
        ),
        Code::BadRange => (
            "Sunucu parçalı indirmeyi bozuyor",
            "Sunucu istenen parça yerine başka bir parça gönderdi. Bağlantı sayısını 1'e indirip yeniden deneyin ya da baştan indirin.",
            &[ConnectionSettings, Restart],
        ),
        Code::Changed => (
            "Dosya sunucuda değişmiş",
            "İndirme sürerken sunucudaki dosya değişti. Eldeki kısım güvenle saklanıyor; yeni sürümü istiyorsanız baştan indirin.",
            &[Restart, NewLink],
        ),
        Code::LinkMismatch => (
            "Bu adres aynı dosyayı vermiyor",
            "Verilen yeni bağlantı başka bir dosyayı ya da bir web sayfasını gösteriyor. Aynı dosyanın bağlantısını sayfadan yeniden alın.",
            &[NewLink],
        ),
        Code::LinkExpired => (
            "Bağlantının süresi dolmuş",
            "Yarıda kalan indirmenin adresi artık dosyayı vermiyor. Sayfadan yeni bağlantıyı alıp verin; aynı dosya olduğu doğrulanır ve kaldığı yerden sürer.",
            &[NewLink],
        ),
        Code::Checksum => (
            "Dosya doğrulanamadı",
            "İnen dosyanın özeti beklenenle tutmuyor; dosya bozulmuş ya da değiştirilmiş olabilir. Açmadan önce baştan indirin.",
            &[Restart],
        ),
        Code::Cert => (
            "Sitenin kimliği doğrulanamadı",
            "Sunucunun sertifikası güvenilir bulunmadı. Kurum ağı ya da antivirüs HTTPS trafiğini inceliyor olabilir; nadiren biri araya giriyordur. Bağlantıyı sınayıp nedenini görün.",
            &[Diagnose, Certificate],
        ),
        Code::CertTime => (
            "Sertifikanın tarihi tutmuyor",
            "Sertifikanın süresi dolmuş ya da henüz geçerli değil. Bilgisayarın tarihi veya saati yanlışsa bu hata çıkar; önce saati denetleyin.",
            &[Clock, Diagnose, Certificate],
        ),
        Code::Proxy => (
            "Proxy'ye ulaşılamadı",
            "Ayarlı proxy sunucusu yanıt vermedi ya da isteği reddetti. Proxy adresini denetleyin ya da proxy'yi kapatıp deneyin.",
            &[NetworkSettings, Diagnose],
        ),
        Code::Interface => (
            "Ağ bağdaştırıcısı yok",
            "İndirmeler yalnızca seçili bağdaştırıcıdan çıkacak şekilde ayarlı, ama o bağdaştırıcı şu an yok ya da kapalı (VPN kapanmış olabilir). Trafik başka yoldan gönderilmedi.",
            &[NetworkSettings],
        ),
        Code::Dns => (
            "Site adı bulunamadı",
            "Adres çözümlenemedi. Ad yanlış yazılmış, internet kesik ya da DNS sağlayıcınız bu siteyi engelliyor olabilir; şifreli DNS (DoH) çoğu zaman engeli aşar.",
            &[Diagnose, NetworkSettings],
        ),
        Code::DnsTemp => (
            "Ad şu an çözümlenemiyor",
            "DNS sunucusu geçici olarak yanıt vermiyor. Biraz sonra yeniden deneyin; sürerse başka bir DNS seçin.",
            &[Retry, Diagnose, NetworkSettings],
        ),
        Code::Timeout => (
            "Sunucu yanıt vermedi",
            "İstek zamanında yanıtlanmadı. Ağ yavaş olabilir ya da bir güvenlik duvarı veya antivirüs bağlantıyı tutuyor olabilir.",
            &[Retry, Diagnose],
        ),
        Code::ConnRefused => (
            "Sunucu bağlantıyı reddetti",
            "Sunucu bu adreste bağlantı kabul etmiyor. Site kapalı olabilir; adres ve bağlantı noktası doğru mu bakın.",
            &[Retry, Diagnose],
        ),
        Code::ConnReset => (
            "Bağlantı yarıda kesildi",
            "Sunucuyla bağlantı beklenmedik biçimde koptu. Sunucu, bir güvenlik duvarı ya da antivirüs bağlantıyı kesmiş olabilir; kaldığı yerden yeniden deneyin.",
            &[Retry, Diagnose],
        ),
        Code::Offline => (
            "İnternete ulaşılamıyor",
            "Bilgisayarın ağ bağlantısı yok gibi görünüyor. Bağlantı gelince yeniden deneyin.",
            &[Retry, Diagnose],
        ),
        Code::Stalled => (
            "İndirme ilerlemiyor",
            "Bağlantı açık ama veri gelmiyor. Kaldığı yerden yeniden deneyin; sürerse bağlantı sayısını azaltın.",
            &[Retry, ConnectionSettings],
        ),
        Code::Network => (
            "Ağ hatası",
            "İndirme sırasında ağda bir sorun çıktı. Kaldığı yerden yeniden deneyin; sürerse bağlantıyı sınayın.",
            &[Retry, Diagnose],
        ),
        Code::DiskFull => (
            "Diskte yer kalmadı",
            "Dosyanın yazıldığı diskte yer yok. Yer açın ya da indirmeyi başka bir diske taşıyın; inen kısım korunur.",
            &[Relocate, RevealFolder],
        ),
        Code::Permission => (
            "Klasöre yazılamıyor",
            "Akış'ın bu klasöre yazma izni yok ya da disk salt okunur. Başka bir klasöre taşıyın ya da Sistem Ayarları'nda Akış'a dosya erişimi verin.",
            &[Relocate, RevealFolder],
        ),
        Code::BadPath => (
            "Dosya yolu kullanılamıyor",
            "Dosya adı ya da klasör yolu bu disk için uygun değil (çok uzun ya da yasak karakter). Başka bir ada veya klasöre taşıyın.",
            &[Relocate],
        ),
        Code::Disk => (
            "Disk hatası",
            "Dosya yazılırken disk bir hata bildirdi. Disk çıkarılmış ya da bağlantısı kopmuş olabilir; yeniden deneyin ya da başka bir klasöre taşıyın.",
            &[Retry, Relocate],
        ),
        Code::Unknown => (
            "İndirme tamamlanamadı",
            "Beklenmedik bir hata oldu. Yeniden deneyin; sürerse bağlantıyı sınayın.",
            &[Retry, Diagnose],
        ),
    };
    Explanation {
        code,
        title,
        why,
        network: fixes.contains(&Diagnose),
        fixes: fixes
            .iter()
            .map(|&kind| FixAction {
                kind,
                label: kind.label(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_unknown_is_safe() {
        for c in Code::ALL {
            assert_eq!(Code::parse(c.as_str()), c);
            assert_eq!(
                serde_json::to_value(c).unwrap(),
                serde_json::Value::String(c.as_str().into())
            );
        }
        assert_eq!(Code::parse("gelecekte_eklenen"), Code::Unknown);
    }

    #[test]
    fn every_code_has_text_and_a_way_forward() {
        for c in Code::ALL {
            let e = explain(c);
            assert!(!e.title.is_empty() && e.why.len() > 20, "{c:?}");
            assert!(!e.fixes.is_empty(), "{c:?} düzeltmesiz");
        }
    }

    #[test]
    fn http_and_disk_errors_map_to_codes() {
        assert_eq!(Code::from_status(401), Code::Auth);
        assert_eq!(Code::from_status(410), Code::NotFound);
        assert_eq!(Code::from_status(502), Code::Server);
        assert_eq!(Code::from_status(418), Code::Http);
        let io = |k| std::io::Error::from(k);
        assert_eq!(
            Code::from_io(&io(std::io::ErrorKind::StorageFull)),
            Code::DiskFull
        );
        assert_eq!(
            Code::from_io(&io(std::io::ErrorKind::PermissionDenied)),
            Code::Permission
        );
    }
}
