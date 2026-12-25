//! Akış komut satırı. Uygulamayla aynı veritabanını kullanır (`AKIS_DB` veya `--db` ile değişir).
//!
//! Komutlar ve seçenekler için `USAGE`'a bakın.

mod extra;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::power;
use akis_core::rules::parse_header_line;
use akis_core::{
    AddRequest, AfterQueue, Dns, DnsServer, DownloadId, DownloadSettings, DuplicatePolicy, Event,
    MAIN_QUEUE, Manager, ManagerError, Network, NetworkConfig, Proxy, QueueId, Record, RuleProxy,
    Schedule, SiteRule, Status, Store,
};

const USAGE: &str = "kullanım:
  akis get URL [-o KLASÖR] [-c BAĞLANTI] [--sha256 ÖZET] [--name AD] [--queue [ID]]
           [--dup ask|number|replace|reuse] [BAĞLANTI AYARI]
  akis list [--json]
  akis resume ID [--json]
  akis start-queue [ID]         kuyruğu başlat (varsayılan: ana kuyruk); bitene kadar izler
  akis stop-queue [ID]          kuyruğu durdur; sürenler sıraya döner
  akis queues [add AD [-c N] | set ID AD -c N | rm ID]   kuyruklar (-c: aynı anda indirme)
  akis queues schedule ID [JSON]   kuyruğun zamanlaması; JSON verilirse kaydeder, ör.
           '{\"start\":{\"at\":180,\"repeat\":{\"kind\":\"daily\"}},\"retries\":2,\"keep_awake\":true}'
           (at: gece yarısından dakika; repeat: once+date, daily, days+[1..7];
           when_done: nothing, open+path, quit, sleep, hibernate, shutdown)
  akis daemon                   zamanlayıcıyı çalıştırır (açılışta başlat, saatli başlat/durdur)
  akis categories               kategoriler (uzantılar, siteler, klasör)
  akis refresh ID URL           süresi dolan bağlantının yerine yeni adres (aynı dosya denetlenir)
  akis restart ID               dosya sunucuda değiştiyse: eldekini sil, baştan indir
  akis why ID                   indirme neden olmadı: açıklama ve öneriler
  akis diagnose URL [AĞ]        neden indiremiyorum: bağlantıyı adım adım sınar
  akis set ID [BAĞLANTI AYARI] [--clear]   durmuş indirmenin kendi ayarları
  akis rm ID [--keep-partial]
  akis rules [show]             site kuralları (sırayla; ilk tutan kural kazanır)
  akis rules add SİTE [BAĞLANTI AYARI] [--allow-http]   en üste ekler; SİTE: example.com, *.example.com;
           --allow-http yalnızca bu sitede şifresiz HTTP'ye izin verir
  akis rules rm SİTE
  akis hosts [forget SUNUCU]    öğrenilen sunucu profilleri (bağlantı sınırı, geri çekilme)
  akis zip URL [SIRA…] [-o KLASÖR]   ZIP'in içindekiler (arşiv inmez); sıra numaraları
           verilirse yalnızca o dosyaları indirip açar, CRC-32 ile doğrular
  akis where URL|ID             sunucunun yeri: ülke, yakın/orta/uzak, yerel ağ, proxy, CDN
  akis cert URL [--trust]       sitenin sertifikası; --trust yalnızca bu parmak izine güvenir
  akis prefs [set] [--connections N] [--auto-connections on|off] [--allow-more on|off] [--ignore-mtime on|off]
             [--duplicates ask|number|replace|reuse] [--category-folders on|off]
             [--mark-origin on|off] [--server-time on|off]
             (mark-origin: internetten gelme işareti; server-time: dosya tarihi sunucununki)
  akis net show                 kayıtlı ağ ayarı
  akis net set [AĞ]             ağ ayarını kaydet (uygulama da kullanır)
  akis net test [URL] [AĞ]      ayarla tek istek; çıkış IP'si ve süre
  akis torrent-info KAYNAK      .torrent dosyası veya magnet:? bilgisini gösterir (K01)
  akis torrent-get KAYNAK [-o KLASÖR] [--sequential] [--queue] [--files 0,2]   magnet veya .torrent indirir; --queue yalnızca ekler, --files yalnızca bu dosyaları (sıralar torrent-info'dan) (K01)
  akis torrent-create YOL -o ÇIKTI.torrent [--tracker URL] [--piece-kb N] [--private] [--comment METİN]   .torrent oluşturur (K07)
  akis add URL [--private] [--queue] [--category K] [--name AD] [-o KLASÖR]   indirme ekler (M02)
  akis import LİSTE [--queue] [--category K] [-o KLASÖR] [--json]   .ef2 / metin listesini (ya da içe aktarıcı eklentinin biçimini) ekler (A12, #29)
  akis status [--json]          indirme listesi ve özet (list eşanlamlısı)
  akis pause [ID|all] | start ID | remove ID | delete ID   hızlı kontrol komutları (M02)
  akis verify ID [--json]       biten dosyayı sunucudaki .sha256 / SHA256SUMS ile karşılaştırır,
                                imza dosyasını ve aynı içerikli indirmeleri gösterir (#18, #19)
  akis api on|off|status|serve [--port P]   yerel otomasyon API'si (M03)
  akis api token list | add AD [read|write|admin] | revoke KİMLİK   kapsamlı API jetonları (M03)
  akis aria2 on|off|status|serve [--port P] [--lan]   aria2 JSON-RPC sunucusu (M04)
  akis mcp                      stdio üzerinden MCP sunucusu çalıştırır (M05)
  akis video-info URL           video kaliteleri, altyazılar ve bölümleri listeler (I01–I06)
  akis video-get URL [-o KLASÖR] [--format ID] [--audio-only] [--audio-format BİÇİM] [--lang DİL] [--subs DİLLER]
  akis playlist-info URL [--page-start N]   oynatma listesini 50'şerli listeler (I08)
  akis playlist-get URL [-o KLASÖR] [--max N]   oynatma listesindeki videoları indirir (I08)
  akis gallery-get URL [-o KLASÖR] [--max N]   resim galerisini 4'erli indirir (J01–J02)
  akis update-helpers [--json]  yardımcı araç durumlarını ve yollarını denetler (I11)
  akis update-helpers ARAÇ...|all [--json]   yt-dlp ve deno'yu resmî sürüm sayfasından SHA-256 listesiyle doğrulayıp kurar/günceller (I11)
  akis update-helpers rollback ARAÇ   Akış'ın kurduğu aracı önceki sürümüne döndürür
  akis serve [--data D] [--downloads D] [--listen IP] [--port P] [--hosts H] [--categories on|off] [--aria2] [--aria2-port P] [--aria2-secret S]   headless sunucu (N02; AKIS_* ortam değişkenlerini de okur)
  akis pair [--listen IP] [--port P]   tek seferlik 6 haneli eşleştirme kodu ve QR URI üretir (N01)
  akis devices [--json]         eşleşmiş cihaz ve hedef sunucu listesi (N01/N03)
  akis pair-with https://IP:PORT KOD [--fp PARMAK_İZİ] [--name AD] | pair-with 'akis://pair?…'   uzak Akış cihazıyla TLS üstünden eşleşir (N03)
  akis send HEDEF DOSYA|URL|MAGNET   eşleşmiş cihaza 4 MiB parçalı+SHA-256 veya URL gönderir (N03)
  akis unpair KİMLİK            eşleşmiş cihazı veya hedefi kaldırır (N01/N03)
  akis sync-export DOSYA PAROLA | sync-import DOSYA PAROLA [--yes]   şifreli ayar eşitleme (#32)
  akis throttle [off | KB_SN]   genel hız sınırı (C11)
  akis quota [off | SAAT MB]    dönen zaman penceresi veri kotası (C12)
  akis pac-test PAC URL         PAC proxy kuralını sınar (D01)
  akis metalink-add DOSYA.meta4 [-o KLASÖR] [--queue]   Metalink 4 içe aktarır (#3)
  akis plugins [--json]         kurulu WASM eklentileri ve güvenilen imzacılar (#29)
  akis plugins inspect|install PAKET.akisplugin   imzalı eklentiyi incele / kur (imzacı güvenilir olmalı)
  akis plugins trust ANAHTAR [AD] | untrust ANAHTAR   eklenti imzacısına güven / güveni kaldır
  akis plugins enable|disable|remove|rollback KİMLİK   ·   akis plugins pin KİMLİK [SÜRÜM]
  akis plugins keygen ANAHTAR_DOSYASI | pubkey ANAHTAR_DOSYASI | example KLASÖR
  akis plugins sign MANIFEST.json EKLENTİ.wasm ANAHTAR_DOSYASI [-o PAKET.akisplugin]   eklenti yazarı için
  akis stats [day|week|month|all] [--json]   indirme istatistikleri (#20)
  akis metered [--json]         ölçülü bağlantı (hotspot) durumu (#15)
  akis protocols [URL] [--json] HTTP/2 & Alt-Svc (H3) önbelleği / yoklama (#1)
  akis s3-profile [set UÇ_NOKTA BÖLGE ERİŞİM_ANAHTARI [--path-style] | clear]   s3://kova/anahtar indirmeleri için profil; gizli anahtar AKIS_S3_SECRET ya da standart girdiden, anahtar deposuna (#16)
  akis wasm-run DOSYA.wasm URL [EXPORT] [--json]   yakıt sayaçlı WASM sanal alan (#29)
  akis zsync-manifest DOSYA SÜRÜM URL   AppImage/ikili 64 KiB delta manifesti (P06)
  akis wake-schedule [UNIX_SN] [--json] sistem uykudan uyandırma planı/listesi (E04)
ağ (get/resume/test'te yalnızca o komut için):
  --proxy none|system|URL       URL: http, https, socks4, socks4a, socks5, socks5h
  --no-proxy LİSTE              proxy'siz adresler, virgülle (localhost,.yerel)
  --dns system|doh:SAĞLAYICI|dot:SAĞLAYICI   sağlayıcı: cloudflare, google, quad9
  --interface AD|none           yalnızca bu bağdaştırıcıdan çık (ör. en0, utun3)
bağlantı ayarı (get, set, rules add):
  -H \"Ad: değer\"  (tekrarlanabilir)   --user-agent UA   -r/--referer URL   --cookie METİN
  --mirror URL (tekrarlanabilir; yalnızca get/set)   --direct (proxy'siz)   --via PROXY
  --sequential (baştan sona sırayla; indirilirken önizleme için, yalnızca get/set)
  --ftp-active (FTP'de pasif kip kapalı: veri bağlantısını sunucu açar; yalnızca get/set)
ortak: --allow-http  --json  --db YOL (varsayılan: uygulamanın veritabanı; AKIS_DB de olur)
  -o yoksa indirme klasörü AKIS_DOWNLOADS, taşınabilir kipte akis-data/İndirilenler,
  o da yoksa çalışma klasörüdür
  parolalar: uygulamanın veritabanında anahtar deposunda Akış adıyla; başka veritabanında o
  veritabanına özel kayıtta. Denemede AKIS_SECRETS=memory ya da file (düz metin) anahtar
  deposuna hiç gitmez. Hangisi kullanılıyor: akis secrets";

/// Taşınabilir kipte (P04) masaüstüyle aynı varsayılan indirme klasörü: `akis-data/İndirilenler`.
fn portable_downloads() -> Option<PathBuf> {
    let d = akis_core::portable_dir()?.join("İndirilenler");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// Kuyruk bitince işi (E05). Bilgisayarı uyutan veya kapatan işler 60 sn geri sayımla; Ctrl-C vazgeçer.
async fn after_queue(action: &AfterQueue) {
    let what = match action {
        AfterQueue::Nothing | AfterQueue::Quit => return,
        AfterQueue::Open { path } => {
            if let Err(e) = power::open_path(path) {
                eprintln!("{} açılamadı: {e}", path.display());
            }
            return;
        }
        AfterQueue::Sleep => "bilgisayar uyutulacak",
        AfterQueue::Hibernate => "bilgisayar hazırda bekletilecek",
        AfterQueue::Shutdown => "bilgisayar kapatılacak",
    };
    eprintln!("kuyruk bitti: 60 sn sonra {what}; vazgeçmek için Ctrl-C");
    tokio::select! {
        _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {
            if let Err(e) = power::run_system_action(action) {
                eprintln!("yapılamadı: {e}");
            }
        }
        _ = tokio::signal::ctrl_c() => eprintln!("vazgeçildi"),
    }
}

/// Çıkış kodları: 0 tamam, 1 indirme hatası, 2 kullanım hatası, 3 duraklatıldı.
pub(crate) fn die(msg: &str) -> ! {
    eprintln!("{msg}\n\n{USAGE}");
    std::process::exit(2)
}

pub(crate) fn human(n: f64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n;
    let mut i = 0;
    while v >= 1000.0 && i + 1 < units.len() {
        v /= 1000.0;
        i += 1;
    }
    format!("{v:.1} {}", units[i])
}

#[derive(Default)]
pub(crate) struct Args {
    pub(crate) positional: Vec<String>,
    pub(crate) out: Option<PathBuf>,
    pub(crate) connections: Option<usize>,
    pub(crate) sha256: Option<String>,
    pub(crate) name: Option<String>,
    /// `pair-with --fp`: karşı cihazın eşleştirme ekranındaki sertifika parmak izi.
    pub(crate) fingerprint: Option<String>,
    pub(crate) allow_http: bool,
    pub(crate) json: bool,
    pub(crate) keep_partial: bool,
    pub(crate) db: Option<PathBuf>,
    pub(crate) proxy: Option<String>,
    pub(crate) no_proxy: Option<String>,
    pub(crate) dns: Option<String>,
    pub(crate) interface: Option<String>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) user_agent: Option<String>,
    pub(crate) mirrors: Vec<String>,
    pub(crate) sequential: bool,
    pub(crate) ftp_active: bool,
    pub(crate) direct: bool,
    pub(crate) via: Option<String>,
    pub(crate) queue: bool,
    /// `torrent-get --files`: yalnızca bu dosya sıraları.
    pub(crate) torrent_files: Option<Vec<usize>>,
    /// `s3-profile set --path-style`.
    pub(crate) path_style: bool,
    pub(crate) dup: Option<DuplicatePolicy>,
    pub(crate) clear: bool,
    pub(crate) trust: bool,
    pub(crate) yes: bool,
    pub(crate) trackers: Vec<String>,
    pub(crate) piece_kb: Option<u64>,
    pub(crate) private: bool,
    pub(crate) comment: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) port: Option<u16>,
    pub(crate) lan: bool,
    pub(crate) audio_only: bool,
    pub(crate) audio_format: Option<String>,
    pub(crate) format_id: Option<String>,
    pub(crate) lang: Option<String>,
    pub(crate) subs: Option<String>,
    pub(crate) max_files: Option<usize>,
    pub(crate) page_start: Option<usize>,
    pub(crate) data_dir: Option<PathBuf>,
    pub(crate) downloads_dir: Option<PathBuf>,
    pub(crate) listen: Option<String>,
    pub(crate) hosts: Option<String>,
    pub(crate) categories_flag: Option<String>,
    pub(crate) aria2_flag: bool,
    pub(crate) aria2_port: Option<u16>,
    pub(crate) aria2_secret: Option<String>,
    pub(crate) switches: Vec<(String, String)>,
}

fn parse(raw: &[String]) -> Args {
    let mut a = Args::default();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .unwrap_or_else(|| die(&format!("{arg} bir değer ister")))
        };
        match arg.as_str() {
            "-o" | "--out" => a.out = Some(val().into()),
            "-c" | "--connections" => {
                a.connections = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("bağlantı sayısı sayı olmalı")),
                )
            }
            "--sha256" => a.sha256 = Some(val()),
            "--name" => a.name = Some(val()),
            "--fp" => a.fingerprint = Some(val()),
            "--db" => a.db = Some(val().into()),
            "--proxy" => a.proxy = Some(val()),
            "--no-proxy" => a.no_proxy = Some(val()),
            "--dns" => a.dns = Some(val()),
            "--interface" => a.interface = Some(val()),
            "-H" | "--header" => {
                let v = val();
                let h = parse_header_line(&v)
                    .unwrap_or_else(|| die(&format!("başlık \"Ad: değer\" biçiminde olmalı: {v}")));
                a.headers.push(h);
            }
            "-r" | "--referer" => a.headers.push(("Referer".into(), val())),
            "--cookie" => a.headers.push(("Cookie".into(), val())),
            "--user-agent" => a.user_agent = Some(val()),
            "--mirror" => a.mirrors.push(val()),
            "--via" => a.via = Some(val()),
            "--direct" => a.direct = true,
            "--sequential" => a.sequential = true,
            "--ftp-active" => a.ftp_active = true,
            "--queue" => a.queue = true,
            "--path-style" => a.path_style = true,
            "--files" => {
                let v = val();
                let list: Result<Vec<usize>, _> =
                    v.split(',').map(|x| x.trim().parse::<usize>()).collect();
                match list {
                    Ok(l) if !l.is_empty() => a.torrent_files = Some(l),
                    _ => die(&format!(
                        "--files virgülle ayrılmış dosya sıraları ister: {v}"
                    )),
                }
            }
            "--dup" => a.dup = Some(dup_policy(&val())),
            "--clear" => a.clear = true,
            "--trust" => a.trust = true,
            "--yes" => a.yes = true,
            "--tracker" => a.trackers.push(val()),
            "--piece-kb" => {
                a.piece_kb = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("--piece-kb sayı (KB) olmalı")),
                )
            }
            "--private" => a.private = true,
            "--comment" => a.comment = Some(val()),
            "--category" => a.category = Some(val()),
            "--port" => {
                a.port = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("--port geçerli bir kapı numarası olmalı")),
                )
            }
            "--lan" => a.lan = true,
            "--audio-only" => a.audio_only = true,
            "--audio-format" => a.audio_format = Some(val()),
            "--format" => a.format_id = Some(val()),
            "--lang" => a.lang = Some(val()),
            "--subs" => a.subs = Some(val()),
            "--max" => {
                a.max_files = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("--max pozitif bir sayı olmalı")),
                )
            }
            "--page-start" => {
                a.page_start = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("--page-start pozitif bir sayı olmalı")),
                )
            }
            "--data" => a.data_dir = Some(val().into()),
            "--downloads" => a.downloads_dir = Some(val().into()),
            "--listen" => a.listen = Some(val()),
            "--hosts" => a.hosts = Some(val()),
            "--categories" => a.categories_flag = Some(val()),
            "--aria2" => a.aria2_flag = true,
            "--aria2-port" => {
                a.aria2_port = Some(
                    val()
                        .parse()
                        .unwrap_or_else(|_| die("--aria2-port geçerli bir kapı numarası olmalı")),
                )
            }
            "--aria2-secret" => a.aria2_secret = Some(val()),
            "--auto-connections" | "--allow-more" | "--ignore-mtime" | "--duplicates" | "--category-folders"
            | "--mark-origin" | "--server-time" => {
                let v = val();
                a.switches
                    .push((arg.trim_start_matches('-').to_string(), v));
            }
            "--allow-http" => a.allow_http = true,
            "--json" => a.json = true,
            "--keep-partial" => a.keep_partial = true,
            s if s.starts_with('-') => die(&format!("bilinmeyen seçenek: {s}")),
            s => a.positional.push(s.to_string()),
        }
    }
    a
}

