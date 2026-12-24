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
    /// Video için gereken araç (yt-dlp, FFmpeg) yok ya da çalışmıyor.
    VideoTool,
    /// Video sitesi oturum istiyor.
    VideoLogin,
    /// Video kaldırılmış, bölgeye kapalı ya da korumalı.
    VideoUnavailable,
    /// Sayfada indirilebilir video yok.
    VideoUnsupported,
    /// Site geri çevirdi ya da yt-dlp eskidi.
    VideoFailed,
    /// Galeri için gereken gallery-dl yok ya da çalışmıyor.
    GalleryTool,
    /// Galeri sitesi oturum istiyor.
    GalleryLogin,
    /// Adreste resim yok ya da site desteklenmiyor.
    GalleryEmpty,
    /// Resimlerin bir kısmı inmedi.
    GalleryPartial,
    /// Galeri sitesi geri çevirdi.
    GalleryFailed,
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
            Code::VideoTool => "video_tool",
            Code::VideoLogin => "video_login",
            Code::VideoUnavailable => "video_unavailable",
            Code::VideoUnsupported => "video_unsupported",
            Code::VideoFailed => "video_failed",
            Code::GalleryTool => "gallery_tool",
            Code::GalleryLogin => "gallery_login",
            Code::GalleryEmpty => "gallery_empty",
            Code::GalleryPartial => "gallery_partial",
            Code::GalleryFailed => "gallery_failed",
            Code::Unknown => "unknown",
        }
    }

    pub const ALL: [Code; 41] = [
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
        Code::VideoTool,
        Code::VideoLogin,
        Code::VideoUnavailable,
        Code::VideoUnsupported,
        Code::VideoFailed,
        Code::GalleryTool,
        Code::GalleryLogin,
        Code::GalleryEmpty,
        Code::GalleryPartial,
        Code::GalleryFailed,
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
    /// Yalnızca bu sitede şifresiz HTTP'ye izin ver (site kuralı).
    AllowSite,
    /// Video araçlarını kur ya da güncelle, sonra yeniden dene.
    VideoTools,
    /// Video penceresini bu adresle aç (kalite, tarayıcı oturumu).
    VideoOptions,
    /// Galeri ekranını bu adresle aç (araç kurulumu, tarayıcı oturumu).
    GalleryOptions,
}

impl Fix {
    pub fn label(self) -> &'static str {
        self.label_in(false)
    }

    pub fn label_in(self, en: bool) -> &'static str {
        if en {
            match self {
                Fix::Retry => "Try again",
                Fix::NewLink => "Provide a new link",
                Fix::SignIn => "Add site sign-in",
                Fix::ConnectionSettings => "Connection settings",
                Fix::Certificate => "Inspect certificate",
                Fix::Clock => "Open Date & Time settings",
                Fix::NetworkSettings => "Network settings",
                Fix::Restart => "Download from scratch",
                Fix::Relocate => "Move to another folder",
                Fix::RevealFolder => "Show folder",
                Fix::Diagnose => "Test connection",
                Fix::AllowSite => "Allow this site",
                Fix::VideoTools => "Update video tools",
                Fix::VideoOptions => "Video options",
                Fix::GalleryOptions => "Gallery options",
            }
        } else {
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
                Fix::AllowSite => "Bu siteye izin ver",
                Fix::VideoTools => "Video araçlarını güncelle",
                Fix::VideoOptions => "Video seçenekleri",
                Fix::GalleryOptions => "Galeri seçenekleri",
            }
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

/// Kodun açıklaması (Türkçe).
pub fn explain(code: Code) -> Explanation {
    explain_in(code, false)
}

