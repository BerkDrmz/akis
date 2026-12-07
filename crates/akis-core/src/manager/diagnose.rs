//! "Neden indiremiyorum?" ağ teşhisi (§13 madde 10): bağlantıyı adım adım sınar ve ilk
//! takıldığı yerde nedenini ve düzeltmesini söyler.
//!
//! Adımlar: internet yolu (bağdaştırıcı), proxy, ad çözümleme (DNS; engel varsa şifreli DNS ile
//! karşılaştırma), sunucuya TCP bağlantısı, güvenli bağlantı (sertifika), HTTPS incelemesi
//! (antivirüs / kurum ağı), saat, sunucu yanıtı. İstekler indirmeyle aynı ayarlarla (site
//! kuralı, proxy, DNS, bağdaştırıcı, onaylı sertifika, UA) yapılır; tek bir `Range: bytes=0-0`
//! isteğinden fazlası gönderilmez ve dosyaya bir şey yazılmaz.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use reqwest::header;
use serde::Serialize;

use super::Manager;
use crate::explain::{self, Code, Fix, FixAction};
use crate::net::{self, Dns, DnsServer, Network, NetworkConfig, Proxy};
use crate::rules::DownloadSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Running,
    Ok,
    Warn,
    Fail,
    Skip,
}

/// Teşhisin bir adımı. Aynı `id` önce `running`, sonra sonucuyla gelir.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub id: &'static str,
    pub label: &'static str,
    pub state: StepState,
    pub detail: String,
    pub fix: Option<FixAction>,
}

const STEPS: [(&str, &str); 8] = [
    ("route", "İnternet bağlantısı"),
    ("proxy", "Proxy"),
    ("dns", "Ad çözümleme (DNS)"),
    ("connect", "Sunucuya bağlantı"),
    ("tls", "Güvenli bağlantı"),
    ("inspect", "HTTPS incelemesi"),
    ("clock", "Saat"),
    ("http", "Sunucu yanıtı"),
];

const SHORT: Duration = Duration::from_secs(8);

/// HTTPS trafiğini kendi sertifikasıyla açıp inceleyen yazılım ve ağ cihazları. Uç sertifikanın
/// verenindeki adlar (DER içinde düz metin).
const INSPECTORS: [(&str, &str); 26] = [
    ("Kaspersky", "Kaspersky"),
    ("ESET SSL", "ESET"),
    ("Avast", "Avast"),
    ("AVG Web", "AVG"),
    ("Bitdefender", "Bitdefender"),
    ("Norton", "Norton"),
    ("Sophos", "Sophos"),
    ("Fortinet", "Fortinet"),
    ("FortiGate", "FortiGate"),
    ("Zscaler", "Zscaler"),
    ("Netskope", "Netskope"),
    ("McAfee", "McAfee"),
    ("Trend Micro", "Trend Micro"),
    ("Webroot", "Webroot"),
    ("Check Point", "Check Point"),
    ("Palo Alto", "Palo Alto Networks"),
    ("Cisco Umbrella", "Cisco Umbrella"),
    ("Avira", "Avira"),
    ("Dr.Web", "Dr.Web"),
    ("Blue Coat", "Blue Coat"),
    ("Forcepoint", "Forcepoint"),
    ("WatchGuard", "WatchGuard"),
    ("mitmproxy", "mitmproxy"),
    ("Charles Proxy", "Charles"),
    ("Proxyman", "Proxyman"),
    ("PortSwigger", "Burp Suite"),
];

/// Sertifikayı veren HTTPS incelemesi yapan bilinen bir yazılım mı?
pub fn inspector(der: &[u8]) -> Option<&'static str> {
    INSPECTORS
        .iter()
        .find(|(needle, _)| der.windows(needle.len()).any(|w| w == needle.as_bytes()))
        .map(|(_, name)| *name)
}

fn fix(kind: Fix) -> Option<FixAction> {
    Some(FixAction {
        kind,
        label: kind.label(),
    })
}