pub(crate) fn open(a: &Args) -> Arc<Manager> {
    let db =
        a.db.clone()
            .or_else(akis_core::default_db_path)
            .unwrap_or_else(|| die("veritabanı konumu bulunamadı; --db verin"));
    let store = Store::open(&db).unwrap_or_else(|e| {
        eprintln!("hata: {e}");
        std::process::exit(1)
    });
    // `-o` > `AKIS_DOWNLOADS` (masaüstü ve `serve` ile aynı) > taşınabilir kip > çalışma klasörü.
    let dir = a
        .out
        .clone()
        .or_else(|| std::env::var_os("AKIS_DOWNLOADS").map(PathBuf::from))
        .or_else(portable_downloads)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let m = Manager::new(Arc::new(store), dir).unwrap_or_else(|e| {
        eprintln!("hata: {e}");
        std::process::exit(1)
    });
    // Bayrak yalnızca açar; kayıtlı tercih (Ayarlar > Bağlantılar) açıksa o da geçerli.
    if a.allow_http {
        m.allow_insecure_http.store(true, Ordering::Relaxed);
    }
    m
}

/// Kayıtlı ayarın üzerine komut satırı seçeneklerini uygular.
fn network_from(base: &NetworkConfig, a: &Args) -> NetworkConfig {
    let mut c = base.clone();
    if let Some(p) = &a.proxy {
        c.proxy = match p.as_str() {
            "none" => Proxy::None,
            "system" => Proxy::System,
            url => Proxy::Manual { url: url.into() },
        };
    }
    if let Some(n) = &a.no_proxy {
        c.no_proxy = n.clone();
    }
    if let Some(d) = &a.dns {
        let server = |name: &str| match name {
            "cloudflare" => DnsServer::Cloudflare,
            "google" => DnsServer::Google,
            "quad9" => DnsServer::Quad9,
            other => die(&format!(
                "bilinmeyen DNS sağlayıcısı: {other} (cloudflare, google, quad9)"
            )),
        };
        c.dns = match d.split_once(':') {
            None if d == "system" => Dns::System,
            Some(("doh", p)) => Dns::Doh { server: server(p) },
            Some(("dot", p)) => Dns::Dot { server: server(p) },
            _ => die(&format!(
                "--dns biçimi: system, doh:SAĞLAYICI veya dot:SAĞLAYICI ({d})"
            )),
        };
    }
    if let Some(i) = &a.interface {
        c.interface = (i != "none").then(|| i.clone());
    }
    c
}