/// Kodun açıklaması (`en = true` İngilizce, `false` Türkçe). Metinler kısa, suçlamasız ve
/// yapılacak şeyi söyler.
pub fn explain_in(code: Code, en: bool) -> Explanation {
    use Fix::*;
    let (title, why, fixes): (&str, &str, &[Fix]) = match code {
        Code::BadUrl => (
            if en {
                "Invalid address"
            } else {
                "Adres geçersiz"
            },
            if en {
                "The link looks incomplete or malformed. Copy the link again from the page."
            } else {
                "Bağlantı eksik ya da bozuk kopyalanmış görünüyor. Sayfadan bağlantıyı yeniden kopyalayın."
            },
            &[NewLink],
        ),
        Code::Insecure => (
            if en {
                "Unencrypted connection not used"
            } else {
                "Şifresiz bağlantı kullanılmadı"
            },
            if en {
                "This address is unencrypted (http://) or redirects to an unencrypted address. Because someone on the network could alter the file, Akış does not use it by default. If the site offers an https:// link, use that instead; if you trust the site, you can allow just this site."
            } else {
                "Bu adres şifresiz (http://) ya da şifresiz bir adrese yönlendiriyor. Araya giren biri dosyayı değiştirebileceği için Akış bunu kullanmaz. Sitenin https:// bağlantısı varsa onu verin; siteye güveniyorsanız yalnızca bu siteye izin verebilirsiniz."
            },
            &[AllowSite, NewLink],
        ),
        Code::Auth => (
            if en {
                "Site requires sign-in"
            } else {
                "Site giriş istiyor"
            },
            if en {
                "The server expects a username and password for this file. Once you sign in, Akış stores the password in the system keychain and sends it only to this site."
            } else {
                "Sunucu bu dosya için kullanıcı adı ve parola bekliyor. Girişi ekleyince Akış parolayı sistemin anahtar deposunda saklar ve yalnızca bu siteye gönderir."
            },
            &[SignIn, Retry],
        ),
        Code::Forbidden => (
            if en {
                "Site refused the request"
            } else {
                "Site isteği reddetti"
            },
            if en {
                "The server denied access to the file (HTTP 403). Often the link has expired; some sites also only accept requests from a browser or from their own page (Referer)."
            } else {
                "Sunucu dosyaya erişimi engelledi (HTTP 403). Çoğu zaman bağlantının süresi dolmuştur; bazı siteler de yalnızca tarayıcıdan ya da kendi sayfasından (Referer) gelen istekleri kabul eder."
            },
            &[NewLink, ConnectionSettings, Diagnose],
        ),
        Code::NotFound => (
            if en {
                "File not found on server"
            } else {
                "Dosya sunucuda yok"
            },
            if en {
                "This address no longer points to a file (HTTP 404). The file may have been removed or the link may have expired; get a fresh link from the page."
            } else {
                "Adres artık bir dosya göstermiyor (HTTP 404). Dosya kaldırılmış ya da bağlantının süresi dolmuş olabilir; sayfadan yeni bağlantı alın."
            },
            &[NewLink],
        ),
        Code::ProxyAuth => (
            if en {
                "Proxy requires sign-in"
            } else {
                "Proxy giriş istiyor"
            },
            if en {
                "The proxy server requires a username and password (HTTP 407). Add the credentials to the proxy address."
            } else {
                "Aradaki proxy sunucusu kullanıcı adı ve parola bekliyor (HTTP 407). Proxy adresine kullanıcı adını ve parolayı ekleyin."
            },
            &[NetworkSettings, Diagnose],
        ),
        Code::RateLimited => (
            if en {
                "Site is not accepting requests right now"
            } else {
                "Site şimdilik istek kabul etmiyor"
            },
            if en {
                "The server says it received too many requests. Akış rests the site for a while; try again shortly or lower the number of connections."
            } else {
                "Sunucu çok fazla istek aldığını söylüyor. Akış siteyi bir süre dinlendirir; biraz sonra yeniden deneyin ya da bağlantı sayısını azaltın."
            },
            &[Retry, ConnectionSettings],
        ),
        Code::Server => (
            if en {
                "Server error"
            } else {
                "Sunucuda sorun var"
            },
            if en {
                "The server reported an internal error (HTTP 5xx). This is usually temporary; try again shortly."
            } else {
                "Sunucu kendi tarafında bir hata bildirdi (HTTP 5xx). Bu genellikle geçicidir; biraz sonra yeniden deneyin."
            },
            &[Retry],
        ),
        Code::Http => (
            if en {
                "Unexpected server response"
            } else {
                "Sunucu beklenmedik yanıt verdi"
            },
            if en {
                "The server returned something other than the file. Check that the link is right, or copy it again from the page."
            } else {
                "Sunucu dosya yerine başka bir yanıt döndürdü. Bağlantı doğru mu, sayfadan yeniden kopyalayarak deneyin."
            },
            &[Retry, NewLink, Diagnose],
        ),
        Code::BadRange => (
            if en {
                "Server broke segmented download"
            } else {
                "Sunucu parçalı indirmeyi bozuyor"
            },
            if en {
                "The server returned a different byte range than requested. Lower connections to 1 and try again, or download from scratch."
            } else {
                "Sunucu istenen parça yerine başka bir parça gönderdi. Bağlantı sayısını 1'e indirip yeniden deneyin ya da baştan indirin."
            },
            &[ConnectionSettings, Restart],
        ),
        Code::Changed => (
            if en {
                "File changed on server"
            } else {
                "Dosya sunucuda değişmiş"
            },
            if en {
                "The file on the server changed while the download was in progress. The downloaded part is kept safely; start from scratch if you want the new version."
            } else {
                "İndirme sürerken sunucudaki dosya değişti. Eldeki kısım güvenle saklanıyor; yeni sürümü istiyorsanız baştan indirin."
            },
            &[Restart, NewLink],
        ),
        Code::LinkMismatch => (
            if en {
                "This address is not the same file"
            } else {
                "Bu adres aynı dosyayı vermiyor"
            },
            if en {
                "The new link points to a different file or a web page. Copy the link for the same file again from the page."
            } else {
                "Verilen yeni bağlantı başka bir dosyayı ya da bir web sayfasını gösteriyor. Aynı dosyanın bağlantısını sayfadan yeniden alın."
            },
            &[NewLink],
        ),
        Code::LinkExpired => (
            if en {
                "Link expired"
            } else {
                "Bağlantının süresi dolmuş"
            },
            if en {
                "The address for this unfinished download no longer serves the file. Provide a fresh link from the page; it will be verified as the same file and resume where it left off."
            } else {
                "Yarıda kalan indirmenin adresi artık dosyayı vermiyor. Sayfadan yeni bağlantıyı alıp verin; aynı dosya olduğu doğrulanır ve kaldığı yerden sürer."
            },
            &[NewLink],
        ),
        Code::Checksum => (
            if en {
                "File could not be verified"
            } else {
                "Dosya doğrulanamadı"
            },
            if en {
                "The downloaded file's checksum does not match the expected value; the file may be corrupted or altered. Download it again before opening."
            } else {
                "İnen dosyanın özeti beklenenle tutmuyor; dosya bozulmuş ya da değiştirilmiş olabilir. Açmadan önce baştan indirin."
            },
            &[Restart],
        ),
        Code::Cert => (
            if en {
                "Could not verify site identity"
            } else {
                "Sitenin kimliği doğrulanamadı"
            },
            if en {
                "The server's certificate is not trusted. This also happens when your internet provider blocks the site, or when a corporate network or antivirus inspects HTTPS traffic; rarely, someone may be intercepting the connection. Test the connection to see why."
            } else {
                "Sunucunun sertifikası güvenilir bulunmadı. İnternet sağlayıcınız siteyi engelliyorsa ya da kurum ağı veya antivirüs HTTPS trafiğini inceliyorsa da böyle olur; nadiren biri araya giriyordur. Bağlantıyı sınayıp nedenini görün."
            },
            &[Diagnose, Certificate],
        ),
        Code::CertTime => (
            if en {
                "Certificate date is not valid"
            } else {
                "Sertifikanın tarihi tutmuyor"
            },
            if en {
                "The certificate has expired or is not valid yet. This often happens when the computer's date or clock is wrong; check your clock first."
            } else {
                "Sertifikanın süresi dolmuş ya da henüz geçerli değil. Bilgisayarın tarihi veya saati yanlışsa bu hata çıkar; önce saati denetleyin."
            },
            &[Clock, Diagnose, Certificate],
        ),
        Code::Proxy => (
            if en {
                "Could not reach proxy"
            } else {
                "Proxy'ye ulaşılamadı"
            },
            if en {
                "The configured proxy server did not respond or refused the request. Check the proxy address or turn the proxy off and try again."
            } else {
                "Ayarlı proxy sunucusu yanıt vermedi ya da isteği reddetti. Proxy adresini denetleyin ya da proxy'yi kapatıp deneyin."
            },
            &[NetworkSettings, Diagnose],
        ),
        Code::Interface => (
            if en {
                "Network interface unavailable"
            } else {
                "Ağ bağdaştırıcısı yok"
            },
            if en {
                "Downloads are bound to a specific network interface, which is currently missing or down (your VPN may have disconnected). No traffic was sent another way."
            } else {
                "İndirmeler yalnızca seçili bağdaştırıcıdan çıkacak şekilde ayarlı, ama o bağdaştırıcı şu an yok ya da kapalı (VPN kapanmış olabilir). Trafik başka yoldan gönderilmedi."
            },
            &[NetworkSettings],
        ),
        Code::Dns => (
            if en {
                "Site name could not be found"
            } else {
                "Site adı bulunamadı"
            },
            if en {
                "The address could not be resolved. It may be misspelled, the internet may be down, or your DNS provider may be blocking the site; encrypted DNS (DoH) often bypasses DNS blocks."
            } else {
                "Adres çözümlenemedi. Ad yanlış yazılmış, internet kesik ya da DNS sağlayıcınız bu siteyi engelliyor olabilir; şifreli DNS (DoH) çoğu zaman engeli aşar."
            },
            &[Diagnose, NetworkSettings],
        ),
        Code::DnsTemp => (
            if en {
                "Could not resolve name right now"
            } else {
                "Ad şu an çözümlenemiyor"
            },
            if en {
                "The DNS server is temporarily not responding. Try again shortly, or pick a different DNS server if this keeps happening."
            } else {
                "DNS sunucusu geçici olarak yanıt vermiyor. Biraz sonra yeniden deneyin; sürerse başka bir DNS seçin."
            },
            &[Retry, Diagnose, NetworkSettings],
        ),
        Code::Timeout => (
            if en {
                "Server did not respond"
            } else {
                "Sunucu yanıt vermedi"
            },
            if en {
                "The request timed out. The network may be slow, or a firewall or antivirus may be holding the connection."
            } else {
                "İstek zamanında yanıtlanmadı. Ağ yavaş olabilir ya da bir güvenlik duvarı veya antivirüs bağlantıyı tutuyor olabilir."
            },
            &[Retry, Diagnose],
        ),
        Code::ConnRefused => (
            if en {
                "Server refused connection"
            } else {
                "Sunucu bağlantıyı reddetti"
            },
            if en {
                "The server is not accepting connections at this address. The site may be down; check that the address and port are right."
            } else {
                "Sunucu bu adreste bağlantı kabul etmiyor. Site kapalı olabilir; adres ve bağlantı noktası doğru mu bakın."
            },
            &[Retry, Diagnose],
        ),
        Code::ConnReset => (
            if en {
                "Connection was interrupted"
            } else {
                "Bağlantı yarıda kesildi"
            },
            if en {
                "The connection to the server dropped unexpectedly. The server, a firewall or an antivirus may have closed it; resume where it left off."
            } else {
                "Sunucuyla bağlantı beklenmedik biçimde koptu. Sunucu, bir güvenlik duvarı ya da antivirüs bağlantıyı kesmiş olabilir; kaldığı yerden yeniden deneyin."
            },
            &[Retry, Diagnose],
        ),
        Code::Offline => (
            if en {
                "No internet connection"
            } else {
                "İnternete ulaşılamıyor"
            },
            if en {
                "This computer does not appear to be connected to the network. Try again once the connection returns."
            } else {
                "Bilgisayarın ağ bağlantısı yok gibi görünüyor. Bağlantı gelince yeniden deneyin."
            },
            &[Retry, Diagnose],
        ),
        Code::Stalled => (
            if en {
                "Download is not making progress"
            } else {
                "İndirme ilerlemiyor"
            },
            if en {
                "The connection is open but no data is arriving. Resume where it left off, or lower the number of connections if it keeps stalling."
            } else {
                "Bağlantı açık ama veri gelmiyor. Kaldığı yerden yeniden deneyin; sürerse bağlantı sayısını azaltın."
            },
            &[Retry, ConnectionSettings],
        ),
        Code::Network => (
            if en { "Network error" } else { "Ağ hatası" },
            if en {
                "A network error occurred during the download. Resume where it left off, or test the connection if it keeps failing."
            } else {
                "İndirme sırasında ağda bir sorun çıktı. Kaldığı yerden yeniden deneyin; sürerse bağlantıyı sınayın."
            },
            &[Retry, Diagnose],
        ),
        Code::DiskFull => (
            if en {
                "Not enough disk space"
            } else {
                "Diskte yer kalmadı"
            },
            if en {
                "There is no free space left on the target disk. Free up space or move the download to another drive; what is already downloaded is kept."
            } else {
                "Dosyanın yazıldığı diskte yer yok. Yer açın ya da indirmeyi başka bir diske taşıyın; inen kısım korunur."
            },
            &[Relocate, RevealFolder],
        ),
        Code::Permission => (
            if en {
                "Cannot write to folder"
            } else {
                "Klasöre yazılamıyor"
            },
            if en {
                "Akış does not have permission to write to this folder, or the drive is read-only. Move it to another folder or grant Akış file access in System Settings."
            } else {
                "Akış'ın bu klasöre yazma izni yok ya da disk salt okunur. Başka bir klasöre taşıyın ya da Sistem Ayarları'nda Akış'a dosya erişimi verin."
            },
            &[Relocate, RevealFolder],
        ),
        Code::BadPath => (
            if en {
                "File path cannot be used"
            } else {
                "Dosya yolu kullanılamıyor"
            },
            if en {
                "The file name or folder path is not valid on this drive (too long or contains disallowed characters). Move or rename it."
            } else {
                "Dosya adı ya da klasör yolu bu disk için uygun değil (çok uzun ya da yasak karakter). Başka bir ada veya klasöre taşıyın."
            },
            &[Relocate],
        ),
        Code::Disk => (
            if en { "Disk error" } else { "Disk hatası" },
            if en {
                "The drive reported an error while writing the file. It may have been unplugged or disconnected; try again or move the download to another folder."
            } else {
                "Dosya yazılırken disk bir hata bildirdi. Disk çıkarılmış ya da bağlantısı kopmuş olabilir; yeniden deneyin ya da başka bir klasöre taşıyın."
            },
            &[Retry, Relocate],
        ),
        Code::VideoTool => (
            if en {
                "Video tools needed"
            } else {
                "Video araçları gerekiyor"
            },
            if en {
                "Downloading from video sites needs yt-dlp, and joining picture with sound needs FFmpeg. Akış can install both from their official sources with one click."
            } else {
                "Video sitelerinden indirmek için yt-dlp, görüntüyle sesi birleştirmek için FFmpeg gerekiyor. Akış ikisini de resmî kaynağından tek tıkla kurar."
            },
            &[VideoTools, Retry],
        ),
        Code::VideoLogin => (
            if en {
                "Site wants you to sign in"
            } else {
                "Site oturum açmanızı istiyor"
            },
            if en {
                "This video is only shown to signed-in visitors, or the site is checking for bots. In the video options, choose the browser where you are signed in and try again."
            } else {
                "Bu video yalnızca giriş yapanlara açık ya da site sizi bot sanıyor. Video seçeneklerinden oturumunuzun açık olduğu tarayıcıyı seçip yeniden deneyin."
            },
            &[VideoOptions, Retry],
        ),
        Code::VideoUnavailable => (
            if en {
                "Video is not available"
            } else {
                "Video açık değil"
            },
            if en {
                "The video was removed, is protected, or is closed in your region. Check whether it plays in your browser."
            } else {
                "Video kaldırılmış, korumalı ya da bulunduğunuz yerde kapalı. Tarayıcıda açılıp açılmadığına bakın."
            },
            &[Retry, VideoOptions],
        ),
        Code::VideoUnsupported => (
            if en {
                "No video found on this page"
            } else {
                "Bu sayfada video bulunamadı"
            },
            if en {
                "The address may point to a profile or a list. Open the video itself and copy the address of that page."
            } else {
                "Adres bir profile ya da listeye ait olabilir. Videonun kendisini açıp o sayfanın adresini kopyalayın."
            },
            &[VideoOptions, Retry],
        ),
        Code::VideoFailed => (
            if en {
                "Video could not be downloaded"
            } else {
                "Video indirilemedi"
            },
            if en {
                "Video sites change often and an outdated yt-dlp stops working. Update the video tools and try again."
            } else {
                "Video siteleri sık değişir ve eski yt-dlp çalışmaz olur. Video araçlarını güncelleyip yeniden deneyin."
            },
            &[VideoTools, Retry],
        ),
        Code::GalleryTool => (
            if en {
                "Image tool needed"
            } else {
                "Resim aracı gerekiyor"
            },
            if en {
                "Finding the pictures on gallery sites needs gallery-dl. Akış can install it with one click."
            } else {
                "Galeri sitelerindeki resimleri bulmak için gallery-dl gerekiyor. Akış onu tek tıkla kurar."
            },
            &[GalleryOptions, Retry],
        ),
        Code::GalleryLogin => (
            if en {
                "Site wants you to sign in"
            } else {
                "Site oturum açmanızı istiyor"
            },
            if en {
                "This gallery is only shown to signed-in visitors. On the image gallery screen, choose the browser where you are signed in and try again."
            } else {
                "Bu galeri yalnızca giriş yapanlara açık. Resim galerisi ekranında oturumunuzun açık olduğu tarayıcıyı seçip yeniden deneyin."
            },
            &[GalleryOptions, Retry],
        ),
        Code::GalleryEmpty => (
            if en {
                "No pictures found at this address"
            } else {
                "Bu adreste resim bulunamadı"
            },
            if en {
                "The gallery may have been removed or the site may not be supported. Check that the page opens in your browser and copy the address of the album or profile."
            } else {
                "Galeri kaldırılmış ya da site desteklenmiyor olabilir. Sayfanın tarayıcıda açıldığına bakın; albümün ya da profilin adresini kopyalayın."
            },
            &[GalleryOptions, Retry],
        ),
        Code::GalleryPartial => (
            if en {
                "Some pictures are missing"
            } else {
                "Bazı resimler inmedi"
            },
            if en {
                "The rest are in the folder. Try again to get only the missing ones."
            } else {
                "Diğerleri klasörde duruyor. Yeniden denerseniz yalnızca eksikler iner."
            },
            &[Retry, GalleryOptions],
        ),
        Code::GalleryFailed => (
            if en {
                "The site did not give the pictures"
            } else {
                "Site resimleri vermedi"
            },
            if en {
                "The site may be busy or may have changed. Try again a little later; if it continues, update the image tool under Tools."
            } else {
                "Site yoğun olabilir ya da değişmiş olabilir. Biraz sonra yeniden deneyin; sürerse Araçlar bölümünden resim aracını güncelleyin."
            },
            &[Retry, GalleryOptions],
        ),
        Code::Unknown => (
            if en {
                "Download could not finish"
            } else {
                "İndirme tamamlanamadı"
            },
            if en {
                "An unexpected error occurred. Try again, or test the connection if it keeps failing."
            } else {
                "Beklenmedik bir hata oldu. Yeniden deneyin; sürerse bağlantıyı sınayın."
            },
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
                label: kind.label_in(en),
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
            let tr = explain_in(c, false);
            let en = explain_in(c, true);
            assert!(!tr.title.is_empty() && tr.why.len() > 20, "{c:?} tr");
            assert!(!en.title.is_empty() && en.why.len() > 20, "{c:?} en");
            assert_ne!(tr.title, en.title, "{c:?} title not translated");
            assert_ne!(tr.why, en.why, "{c:?} why not translated");
            assert!(!tr.fixes.is_empty(), "{c:?} düzeltmesiz");
            assert_eq!(tr.fixes.len(), en.fixes.len(), "{c:?} fixes mismatch");
            assert_eq!(tr.network, en.network, "{c:?} network mismatch");
            for (ft, fe) in tr.fixes.iter().zip(&en.fixes) {
                assert_eq!(ft.kind, fe.kind);
                assert_ne!(ft.label, fe.label, "{:?} fix not translated", ft.kind);
            }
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