struct Run<'a> {
    on: &'a mut (dyn FnMut(Step) + Send),
    done: usize,
}

impl Run<'_> {
    fn start(&mut self, i: usize) {
        let (id, label) = STEPS[i];
        (self.on)(Step {
            id,
            label,
            state: StepState::Running,
            detail: String::new(),
            fix: None,
        });
    }

    fn end(&mut self, i: usize, state: StepState, detail: impl Into<String>, f: Option<FixAction>) {
        let (id, label) = STEPS[i];
        (self.on)(Step {
            id,
            label,
            state,
            detail: detail.into(),
            fix: f,
        });
        self.done = self.done.max(i + 1);
    }

    /// İlk engelden sonraki adımlar anlamsız: atlandı olarak kapanır.
    fn skip_rest(&mut self, why: &str) {
        for i in self.done..STEPS.len() {
            self.end(i, StepState::Skip, why, None);
        }
    }
}

fn dns_name(dns: &Dns) -> &'static str {
    match dns {
        Dns::System => "sistem DNS'i",
        Dns::Doh { .. } => "şifreli DNS (DoH)",
        Dns::Dot { .. } => "şifreli DNS (DoT)",
    }
}

fn human_size(n: u64) -> String {
    const U: [&str; 5] = ["bayt", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < U.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} bayt")
    } else {
        format!("{} {}", format!("{v:.1}").replace('.', ","), U[i])
    }
}

fn ips_text(ips: &[IpAddr]) -> String {
    let mut v: Vec<String> = ips.iter().take(2).map(IpAddr::to_string).collect();
    if ips.len() > 2 {
        v.push(format!("+{}", ips.len() - 2));
    }
    v.join(", ")
}

impl Manager {
    /// Adresi indirmeyle aynı ayarlarla adım adım sınar; her adım `on` ile bildirilir.
    pub async fn diagnose(&self, url: &str, on: &mut (dyn FnMut(Step) + Send)) {
        let mut run = Run { on, done: 0 };
        let parsed = match url::Url::parse(url.trim()) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => u,
            _ => {
                run.end(
                    0,
                    StepState::Fail,
                    "Adres geçerli bir http(s) bağlantısı değil.",
                    fix(Fix::NewLink),
                );
                run.skip_rest("Adres geçersiz.");
                return;
            }
        };
        let host = parsed
            .host_str()
            .unwrap_or_default()
            .trim_matches(['[', ']'])
            .to_string();
        let port = parsed.port_or_known_default().unwrap_or(443);
        let https = parsed.scheme() == "https";
        let opts = self.options_for(
            parsed.as_str(),
            self.default_dir.clone(),
            &DownloadSettings::default(),
        );
        let network = opts.network.clone();
        let cfg: NetworkConfig = network.config().clone();