fn has_network_flags(a: &Args) -> bool {
    a.proxy.is_some() || a.no_proxy.is_some() || a.dns.is_some() || a.interface.is_some()
}

/// Komut satırında ağ seçeneği varsa yalnızca bu süreç için uygular.
pub(crate) fn apply_overrides(m: &Manager, a: &Args) {
    if has_network_flags(a) {
        let cfg = network_from(m.network().config(), a);
        match Network::new(cfg) {
            Ok(n) => m.override_network(n),
            Err(e) => {
                eprintln!("hata: {e}");
                std::process::exit(2)
            }
        }
    }
}

/// Komut satırındaki bağlantı ayarları (indirme veya site kuralı için).
pub(crate) fn settings_from(a: &Args) -> DownloadSettings {
    DownloadSettings {
        connections: a.connections,
        user_agent: a.user_agent.clone(),
        headers: a.headers.clone(),
        proxy: if a.direct {
            Some(RuleProxy::Direct)
        } else {
            a.via.clone().map(|url| RuleProxy::Manual { url })
        },
        mirrors: a.mirrors.clone(),
        sequential: a.sequential,
        ftp_active: a.ftp_active,
        ..Default::default()
    }
}

fn dup_policy(v: &str) -> DuplicatePolicy {
    match v {
        "ask" | "sor" => DuplicatePolicy::Ask,
        "number" | "numarala" => DuplicatePolicy::Number,
        "replace" | "üzerine-yaz" => DuplicatePolicy::Replace,
        "reuse" | "var-olan" => DuplicatePolicy::Reuse,
        _ => die(&format!(
            "yinelenen bağlantı kararı: ask, number, replace veya reuse ({v})"
        )),
    }
}

/// Komuttan sonraki sayı (kuyruk kimliği); yoksa ana kuyruk.
fn queue_arg(a: &Args, at: usize) -> QueueId {
    a.positional.get(at).map_or(MAIN_QUEUE, |v| {
        v.parse()
            .unwrap_or_else(|_| die(&format!("kuyruk kimliği sayı olmalı: {v}")))
    })
}

fn on_off(v: &str) -> bool {
    match v {
        "on" | "açık" | "evet" | "1" | "true" => true,
        "off" | "kapalı" | "hayır" | "0" | "false" => false,
        _ => die(&format!("on veya off bekleniyor: {v}")),
    }
}

fn fail(e: impl std::fmt::Display) -> i32 {
    eprintln!("hata: {e}");
    1
}

fn print_json<T: serde::Serialize>(v: &T) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn id_arg(a: &Args) -> DownloadId {
    a.positional
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| die("bir kayıt numarası (ID) verin"))
}

/// Kaydın sonucunu bekler; Ctrl-C duraklatır. Çıkış kodunu döndürür.
async fn follow(
    m: &Arc<Manager>,
    mut rx: tokio::sync::broadcast::Receiver<Event>,
    id: DownloadId,
    json: bool,
) -> i32 {
    let m2 = m.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            m2.pause(id);
        }
    });
    // Bitişte gösterilecek ortalama için ilk ilerleme anı ve baytı.
    let mut first: Option<(std::time::Instant, u64)> = None;
    loop {
        match rx.recv().await {
            Ok(Event::Progress {
                id: pid,
                downloaded,
                total,
                bps,
                connections,
                ..
            }) if pid == id => {
                let (t0, b0) = *first.get_or_insert((std::time::Instant::now(), downloaded));
                if json {
                    println!(
                        "{}",
                        serde_json::json!({"event":"progress","id":id,"downloaded":downloaded,"total":total,"bps":bps,"connections":connections})
                    );
                } else {
                    let pct = total
                        .map(|t| format!("{:5.1}%", downloaded as f64 * 100.0 / t.max(1) as f64))
                        .unwrap_or_default();
                    let tot = total.map(|t| human(t as f64)).unwrap_or_else(|| "?".into());
                    // Son olay bağlantılar kapanınca gelir (anlık hız 0): ortalamayı göster.
                    let speed = if connections == 0 && total == Some(downloaded) {
                        let secs = t0.elapsed().as_secs_f64();
                        if secs < 0.05 {
                            String::new()
                        } else {
                            format!(
                                "ort. {}/s",
                                human((downloaded - b0.min(downloaded)) as f64 / secs)
                            )
                        }
                    } else {
                        format!("{}/s  {connections} bağlantı", human(bps))
                    };
                    eprint!("\r{pct} {} / {tot}  {speed}   ", human(downloaded as f64));
                    let _ = std::io::stderr().flush();
                }
            }
            Ok(Event::Updated { record }) if record.id == id && record.status == Status::Queued => {
                // Site dinlendiriliyor; sırası gelince kendiliğinden başlar.
                if !json && let Some(why) = &record.error {
                    eprintln!("\r{why}");
                }
            }
            Ok(Event::Updated { record })
                if record.id == id && record.status != Status::Running =>
            {
                return report(&record, json);
            }
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(_) => return 1,
        }
    }
}