        // 1. İnternet yolu.
        run.start(0);
        if let Some(i) = &cfg.interface
            && !net::interfaces().iter().any(|n| n == i)
        {
            run.end(0, StepState::Fail, format!("İndirmeler yalnızca \"{i}\" bağdaştırıcısından çıkacak şekilde ayarlı, ama bu bağdaştırıcı şu an yok (VPN kapalı olabilir)."), fix(Fix::NetworkSettings));
            run.skip_rest("Bağdaştırıcı olmadan denenmedi.");
            return;
        }
        let local = ["1.1.1.1:53", "[2606:4700:4700::1111]:53"]
            .iter()
            .find_map(|t| {
                // UDP "bağlantısı" paket göndermez; yalnızca işletim sisteminin bir yol seçip
                // seçemediğini gösterir.
                let target: SocketAddr = t.parse().ok()?;
                let bind = if target.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                };
                let s = UdpSocket::bind(bind).ok()?;
                s.connect(target).ok()?;
                s.local_addr().ok()
            });
        let loopback =
            host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        match (&local, &cfg.interface) {
            _ if loopback => run.end(
                0,
                StepState::Skip,
                "Adres bu bilgisayarda; internet gerekmiyor.",
                None,
            ),
            (None, _) => {
                run.end(
                    0,
                    StepState::Fail,
                    "Bilgisayarın internete giden bir yolu yok: Wi-Fi ya da kablo bağlı mı bakın.",
                    None,
                );
                run.skip_rest("İnternet yokken denenmedi.");
                return;
            }
            (Some(_), Some(i)) => run.end(
                0,
                StepState::Ok,
                format!("Ağ var; indirmeler \"{i}\" bağdaştırıcısından çıkıyor."),
                None,
            ),
            (Some(a), None) => run.end(
                0,
                StepState::Ok,
                format!(
                    "Ağ var ({} üzerinden).",
                    if a.is_ipv4() { "IPv4" } else { "IPv6" }
                ),
                None,
            ),
        }

        // 2. Proxy.
        run.start(1);
        let mut proxy_resolves = false;
        match &cfg.proxy {
            Proxy::None => run.end(1, StepState::Skip, "Proxy kullanılmıyor.", None),
            Proxy::System => run.end(
                1,
                StepState::Skip,
                "Sistemin proxy ayarı kullanılıyor.",
                None,
            ),
            Proxy::Manual { url: p } => {
                let pu = url::Url::parse(p.trim()).ok();
                proxy_resolves = pu
                    .as_ref()
                    .is_some_and(|u| u.scheme() != "socks5" && u.scheme() != "socks4");
                let target = pu.as_ref().and_then(|u| {
                    Some((
                        u.host_str()?.trim_matches(['[', ']']).to_string(),
                        u.port_or_known_default().unwrap_or(1080),
                    ))
                });
                match target {
                    None => {
                        run.end(
                            1,
                            StepState::Fail,
                            "Proxy adresi okunamadı.",
                            fix(Fix::NetworkSettings),
                        );
                        run.skip_rest("Proxy olmadan denenmedi.");
                        return;
                    }
                    Some((ph, pp)) => match tokio::time::timeout(
                        SHORT,
                        tokio::net::TcpStream::connect((ph.as_str(), pp)),
                    )
                    .await
                    {
                        Ok(Ok(_)) => run.end(
                            1,
                            StepState::Ok,
                            format!("Proxy yanıt veriyor ({ph}:{pp})."),
                            None,
                        ),
                        Ok(Err(e)) => {
                            run.end(1, StepState::Fail, format!("Proxy'ye bağlanılamadı ({ph}:{pp}): {e}. Proxy açık mı, adres doğru mu bakın."), fix(Fix::NetworkSettings));
                            run.skip_rest("Proxy'ye ulaşılamadığı için denenmedi.");
                            return;
                        }
                        Err(_) => {
                            run.end(
                                1,
                                StepState::Fail,
                                format!(
                                    "Proxy {} sn içinde yanıt vermedi ({ph}:{pp}).",
                                    SHORT.as_secs()
                                ),
                                fix(Fix::NetworkSettings),
                            );
                            run.skip_rest("Proxy'ye ulaşılamadığı için denenmedi.");
                            return;
                        }
                    },
                }
            }
        }

        // 3. DNS.
        run.start(2);
        let mut ips: Vec<IpAddr> = Vec::new();
        if let Ok(ip) = host.parse::<IpAddr>() {
            ips.push(ip);
            run.end(
                2,
                StepState::Skip,
                "Adres bir IP; ad çözümlemesi gerekmiyor.",
                None,
            );
        } else {
            match tokio::time::timeout(SHORT, network.resolve(&host)).await {
                Ok(Ok(found)) if !found.is_empty() => {
                    run.end(
                        2,
                        StepState::Ok,
                        format!("{host} → {} ({}).", ips_text(&found), dns_name(&cfg.dns)),
                        None,
                    );
                    ips = found;
                }
                other => {
                    // İşletim sisteminin İngilizce hata metni kullanıcıya bir şey
                    // anlatmıyor; yalnızca kendi bildiğimiz nedenleri yaz.
                    let why = match other {
                        Ok(Err(_)) => String::new(),
                        Ok(Ok(_)) => " (kayıt yok)".into(),
                        Err(_) => format!(" ({} sn içinde yanıt yok)", SHORT.as_secs()),
                    };
                    if proxy_resolves {
                        run.end(2, StepState::Warn, format!("Ad bu bilgisayarda çözülemedi{why}; proxy kendisi çözdüğü için sorun olmayabilir."), None);
                    } else {
                        // Engel mi, yok mu? Aynı adı şifreli DNS'e (Cloudflare DoH) sor.
                        let alt = if matches!(cfg.dns, Dns::System) {
                            let doh = Network::new(NetworkConfig {
                                dns: Dns::Doh {
                                    server: DnsServer::Cloudflare,
                                },
                                ..cfg.clone()
                            })
                            .ok();
                            match doh {
                                Some(n) => tokio::time::timeout(SHORT, n.resolve(&host))
                                    .await
                                    .ok()
                                    .and_then(Result::ok)
                                    .filter(|v| !v.is_empty()),
                                None => None,
                            }
                        } else {
                            None
                        };
                        match alt {
                            Some(found) => run.end(2, StepState::Fail, format!("Sistem DNS'i \"{host}\" adını çözemiyor{why}, ama şifreli DNS çözüyor ({}). İnternet sağlayıcınızın DNS'i siteyi engelliyor olabilir; Ağ ayarlarından şifreli DNS (DoH) seçin.", ips_text(&found)), fix(Fix::NetworkSettings)),
                            None => run.end(2, StepState::Fail, format!("\"{host}\" adı bulunamadı{why}. Adres yanlış yazılmış ya da site kapanmış olabilir."), fix(if matches!(cfg.dns, Dns::System) { Fix::NewLink } else { Fix::NetworkSettings })),
                        }
                        run.skip_rest("Ad çözülemediği için denenmedi.");
                        return;
                    }
                }
            }
        }

        // 4. TCP.
        run.start(3);
        if matches!(cfg.proxy, Proxy::Manual { .. }) {
            run.end(
                3,
                StepState::Skip,
                "Bağlantı proxy üzerinden kuruluyor; sunucu yanıtında sınanır.",
                None,
            );
        } else if cfg.interface.is_some() {
            run.end(
                3,
                StepState::Skip,
                "Bağdaştırıcıya bağlı bağlantı sunucu yanıtında sınanır.",
                None,
            );
        } else if let Some(ip) = ips.first().copied() {
            match tokio::time::timeout(SHORT, tokio::net::TcpStream::connect((ip, port))).await {
                Ok(Ok(_)) => run.end(
                    3,
                    StepState::Ok,
                    format!("{ip}:{port} bağlantıyı kabul etti."),
                    None,
                ),
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    run.end(3, StepState::Fail, format!("Sunucu bağlantıyı reddediyor (bağlantı noktası {port}). Site kapalı olabilir."), fix(Fix::Retry));
                    run.skip_rest("Sunucuya bağlanılamadığı için denenmedi.");
                    return;
                }
                Ok(Err(e)) => {
                    run.end(
                        3,
                        StepState::Fail,
                        format!("Sunucuya ulaşılamadı: {e}."),
                        fix(Fix::NetworkSettings),
                    );
                    run.skip_rest("Sunucuya bağlanılamadığı için denenmedi.");
                    return;
                }
                Err(_) => {
                    run.end(3, StepState::Fail, format!("Sunucu {} sn içinde yanıt vermedi. Bir güvenlik duvarı, internet sağlayıcısı ya da antivirüs bağlantıyı engelliyor olabilir; VPN veya proxy ile deneyin.", SHORT.as_secs()), fix(Fix::NetworkSettings));
                    run.skip_rest("Sunucuya bağlanılamadığı için denenmedi.");
                    return;
                }
            }
        }

        // 5–8. Tek istek: TLS, inceleme, saat, yanıt.
        run.start(4);
        let seen: net::Seen = Arc::new(Mutex::new(None));
        let client = match network.client_with(
            opts.allow_insecure_http,
            &opts.trusted_certs,
            Some(seen.clone()),
        ) {
            Ok(c) => c,
            Err(e) => {
                run.end(4, StepState::Fail, e.to_string(), fix(Fix::NetworkSettings));
                run.skip_rest("Ağ ayarı geçersiz.");
                return;
            }
        };
        let mut req = client
            .get(parsed.clone())
            .header(header::RANGE, "bytes=0-0");
        for (k, v) in &opts.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let res = tokio::time::timeout(Duration::from_secs(20), req.send()).await;
        let der = seen.lock().unwrap().clone();
        let found_inspector = der.as_deref().and_then(inspector);
        let resp = match res {
            Err(_) => {
                run.end(
                    4,
                    StepState::Fail,
                    "Sunucu 20 sn içinde yanıt vermedi.",
                    fix(Fix::Retry),
                );
                run.skip_rest("Yanıt gelmediği için denenmedi.");
                return;
            }
            Ok(Err(e)) => {
                let code = crate::download::error_code(&e);
                let text = crate::download::explain(&e);
                if !https && !opts.allow_insecure_http {
                    let x = explain::explain(Code::Insecure);
                    run.end(4, StepState::Fail, x.why, fix(Fix::NewLink));
                } else if let Some(name) = found_inspector {
                    run.end(4, StepState::Fail, format!("Sertifika doğrulanamadı: bağlantıyı {name} kendi sertifikasıyla açıyor ve sistem bu sertifikaya güvenmiyor."), fix(Fix::Certificate));
                    run.start(5);
                    run.end(5, StepState::Fail, format!("{name} HTTPS trafiğini inceliyor. Bu yazılımın ayarlarında bu siteyi ya da Akış'ı HTTPS taramasından çıkarın."), None);
                } else {
                    let f = match code {
                        Code::CertTime => fix(Fix::Clock),
                        Code::Cert => fix(Fix::Certificate),
                        Code::Proxy | Code::ProxyAuth | Code::Interface | Code::Dns => {
                            fix(Fix::NetworkSettings)
                        }
                        _ => fix(Fix::Retry),
                    };
                    let hint = if code == Code::ConnReset && https {
                        " Bağlantı güvenli el sıkışması sırasında kesildiyse internet sağlayıcısı ya da bir güvenlik yazılımı siteyi engelliyor olabilir."
                    } else {
                        ""
                    };
                    // Ham kütüphane metni ("invalid peer certificate: …") yerine
                    // bilinen kodlarda sade açıklama; bilinmeyende eldeki metin.
                    let text = match code {
                        Code::Cert => "Sunucunun sertifikası doğrulanamadı: sistem bu sertifikayı verene güvenmiyor. Kendi sunucunuzsa ya da kurum ağındaysanız sertifikaya bakıp yalnızca bu site için güvenebilirsiniz.".to_string(),
                        Code::Network | Code::Unknown => text,
                        c => explain::explain(c).why.to_string(),
                    };
                    run.end(4, StepState::Fail, format!("{text}{hint}"), f);
                    if code == Code::CertTime {
                        run.start(6);
                        let now = httpdate::fmt_http_date(SystemTime::now());
                        run.end(6, StepState::Warn, format!("Sertifikanın tarihi tutmuyor; bilgisayarın saati: {now}. Saat yanlışsa düzeltin."), fix(Fix::Clock));
                    }
                }
                run.skip_rest("Güvenli bağlantı kurulamadığı için denenmedi.");
                return;
            }
            Ok(Ok(r)) => r,
        };
        if https {
            let detail = if opts.trusted_certs.is_empty() {
                format!(
                    "{} ile şifreli; sertifika geçerli.",
                    match resp.version() {
                        reqwest::Version::HTTP_2 => "HTTP/2",
                        reqwest::Version::HTTP_3 => "HTTP/3",
                        _ => "HTTP/1.1",
                    }
                )
            } else {
                "Şifreli; sertifika geçerli ya da bu site için onayladığınız sertifika.".into()
            };
            run.end(4, StepState::Ok, detail, None);
            run.start(5);
            match found_inspector {
                Some(name) => run.end(5, StepState::Warn, format!("Bağlantıyı {name} kendi sertifikasıyla açıp inceliyor. İndirme çalışır, ama yavaşlarsa ya da kesilirse bu yazılımda siteyi HTTPS taramasından çıkarın."), None),
                None => run.end(5, StepState::Ok, "Araya giren bir HTTPS incelemesi görünmüyor.", None),
            }
        } else {
            run.end(
                4,
                StepState::Warn,
                "Bağlantı şifresiz (http://); araya giren biri dosyayı değiştirebilir.",
                None,
            );
            run.start(5);
            run.end(
                5,
                StepState::Skip,
                "Şifresiz bağlantıda sertifika yok.",
                None,
            );
        }

        run.start(6);
        let date = resp
            .headers()
            .get(header::DATE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| httpdate::parse_http_date(v).ok());
        match date {
            None => run.end(6, StepState::Skip, "Sunucu saatini bildirmedi.", None),
            Some(server) => {
                let now = SystemTime::now();
                let (skew, ahead) = match now.duration_since(server) {
                    Ok(d) => (d, true),
                    Err(e) => (e.duration(), false),
                };
                let secs = skew.as_secs();
                let text = if secs >= 3600 {
                    format!("{} sa {} dk", secs / 3600, secs % 3600 / 60)
                } else if secs >= 60 {
                    format!("{} dk", secs / 60)
                } else {
                    format!("{secs} sn")
                };
                let way = if ahead { "ileri" } else { "geri" };
                if secs > 300 {
                    run.end(6, StepState::Fail, format!("Bilgisayarın saati sunucuya göre {text} {way}. Sertifika ve bağlantı süresi hatalarına yol açar; saati otomatik ayarlayın."), fix(Fix::Clock));
                } else if secs > 90 {
                    run.end(
                        6,
                        StepState::Warn,
                        format!("Saat sunucuya göre {text} {way}; şimdilik sorun değil."),
                        fix(Fix::Clock),
                    );
                } else {
                    run.end(6, StepState::Ok, "Saat doğru.", None);
                }
            }
        }

        run.start(7);
        let status = resp.status().as_u16();
        let html = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("text/html"));
        if resp.status().is_success() {
            if html {
                run.end(7, StepState::Warn, "Sunucu yanıt veriyor ama dosya yerine bir web sayfası gönderiyor (giriş ya da bekleme sayfası olabilir). Sayfadan indirme bağlantısını yeniden alın.", fix(Fix::NewLink));
            } else {
                let size = crate::download::total_from_headers(resp.headers())
                    .or(resp.content_length().filter(|_| status == 200));
                let size = size
                    .map(|n| format!(", {}", human_size(n)))
                    .unwrap_or_default();
                run.end(
                    7,
                    StepState::Ok,
                    format!("Dosya hazır (HTTP {status}{size}). Bağlantıda sorun görünmüyor."),
                    None,
                );
            }
        } else {
            let code = Code::from_status(status);
            let x = explain::explain(code);
            let state = if code == Code::RateLimited {
                StepState::Warn
            } else {
                StepState::Fail
            };
            let first = x.fixes.iter().map(|f| f.kind).find(|k| *k != Fix::Diagnose);
            run.end(
                7,
                state,
                format!("{} (HTTP {status}). {}", x.title, x.why),
                first.and_then(fix),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_inspecting_issuers() {
        let mut der = vec![0x30, 0x82, 0x01, 0x00];
        der.extend_from_slice(b"\x0c\x22ESET SSL Filter CA");
        assert_eq!(inspector(&der), Some("ESET"));
        assert_eq!(inspector(b"\x30\x82 Let's Encrypt R3"), None);
    }
}