/// Biten indirmenin ardından içerik dizini (#18) ve işlem hattı (masaüstüyle aynı çekirdek yolu).
/// Aynı içerikli başka dosya varsa söyler.
async fn finished_hooks(m: &Arc<Manager>, id: DownloadId, json: bool) {
    let Some(rec) = m
        .list()
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.id == id && r.status == Status::Done)
    else {
        return;
    };
    let dups = m.after_finished(rec).await;
    if json || dups.is_empty() {
        return;
    }
    for d in dups {
        let kind = if d.same_url {
            "aynı bağlantı"
        } else {
            "başka bağlantı"
        };
        eprintln!(
            "aynı içerik zaten var: ID {} {} ({kind})",
            d.other_id,
            d.other_path.display()
        );
    }
}

fn report(r: &Record, json: bool) -> i32 {
    if json {
        println!("{}", serde_json::json!({"event": "result", "record": r}));
    }
    match r.status {
        Status::Done => {
            if !json {
                let path = r
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                eprintln!(
                    "\ntamam: {path} ({}, sha256 {})",
                    human(r.size.unwrap_or(0) as f64),
                    r.sha256.as_deref().unwrap_or("?")
                );
            }
            0
        }
        Status::Paused if r.needs_link => {
            if !json {
                eprintln!(
                    "\n{}\nyeni bağlantıyla sürdürmek için: akis refresh {} YENİ_URL",
                    r.error.as_deref().unwrap_or(""),
                    r.id
                );
            }
            3
        }
        Status::Paused => {
            if !json {
                eprintln!("\nduraklatıldı; sürdürmek için: akis resume {}", r.id);
            }
            3
        }
        _ => {
            if !json {
                eprintln!(
                    "\nhata: {}",
                    r.error.as_deref().unwrap_or("bilinmeyen hata")
                );
            }
            1
        }
    }
}

fn return_code(code: i32) -> i32 {
    std::process::exit(code)
}

fn status_text(s: Status) -> &'static str {
    match s {
        Status::Queued => "sırada",
        Status::Running => "sürüyor",
        Status::Paused => "duraklatıldı",
        Status::Done => "tamam",
        Status::Failed => "hata",
    }
}

#[tokio::main]
async fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let a = parse(&raw);
    let code = match a.positional.first().map(String::as_str) {
        Some("get") => {
            let url = a
                .positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| die("bir bağlantı verin"));
            let m = open(&a);
            apply_overrides(&m, &a);
            let rx = m.subscribe();
            let queue_id = a.queue.then(|| queue_arg(&a, 2));
            match m.add(AddRequest {
                url,
                dir: a.out.clone(),
                name: a.name.clone(),
                connections: a.connections,
                expected_sha256: a.sha256.clone(),
                settings: settings_from(&a),
                queue: a.queue,
                queue_id,
                on_duplicate: a.dup,
                ..Default::default()
            }) {
                Ok(r) if a.queue => {
                    eprintln!(
                        "sıraya eklendi: {} (başlatmak için: akis start-queue {})",
                        r.id,
                        r.queue_id.unwrap_or(MAIN_QUEUE)
                    );
                    0
                }
                Ok(r) if r.status == Status::Done => report(&r, a.json),
                Ok(r) => {
                    let code = follow(&m, rx, r.id, a.json).await;
                    finished_hooks(&m, r.id, a.json).await;
                    code
                }
                Err(ManagerError::Duplicate(r)) => {
                    eprintln!(
                        "bu bağlantı listede zaten var (ID {}, {}). Seçin: --dup number (yeni kopya), \
                         --dup replace (eskisini çöpe at, yeniden indir), --dup reuse (var olanı kullan)",
                        r.id,
                        status_text(r.status)
                    );
                    2
                }
                Err(e) => fail(e),
            }
        }
        Some("start-queue") => {
            let q = queue_arg(&a, 1);
            let m = open(&a);
            apply_overrides(&m, &a);
            let mut rx = m.subscribe();
            match m.start_queue(q) {
                Ok(0) => {
                    eprintln!("kuyrukta bekleyen indirme yok");
                    0
                }
                Ok(n) => {
                    eprintln!("{n} indirme sırada; kuyruk başladı");
                    // Kuyruk bitene kadar izler; Ctrl-C kuyruğu durdurur.
                    let m2 = m.clone();
                    tokio::spawn(async move {
                        if tokio::signal::ctrl_c().await.is_ok() {
                            let _ = m2.stop_queue(q);
                        }
                    });
                    let mut code = 0;
                    loop {
                        match rx.recv().await {
                            Ok(Event::Updated { record })
                                if record.queue_id == Some(q)
                                    && !matches!(
                                        record.status,
                                        Status::Running | Status::Queued
                                    ) =>
                            {
                                code = code.max(report(&record, a.json));
                                if record.status == Status::Done {
                                    finished_hooks(&m, record.id, a.json).await;
                                }
                            }
                            Ok(Event::QueueDone {
                                id,
                                launched,
                                when_done,
                                ..
                            }) if id == q => {
                                if launched > 0 {
                                    after_queue(&when_done).await;
                                }
                                break code;
                            }
                            Ok(Event::Queues { queues })
                                if queues.iter().any(|x| x.id == q && !x.running)
                                    && m.list()
                                        .unwrap_or_default()
                                        .iter()
                                        .all(|r| r.queue_id != Some(q) || !m.is_active(r.id)) =>
                            {
                                break code.max(3);
                            }
                            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                            Err(_) => break 1,
                        }
                    }
                }
                Err(e) => fail(e),
            }
        }
        Some("stop-queue") => {
            let q = queue_arg(&a, 1);
            let m = open(&a);
            match m.stop_queue(q) {
                Ok(n) => {
                    eprintln!("kuyruk durdu; {n} indirme sıraya döndü");
                    0
                }
                Err(e) => fail(e),
            }
        }
        Some("queues") => {
            let m = open(&a);
            let n = a.connections.unwrap_or(3);
            let r = match a.positional.get(1).map(String::as_str) {
                None | Some("show") => Ok(()),
                Some("add") => {
                    let name = a
                        .positional
                        .get(2)
                        .unwrap_or_else(|| die("kuyruk adı verin"));
                    m.create_queue(name, n).map(|_| ())
                }
                Some("set") => {
                    let id = queue_arg(&a, 2);
                    let name = a
                        .positional
                        .get(3)
                        .unwrap_or_else(|| die("kuyruk adı verin"));
                    m.update_queue(id, name, n).map(|_| ())
                }
                Some("rm") => m.delete_queue(queue_arg(&a, 2)),
                Some("schedule") => {
                    let id = queue_arg(&a, 2);
                    match a.positional.get(3) {
                        None => match m.queue(id) {
                            Ok(q) => {
                                print_json(&q);
                                std::process::exit(0)
                            }
                            Err(e) => Err(e),
                        },
                        Some(json) => {
                            let s: Schedule = serde_json::from_str(json).unwrap_or_else(|e| {
                                die(&format!("zamanlama JSON'u okunamadı: {e}"))
                            });
                            m.set_queue_schedule(id, s).map(|_| ())
                        }
                    }
                }
                Some(o) => die(&format!("bilinmeyen queues komutu: {o}")),
            };
            match r.and_then(|()| m.queues()) {
                Ok(l) => {
                    print_json(&l);
                    0
                }
                Err(e) => fail(e),
            }
        }
        Some("daemon") => {
            let m = open(&a);
            apply_overrides(&m, &a);
            if !m.is_owner() {
                eprintln!(
                    "veritabanını başka bir Akış süreci (uygulama) kullanıyor; zamanlayıcı orada çalışır"
                );
                std::process::exit(2);
            }
            let mut rx = m.subscribe();
            m.run_scheduler();
            m.run_pac_keeper();
            m.run_torrent_engine();
            m.run_torrent_watch();
            eprintln!("zamanlayıcı çalışıyor; çıkmak için Ctrl-C");
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break 0,
                    ev = rx.recv() => match ev {
                        Ok(Event::Updated { record })
                            if !matches!(record.status, Status::Running | Status::Queued) =>
                        {
                            report(&record, a.json);
                        }
                        Ok(Event::QueueDone { name, launched, when_done, .. }) if launched > 0 => {
                            eprintln!("{name} bitti");
                            if when_done == AfterQueue::Quit {
                                break 0;
                            }
                            after_queue(&when_done).await;
                        }
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break 1,
                    },
                }
            }
        }
        Some("categories") => {
            let m = open(&a);
            print_json(&m.categories());
            0
        }
        Some("refresh") => {
            let id = id_arg(&a);
            let url = a
                .positional
                .get(2)
                .cloned()
                .unwrap_or_else(|| die("yeni bağlantıyı verin"));
            let m = open(&a);
            apply_overrides(&m, &a);
            let rx = m.subscribe();
            match m.refresh_link(id, &url).await {
                Ok(_) => follow(&m, rx, id, a.json).await,
                Err(e) => fail(e),
            }
        }
        Some("restart") => {
            let id = id_arg(&a);
            let m = open(&a);
            apply_overrides(&m, &a);
            let rx = m.subscribe();
            match m.restart(id) {
                Ok(_) => follow(&m, rx, id, a.json).await,
                Err(e) => fail(e),
            }
        }
        Some("why") => {
            let id = id_arg(&a);
            let m = open(&a);
            match m.store().get(id) {
                Ok(r) => match r.error_code {
                    None => {
                        println!(
                            "{id}: hata yok{}",
                            r.error.map(|e| format!(" ({e})")).unwrap_or_default()
                        );
                        0
                    }
                    Some(code) => {
                        let x = akis_core::explain::explain(code);
                        if a.json {
                            println!(
                                "{}",
                                serde_json::json!({ "error": r.error, "explanation": x })
                            );
                        } else {
                            println!("{}\n{}", x.title, x.why);
                            if let Some(e) = &r.error {
                                println!("ayrıntı: {e}");
                            }
                            let fixes: Vec<&str> = x.fixes.iter().map(|f| f.label).collect();
                            println!("öneri: {}", fixes.join(" · "));
                        }
                        0
                    }
                },
                Err(e) => fail(e),
            }
        }
        Some("diagnose") => {
            let url = a
                .positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| die("bir bağlantı verin"));
            let m = open(&a);
            apply_overrides(&m, &a);
            let json = a.json;
            let mut worst = 0;
            m.diagnose(&url, &mut |s: akis_core::manager::Step| {
                use akis_core::manager::StepState as S;
                if s.state == S::Running {
                    return;
                }
                if s.state == S::Fail {
                    worst = 1;
                }
                if json {
                    println!("{}", serde_json::to_string(&s).unwrap_or_default());
                    return;
                }
                let mark = match s.state {
                    S::Ok => "✓",
                    S::Warn => "!",
                    S::Fail => "✗",
                    S::Skip | S::Running => "·",
                };
                let fix = s.fix.map(|f| format!(" → {}", f.label)).unwrap_or_default();
                println!("{mark} {}: {}{fix}", s.label, s.detail);
            })
            .await;
            worst
        }
        Some("set") => {
            let id = id_arg(&a);
            let m = open(&a);
            let mut s = if a.clear {
                DownloadSettings::default()
            } else {
                m.store().get(id).map(|r| r.settings).unwrap_or_default()
            };
            let new = settings_from(&a);
            if new.connections.is_some() {
                s.connections = new.connections;
            }
            if new.user_agent.is_some() {
                s.user_agent = new.user_agent;
            }
            for (k, v) in new.headers {
                s.headers.retain(|(x, _)| !x.eq_ignore_ascii_case(&k));
                s.headers.push((k, v));
            }
            if new.proxy.is_some() {
                s.proxy = new.proxy;
            }
            s.mirrors.extend(new.mirrors);
            s.sequential |= new.sequential;
            s.ftp_active |= new.ftp_active;
            match m.update_settings(id, s) {
                Ok(r) => {
                    print_json(&r.settings);
                    0
                }
                Err(e) => fail(e),
            }
        }
        Some("rules") => {
            let m = open(&a);
            let mut rules = m.site_rules();
            match a.positional.get(1).map(String::as_str) {
                Some("show") | None => {
                    if a.json {
                        print_json(&rules);
                    } else if rules.is_empty() {
                        eprintln!("site kuralı yok");
                    } else {
                        for r in &rules {
                            let mut parts = Vec::new();
                            if let Some(c) = r.connections {
                                parts.push(format!("{c} bağlantı"));
                            }
                            if let Some(ua) = &r.user_agent {
                                parts.push(format!("UA \"{ua}\""));
                            }
                            for (k, v) in &r.headers {
                                parts.push(format!("{k}: {v}"));
                            }
                            match &r.proxy {
                                Some(RuleProxy::Direct) => parts.push("proxy'siz".into()),
                                Some(RuleProxy::Manual { url }) => {
                                    parts.push(format!("proxy {url}"))
                                }
                                None => {}
                            }
                            for fp in &r.trusted_certs {
                                parts.push(format!(
                                    "güvenilen sertifika {}…",
                                    &fp[..16.min(fp.len())]
                                ));
                            }
                            if r.allow_http {
                                parts.push("şifresiz HTTP'ye izin".into());
                            }
                            println!("{:<28} {}", r.site, parts.join(" · "));
                        }
                    }
                    0
                }
                Some("add") => {
                    let site = a
                        .positional
                        .get(2)
                        .cloned()
                        .unwrap_or_else(|| die("site adını verin"));
                    let s = settings_from(&a);
                    if !s.mirrors.is_empty() {
                        die("--mirror site kuralında kullanılmaz; indirmeye verin");
                    }
                    if s.sequential || s.ftp_active {
                        die(
                            "--sequential ve --ftp-active site kuralında kullanılmaz; indirmeye verin",
                        );
                    }
                    rules.retain(|r| !r.site.eq_ignore_ascii_case(&site));
                    rules.insert(
                        0,
                        SiteRule {
                            site,
                            user_agent: s.user_agent,
                            headers: s.headers,
                            connections: s.connections,
                            proxy: s.proxy,
                            trusted_certs: Vec::new(),
                            // `rules add SİTE --allow-http`: yalnızca bu sitede şifresiz HTTP.
                            allow_http: a.allow_http,
                        },
                    );
                    match m.set_site_rules(rules) {
                        Ok(()) => 0,
                        Err(e) => {
                            eprintln!("hata: {e}");
                            2
                        }
                    }
                }
                Some("rm") => {
                    let site = a
                        .positional
                        .get(2)
                        .cloned()
                        .unwrap_or_else(|| die("site adını verin"));
                    let before = rules.len();
                    rules.retain(|r| !r.site.eq_ignore_ascii_case(&site));
                    if rules.len() == before {
                        return_code(fail(format!("{site} için kural yok")))
                    } else {
                        m.set_site_rules(rules).map_or_else(fail, |()| 0)
                    }
                }
                Some(other) => die(&format!("bilinmeyen rules komutu: {other}")),
            }
        }
        Some("hosts") => {
            let m = open(&a);
            match a.positional.get(1).map(String::as_str) {
                Some("forget") => {
                    let h = a
                        .positional
                        .get(2)
                        .cloned()
                        .unwrap_or_else(|| die("sunucu adını verin"));
                    match m.forget_host(&h) {
                        Ok(true) => 0,
                        Ok(false) => fail(format!("{h} için öğrenilmiş bilgi yok")),
                        Err(e) => fail(e),
                    }
                }
                None | Some("show") => {
                    let hosts = m.hosts().unwrap_or_default();
                    if a.json {
                        print_json(&hosts);
                    } else if hosts.is_empty() {
                        eprintln!("henüz öğrenilmiş sunucu yok");
                    } else {
                        let now = akis_core::state::now_ms();
                        for h in hosts {
                            let mut parts = Vec::new();
                            if let Some(c) = h.max_connections {
                                parts.push(format!("en çok {c} bağlantı (otomatik)"));
                            }
                            if let Some(p) = &h.protocol {
                                parts.push(p.clone());
                            }
                            if let Some(t) = h.ttfb_ms {
                                parts.push(format!("ilk yanıt {t} ms"));
                            }
                            if h.ranges == Some(false) {
                                parts.push("parça göndermiyor".into());
                            }
                            if let Some(u) = h.backoff_until.filter(|&u| u > now) {
                                parts.push(format!("{} sn dinleniyor", (u - now) / 1000 + 1));
                            }
                            println!("{:<32} {}", h.host, parts.join(" · "));
                        }
                    }
                    0
                }
                Some(other) => die(&format!("bilinmeyen hosts komutu: {other}")),
            }
        }
        Some("zip") => {
            let url = a
                .positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| die("bir ZIP adresi verin"));
            let picks: Vec<usize> = a.positional[2..]
                .iter()
                .map(|v| {
                    v.parse()
                        .unwrap_or_else(|_| die(&format!("sıra numarası değil: {v}")))
                })
                .collect();
            let m = open(&a);
            apply_overrides(&m, &a);
            if picks.is_empty() {
                match m.zip_list(&url).await {
                    Err(e) => fail(e),
                    Ok(l) if a.json => {
                        print_json(&l);
                        0
                    }
                    Ok(l) => {
                        for e in &l.entries {
                            let note = if e.dir {
                                "klasör"
                            } else if e.encrypted {
                                "şifreli"
                            } else if !e.supported {
                                "açılamaz"
                            } else {
                                ""
                            };
                            println!(
                                "{:>5}  {:>10}  {}  {note}",
                                e.index,
                                human(e.size as f64),
                                e.path
                            );
                        }
                        eprintln!("{} girdi, arşiv {}", l.entries.len(), human(l.size as f64));
                        0
                    }
                }
            } else {
                match m.zip_extract(&url, &picks, a.out.clone(), &|_, _| {}).await {
                    Err(e) => fail(e),
                    Ok(done) if a.json => {
                        print_json(&done);
                        0
                    }
                    Ok(done) => {
                        for d in &done {
                            println!("{}", d.path.display());
                        }
                        eprintln!("{} dosya açıldı, CRC-32 doğrulandı", done.len());
                        0
                    }
                }
            }
        }
        Some("secrets") => {
            let db =
                a.db.clone()
                    .or_else(akis_core::default_db_path)
                    .unwrap_or_else(|| die("veritabanı konumu bulunamadı; --db verin"));
            let scope = akis_core::secrets::scope_for(
                Some(&db),
                std::env::var("AKIS_SECRETS").ok().as_deref(),
            );
            if a.json {
                print_json(&serde_json::json!({
                    "database": db,
                    "store": scope.label(),
                }));
            } else {
                println!("veritabanı: {}\nparolalar: {}", db.display(), scope.label());
            }
            0
        }
        Some("where") => {
            let target = a
                .positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| die("bir adres ya da indirme numarası verin"));
            let m = open(&a);
            apply_overrides(&m, &a);
            let found = match target.parse::<i64>() {
                Ok(id) => m.server_location(id).await.map_err(|e| e.to_string()),
                Err(_) => akis_core::geo::locate(&m.network(), &target)
                    .await
                    .map(|mut l| {
                        if l.proxy.is_none() {
                            let learned = m
                                .store()
                                .host(&l.host.to_ascii_lowercase())
                                .ok()
                                .flatten()
                                .and_then(|p| p.cdn);
                            l.cdn = learned.or(l.cdn);
                        }
                        l
                    }),
            };
            match found {
                Err(e) => fail(e),
                Ok(l) if a.json => {
                    print_json(&l);
                    0
                }
                Ok(l) => {
                    let mut parts = vec![l.ip.clone().unwrap_or_else(|| "?".into())];
                    // CDN'de ülke şirketin kayıt yeridir, sunucunun değil.
                    if let (Some(c), None) = (&l.country, &l.cdn) {
                        parts.push(c.clone());
                    }
                    parts.push(match (l.distance, l.rtt_ms) {
                        (Some(d), Some(ms)) => format!("{} ({ms} ms)", d.label()),
                        (Some(d), None) => format!("{}, süre ölçülemedi", d.label()),
                        _ => "süre ölçülemedi".into(),
                    });
                    if let Some(c) = &l.cdn {
                        parts.push(format!("CDN: {c}"));
                    }
                    match &l.proxy {
                        Some(p) => println!("{} → proxy {p}: {}", l.host, parts.join(" · ")),
                        None => println!("{} → {}", l.host, parts.join(" · ")),
                    }
                    eprintln!("konum verisi: {} (IP Geolocation by DB-IP)", l.source);
                    0
                }
            }
        }
        Some("cert") => {
            let url = a
                .positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| die("bir https:// adresi verin"));
            let m = open(&a);
            apply_overrides(&m, &a);
            match akis_core::net::certificate(&m.network(), &url).await {
                Err(e) => fail(e),
                Ok(c) => {
                    if a.json && !a.trust {
                        print_json(&c);
                    } else {
                        eprintln!(
                            "{}: SHA-256 {}\n{}",
                            c.host,
                            c.sha256,
                            c.error
                                .as_deref()
                                .map(|e| format!("doğrulanamadı: {e}"))
                                .unwrap_or_else(|| "sertifika geçerli".into())
                        );
                    }
                    if !a.trust {
                        0
                    } else if c.valid {
                        eprintln!("sertifika zaten geçerli; güven eklemeye gerek yok");
                        0
                    } else {
                        let ok = a.yes
                            || {
                                eprint!(
                                    "Yalnızca bu parmak izine, yalnızca {} için güvenilsin mi? (evet/hayır) ",
                                    c.host
                                );
                                let _ = std::io::stderr().flush();
                                let mut line = String::new();
                                let _ = std::io::stdin().read_line(&mut line);
                                matches!(line.trim(), "evet" | "e" | "yes" | "y")
                            };
                        if ok {
                            m.trust_certificate(&c.host, &c.sha256)
                                .map_or_else(fail, |()| {
                                    eprintln!("eklendi: akis rules show");
                                    0
                                })
                        } else {
                            eprintln!("vazgeçildi");
                            1
                        }
                    }
                }
            }
        }
        Some("prefs") => {
            let m = open(&a);
            let mut p = m.preferences();
            if a.positional.get(1).map(String::as_str) == Some("set") {
                if let Some(c) = a.connections {
                    p.connections = c;
                }
                for (k, v) in &a.switches {
                    match k.as_str() {
                        "auto-connections" => p.auto_connections = on_off(v),
                        "allow-more" => p.allow_more_connections = on_off(v),
                        "ignore-mtime" => p.ignore_mtime = on_off(v),
                        "duplicates" => p.duplicates = dup_policy(v),
                        "category-folders" => p.category_folders = on_off(v),
                        "remember-category-folder" => p.remember_category_folder = on_off(v),
                        "mark-origin" => p.mark_origin = on_off(v),
                        "server-time" => p.server_time = on_off(v),
                        _ => {}
                    }
                }
                if let Err(e) = m.set_preferences(p) {
                    return_code(fail(e));
                }
            }
            print_json(&m.preferences());
            0
        }
        Some("resume") => {
            let id = id_arg(&a);
            let m = open(&a);
            apply_overrides(&m, &a);
            let rx = m.subscribe();
            match m.resume(id) {
                Ok(_) => follow(&m, rx, id, a.json).await,
                Err(e) => fail(e),
            }
        }
        Some("list") => {
            let m = open(&a);
            let list = m.list().unwrap_or_default();
            if a.json {
                println!("{}", serde_json::to_string(&list).unwrap_or_default());
            } else if list.is_empty() {
                eprintln!("liste boş");
            } else {
                for r in list {
                    let size = r
                        .size
                        .map(|s| human(s as f64))
                        .unwrap_or_else(|| "?".into());
                    let name = r.name.clone().unwrap_or_else(|| r.url.clone());
                    println!(
                        "{:>5}  {:<12}  {:>9} / {:<9}  {name}",
                        r.id,
                        status_text(r.status),
                        human(r.downloaded as f64),
                        size
                    );
                }
            }
            0
        }
        Some("rm") => {
            let id = id_arg(&a);
            let m = open(&a);
            match m.remove(id, !a.keep_partial) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("hata: {e}");
                    1
                }
            }
        }
        Some("net") => {
            let m = open(&a);
            match a.positional.get(1).map(String::as_str) {
                Some("show") | None => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(m.network().config()).unwrap_or_default()
                    );
                    0
                }
                Some("set") => {
                    let cfg = network_from(m.network().config(), &a);
                    match m.set_network(cfg) {
                        Ok(()) => {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(m.network().config())
                                    .unwrap_or_default()
                            );
                            0
                        }
                        Err(e) => {
                            eprintln!("hata: {e}");
                            2
                        }
                    }
                }
                Some("test") => {
                    apply_overrides(&m, &a);
                    let url = a
                        .positional
                        .get(2)
                        .map(String::as_str)
                        .unwrap_or(akis_core::net::TEST_URL);
                    match akis_core::net::test(&m.network(), url).await {
                        Ok(r) => {
                            if a.json {
                                println!("{}", serde_json::to_string(&r).unwrap_or_default());
                            } else {
                                println!(
                                    "HTTP {} · {} ms · {}\n{}",
                                    r.status, r.millis, r.url, r.body
                                );
                            }
                            0
                        }
                        Err(e) => {
                            eprintln!("hata: {e}");
                            1
                        }
                    }
                }
                Some(other) => die(&format!("bilinmeyen net komutu: {other}")),
            }
        }
        Some(other) => {
            if let Some(c) = extra::run_extra(other, &a).await {
                c
            } else {
                die(&format!("bilinmeyen komut: {other}"))
            }
        }
        None => die("bir komut verin"),
    };
    std::process::exit(code);
}
