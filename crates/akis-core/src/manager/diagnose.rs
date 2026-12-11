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

const STEPS: [(&str, &str, &str); 8] = [
    ("route", "İnternet bağlantısı", "Internet connection"),
    ("proxy", "Proxy", "Proxy"),
    ("dns", "Ad çözümleme (DNS)", "Name resolution (DNS)"),
    ("connect", "Sunucuya bağlantı", "Server connection"),
    ("tls", "Güvenli bağlantı", "Secure connection"),
    ("inspect", "HTTPS incelemesi", "HTTPS inspection"),
    ("clock", "Saat", "Clock"),
    ("http", "Sunucu yanıtı", "Server response"),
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

fn fix(kind: Fix, en: bool) -> Option<FixAction> {
    Some(FixAction {
        kind,
        label: kind.label_in(en),
    })
}

fn tr_en<'a>(en: bool, tr: &'a str, en_text: &'a str) -> &'a str {
    if en { en_text } else { tr }
}

struct Run<'a> {
    on: &'a mut (dyn FnMut(Step) + Send),
    done: usize,
    en: bool,
}

impl Run<'_> {
    fn step_meta(&self, i: usize) -> (&'static str, &'static str) {
        let (id, tr, en) = STEPS[i];
        (id, if self.en { en } else { tr })
    }

    fn start(&mut self, i: usize) {
        let (id, label) = self.step_meta(i);
        (self.on)(Step {
            id,
            label,
            state: StepState::Running,
            detail: String::new(),
            fix: None,
        });
    }

    fn end(&mut self, i: usize, state: StepState, detail: impl Into<String>, f: Option<FixAction>) {
        let (id, label) = self.step_meta(i);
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

fn dns_name(dns: &Dns, en: bool) -> &'static str {
    match (dns, en) {
        (Dns::System, false) => "sistem DNS'i",
        (Dns::System, true) => "system DNS",
        (Dns::Doh { .. }, false) => "şifreli DNS (DoH)",
        (Dns::Doh { .. }, true) => "encrypted DNS (DoH)",
        (Dns::Dot { .. }, false) => "şifreli DNS (DoT)",
        (Dns::Dot { .. }, true) => "encrypted DNS (DoT)",
    }
}

fn human_size(n: u64, en: bool) -> String {
    let units = if en {
        ["bytes", "KB", "MB", "GB", "TB"]
    } else {
        ["bayt", "KB", "MB", "GB", "TB"]
    };
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} {}", units[0])
    } else if en {
        format!("{v:.1} {}", units[i])
    } else {
        format!("{} {}", format!("{v:.1}").replace('.', ","), units[i])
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
    /// Adresi indirmeyle aynı ayarlarla adım adım sınar (Türkçe); her adım `on` ile bildirilir.
    pub async fn diagnose(&self, url: &str, on: &mut (dyn FnMut(Step) + Send)) {
        self.diagnose_in(url, false, on).await;
    }

    /// Adresi indirmeyle aynı ayarlarla adım adım sınar (`en = true` İngilizce, `false` Türkçe).
    pub async fn diagnose_in(&self, url: &str, en: bool, on: &mut (dyn FnMut(Step) + Send)) {
        let mut run = Run { on, done: 0, en };
        let parsed = match url::Url::parse(url.trim()) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => u,
            _ => {
                run.end(
                    0,
                    StepState::Fail,
                    tr_en(
                        en,
                        "Adres geçerli bir http(s) bağlantısı değil.",
                        "This is not a valid http(s) address.",
                    ),
                    fix(Fix::NewLink, en),
                );
                run.skip_rest(tr_en(en, "Adres geçersiz.", "Invalid address."));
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
            run.end(
                0,
                StepState::Fail,
                if en {
                    format!("Downloads are bound to interface \"{i}\", which is currently unavailable (your VPN may be disconnected).")
                } else {
                    format!("İndirmeler yalnızca \"{i}\" bağdaştırıcısından çıkacak şekilde ayarlı, ama bu bağdaştırıcı şu an yok (VPN kapalı olabilir).")
                },
                fix(Fix::NetworkSettings, en),
            );
            run.skip_rest(tr_en(
                en,
                "Bağdaştırıcı olmadan denenmedi.",
                "Skipped without the bound interface.",
            ));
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
                tr_en(
                    en,
                    "Adres bu bilgisayarda; internet gerekmiyor.",
                    "Address is on this computer; internet is not needed.",
                ),
                None,
            ),
            (None, _) => {
                run.end(
                    0,
                    StepState::Fail,
                    tr_en(
                        en,
                        "Bilgisayarın internete giden bir yolu yok: Wi-Fi ya da kablo bağlı mı bakın.",
                        "This computer has no route to the internet: check your Wi-Fi or cable connection.",
                    ),
                    None,
                );
                run.skip_rest(tr_en(
                    en,
                    "İnternet yokken denenmedi.",
                    "Skipped with no internet connection.",
                ));
                return;
            }
            (Some(_), Some(i)) => run.end(
                0,
                StepState::Ok,
                if en {
                    format!("Network available; downloads use interface \"{i}\".")
                } else {
                    format!("Ağ var; indirmeler \"{i}\" bağdaştırıcısından çıkıyor.")
                },
                None,
            ),
            (Some(a), None) => run.end(
                0,
                StepState::Ok,
                if en {
                    format!(
                        "Network available (over {}).",
                        if a.is_ipv4() { "IPv4" } else { "IPv6" }
                    )
                } else {
                    format!(
                        "Ağ var ({} üzerinden).",
                        if a.is_ipv4() { "IPv4" } else { "IPv6" }
                    )
                },
                None,
            ),
        }

        // 2. Proxy.
        run.start(1);
        let mut proxy_resolves = false;
        match &cfg.proxy {
            Proxy::None => run.end(
                1,
                StepState::Skip,
                tr_en(en, "Proxy kullanılmıyor.", "No proxy in use."),
                None,
            ),
            Proxy::System => run.end(
                1,
                StepState::Skip,
                tr_en(
                    en,
                    "Sistemin proxy ayarı kullanılıyor.",
                    "Using system proxy settings.",
                ),
                None,
            ),
            Proxy::Pac { url: pac_url } => run.end(
                1,
                StepState::Ok,
                tr_en(
                    en,
                    &format!("PAC betiği etkin: {pac_url}"),
                    &format!("PAC script active: {pac_url}"),
                ),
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
                            tr_en(
                                en,
                                "Proxy adresi okunamadı.",
                                "Could not parse the proxy address.",
                            ),
                            fix(Fix::NetworkSettings, en),
                        );
                        run.skip_rest(tr_en(
                            en,
                            "Proxy olmadan denenmedi.",
                            "Skipped without a valid proxy.",
                        ));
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
                            if en {
                                format!("Proxy is responding ({ph}:{pp}).")
                            } else {
                                format!("Proxy yanıt veriyor ({ph}:{pp}).")
                            },
                            None,
                        ),
                        Ok(Err(e)) => {
                            run.end(
                                1,
                                StepState::Fail,
                                if en {
                                    format!("Could not connect to proxy ({ph}:{pp}): {e}. Check that it is running and the address is right.")
                                } else {
                                    format!("Proxy'ye bağlanılamadı ({ph}:{pp}): {e}. Proxy açık mı, adres doğru mu bakın.")
                                },
                                fix(Fix::NetworkSettings, en),
                            );
                            run.skip_rest(tr_en(
                                en,
                                "Proxy'ye ulaşılamadığı için denenmedi.",
                                "Skipped because the proxy could not be reached.",
                            ));
                            return;
                        }
                        Err(_) => {
                            run.end(
                                1,
                                StepState::Fail,
                                if en {
                                    format!(
                                        "Proxy did not respond within {} s ({ph}:{pp}).",
                                        SHORT.as_secs()
                                    )
                                } else {
                                    format!(
                                        "Proxy {} sn içinde yanıt vermedi ({ph}:{pp}).",
                                        SHORT.as_secs()
                                    )
                                },
                                fix(Fix::NetworkSettings, en),
                            );
                            run.skip_rest(tr_en(
                                en,
                                "Proxy'ye ulaşılamadığı için denenmedi.",
                                "Skipped because the proxy could not be reached.",
                            ));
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
                tr_en(
                    en,
                    "Adres bir IP; ad çözümlemesi gerekmiyor.",
                    "Address is an IP; name resolution is not needed.",
                ),
                None,
            );
        } else {
            match tokio::time::timeout(SHORT, network.resolve(&host)).await {
                Ok(Ok(found)) if !found.is_empty() => {
                    run.end(
                        2,
                        StepState::Ok,
                        format!(
                            "{host} → {} ({}).",
                            ips_text(&found),
                            dns_name(&cfg.dns, en)
                        ),
                        None,
                    );
                    ips = found;
                }
                other => {
                    // İşletim sisteminin ham hata metni yerine yalnızca kendi bildiğimiz nedenler.
                    let why = match other {
                        Ok(Err(_)) => String::new(),
                        Ok(Ok(_)) => tr_en(en, " (kayıt yok)", " (no record)").into(),
                        Err(_) => {
                            if en {
                                format!(" (no response in {} s)", SHORT.as_secs())
                            } else {
                                format!(" ({} sn içinde yanıt yok)", SHORT.as_secs())
                            }
                        }
                    };
                    if proxy_resolves {
                        run.end(
                            2,
                            StepState::Warn,
                            if en {
                                format!("Name could not be resolved on this computer{why}; the proxy resolves names itself, so this may be fine.")
                            } else {
                                format!("Ad bu bilgisayarda çözülemedi{why}; proxy kendisi çözdüğü için sorun olmayabilir.")
                            },
                            None,
                        );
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
                            Some(found) => run.end(
                                2,
                                StepState::Fail,
                                if en {
                                    format!("System DNS cannot resolve \"{host}\"{why}, but encrypted DNS can ({}). Your ISP's DNS may be blocking this site; choose encrypted DNS (DoH) in Network settings.", ips_text(&found))
                                } else {
                                    format!("Sistem DNS'i \"{host}\" adını çözemiyor{why}, ama şifreli DNS çözüyor ({}). İnternet sağlayıcınızın DNS'i siteyi engelliyor olabilir; Ağ ayarlarından şifreli DNS (DoH) seçin.", ips_text(&found))
                                },
                                fix(Fix::NetworkSettings, en),
                            ),
                            None => run.end(
                                2,
                                StepState::Fail,
                                if en {
                                    format!("Could not find \"{host}\"{why}. The address may be misspelled or the site may be offline.")
                                } else {
                                    format!("\"{host}\" adı bulunamadı{why}. Adres yanlış yazılmış ya da site kapanmış olabilir.")
                                },
                                fix(
                                    if matches!(cfg.dns, Dns::System) {
                                        Fix::NewLink
                                    } else {
                                        Fix::NetworkSettings
                                    },
                                    en,
                                ),
                            ),
                        }
                        run.skip_rest(tr_en(
                            en,
                            "Ad çözülemediği için denenmedi.",
                            "Skipped because the name could not be resolved.",
                        ));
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
                tr_en(
                    en,
                    "Bağlantı proxy üzerinden kuruluyor; sunucu yanıtında sınanır.",
                    "Connection goes through the proxy; tested at the server response step.",
                ),
                None,
            );
        } else if cfg.interface.is_some() {
            run.end(
                3,
                StepState::Skip,
                tr_en(
                    en,
                    "Bağdaştırıcıya bağlı bağlantı sunucu yanıtında sınanır.",
                    "Interface-bound connection is tested at the server response step.",
                ),
                None,
            );
        } else if let Some(ip) = ips.first().copied() {
            match tokio::time::timeout(SHORT, tokio::net::TcpStream::connect((ip, port))).await {
                Ok(Ok(_)) => run.end(
                    3,
                    StepState::Ok,
                    if en {
                        format!("{ip}:{port} accepted the connection.")
                    } else {
                        format!("{ip}:{port} bağlantıyı kabul etti.")
                    },
                    None,
                ),
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    run.end(
                        3,
                        StepState::Fail,
                        if en {
                            format!("Server refused the connection (port {port}). The site may be down.")
                        } else {
                            format!("Sunucu bağlantıyı reddediyor (bağlantı noktası {port}). Site kapalı olabilir.")
                        },
                        fix(Fix::Retry, en),
                    );
                    run.skip_rest(tr_en(
                        en,
                        "Sunucuya bağlanılamadığı için denenmedi.",
                        "Skipped because the server could not be reached.",
                    ));
                    return;
                }
                Ok(Err(e)) => {
                    run.end(
                        3,
                        StepState::Fail,
                        if en {
                            format!("Could not reach the server: {e}.")
                        } else {
                            format!("Sunucuya ulaşılamadı: {e}.")
                        },
                        fix(Fix::NetworkSettings, en),
                    );
                    run.skip_rest(tr_en(
                        en,
                        "Sunucuya bağlanılamadığı için denenmedi.",
                        "Skipped because the server could not be reached.",
                    ));
                    return;
                }
                Err(_) => {
                    run.end(
                        3,
                        StepState::Fail,
                        if en {
                            format!("Server did not respond within {} s. A firewall, ISP or antivirus may be blocking the connection; try a VPN or proxy.", SHORT.as_secs())
                        } else {
                            format!("Sunucu {} sn içinde yanıt vermedi. Bir güvenlik duvarı, internet sağlayıcısı ya da antivirüs bağlantıyı engelliyor olabilir; VPN veya proxy ile deneyin.", SHORT.as_secs())
                        },
                        fix(Fix::NetworkSettings, en),
                    );
                    run.skip_rest(tr_en(
                        en,
                        "Sunucuya bağlanılamadığı için denenmedi.",
                        "Skipped because the server could not be reached.",
                    ));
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
                run.end(
                    4,
                    StepState::Fail,
                    e.to_string(),
                    fix(Fix::NetworkSettings, en),
                );
                run.skip_rest(tr_en(en, "Ağ ayarı geçersiz.", "Invalid network settings."));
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
                    tr_en(
                        en,
                        "Sunucu 20 sn içinde yanıt vermedi.",
                        "Server did not respond within 20 s.",
                    ),
                    fix(Fix::Retry, en),
                );
                run.skip_rest(tr_en(
                    en,
                    "Yanıt gelmediği için denenmedi.",
                    "Skipped because no response arrived.",
                ));
                return;
            }
            Ok(Err(e)) => {
                let code = crate::download::error_code(&e);
                let text = crate::download::explain(&e);
                if !https && !opts.allow_insecure_http {
                    let x = explain::explain_in(Code::Insecure, en);
                    run.end(4, StepState::Fail, x.why, fix(Fix::NewLink, en));
                } else if let Some(name) = found_inspector {
                    run.end(
                        4,
                        StepState::Fail,
                        if en {
                            format!("Certificate could not be verified: {name} is intercepting the connection with its own certificate and the system does not trust it.")
                        } else {
                            format!("Sertifika doğrulanamadı: bağlantıyı {name} kendi sertifikasıyla açıyor ve sistem bu sertifikaya güvenmiyor.")
                        },
                        fix(Fix::Certificate, en),
                    );
                    run.start(5);
                    run.end(
                        5,
                        StepState::Fail,
                        if en {
                            format!("{name} is inspecting HTTPS traffic. Exclude this site or Akış from HTTPS scanning in its settings.")
                        } else {
                            format!("{name} HTTPS trafiğini inceliyor. Bu yazılımın ayarlarında bu siteyi ya da Akış'ı HTTPS taramasından çıkarın.")
                        },
                        None,
                    );
                } else {
                    let f = match code {
                        Code::CertTime => fix(Fix::Clock, en),
                        Code::Cert => fix(Fix::Certificate, en),
                        Code::Proxy | Code::ProxyAuth | Code::Interface | Code::Dns => {
                            fix(Fix::NetworkSettings, en)
                        }
                        _ => fix(Fix::Retry, en),
                    };
                    let hint = if code == Code::ConnReset && https {
                        tr_en(
                            en,
                            " Bağlantı güvenli el sıkışması sırasında kesildiyse internet sağlayıcısı ya da bir güvenlik yazılımı siteyi engelliyor olabilir.",
                            " If the connection dropped during the TLS handshake, your ISP or security software may be blocking the site.",
                        )
                    } else {
                        ""
                    };
                    // Ham kütüphane metni ("invalid peer certificate: …") yerine
                    // bilinen kodlarda sade açıklama; bilinmeyende eldeki metin.
                    let text = match code {
                        Code::Cert => tr_en(
                            en,
                            "Sunucunun sertifikası doğrulanamadı: sistem bu sertifikayı verene güvenmiyor. Kendi sunucunuzsa ya da kurum ağındaysanız sertifikaya bakıp yalnızca bu site için güvenebilirsiniz.",
                            "The server's certificate could not be verified: the system does not trust its issuer. If this is your own server or a corporate network, you can inspect and trust it for this site only.",
                        )
                        .to_string(),
                        Code::Network | Code::Unknown => text,
                        c => explain::explain_in(c, en).why.to_string(),
                    };
                    run.end(4, StepState::Fail, format!("{text}{hint}"), f);
                    if code == Code::CertTime {
                        run.start(6);
                        let now = httpdate::fmt_http_date(SystemTime::now());
                        run.end(
                            6,
                            StepState::Warn,
                            if en {
                                format!("Certificate date does not match; computer clock: {now}. Fix the clock if it is wrong.")
                            } else {
                                format!("Sertifikanın tarihi tutmuyor; bilgisayarın saati: {now}. Saat yanlışsa düzeltin.")
                            },
                            fix(Fix::Clock, en),
                        );
                    }
                }
                run.skip_rest(tr_en(
                    en,
                    "Güvenli bağlantı kurulamadığı için denenmedi.",
                    "Skipped because a secure connection could not be established.",
                ));
                return;
            }
            Ok(Ok(r)) => r,
        };
        if https {
            let proto = match resp.version() {
                reqwest::Version::HTTP_2 => "HTTP/2",
                reqwest::Version::HTTP_3 => "HTTP/3",
                _ => "HTTP/1.1",
            };
            let detail = if opts.trusted_certs.is_empty() {
                if en {
                    format!("Encrypted over {proto}; certificate is valid.")
                } else {
                    format!("{proto} ile şifreli; sertifika geçerli.")
                }
            } else {
                tr_en(
                    en,
                    "Şifreli; sertifika geçerli ya da bu site için onayladığınız sertifika.",
                    "Encrypted; certificate is valid or trusted by you for this site.",
                )
                .into()
            };
            run.end(4, StepState::Ok, detail, None);
            run.start(5);
            match found_inspector {
                Some(name) => run.end(
                    5,
                    StepState::Warn,
                    if en {
                        format!("{name} is inspecting this connection with its own certificate. Downloads work, but if they slow down or drop, exclude this site from HTTPS scanning.")
                    } else {
                        format!("Bağlantıyı {name} kendi sertifikasıyla açıp inceliyor. İndirme çalışır, ama yavaşlarsa ya da kesilirse bu yazılımda siteyi HTTPS taramasından çıkarın.")
                    },
                    None,
                ),
                None => run.end(
                    5,
                    StepState::Ok,
                    tr_en(
                        en,
                        "Araya giren bir HTTPS incelemesi görünmüyor.",
                        "No HTTPS inspection detected.",
                    ),
                    None,
                ),
            }
        } else {
            run.end(
                4,
                StepState::Warn,
                tr_en(
                    en,
                    "Bağlantı şifresiz (http://); araya giren biri dosyayı değiştirebilir.",
                    "Connection is unencrypted (http://); someone on the network could alter the file.",
                ),
                None,
            );
            run.start(5);
            run.end(
                5,
                StepState::Skip,
                tr_en(
                    en,
                    "Şifresiz bağlantıda sertifika yok.",
                    "Unencrypted connections have no certificate.",
                ),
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
            None => run.end(
                6,
                StepState::Skip,
                tr_en(
                    en,
                    "Sunucu saatini bildirmedi.",
                    "Server did not report its clock.",
                ),
                None,
            ),
            Some(server) => {
                let now = SystemTime::now();
                let (skew, ahead) = match now.duration_since(server) {
                    Ok(d) => (d, true),
                    Err(e) => (e.duration(), false),
                };
                let secs = skew.as_secs();
                let text = if secs >= 3600 {
                    if en {
                        format!("{} h {} min", secs / 3600, secs % 3600 / 60)
                    } else {
                        format!("{} sa {} dk", secs / 3600, secs % 3600 / 60)
                    }
                } else if secs >= 60 {
                    if en {
                        format!("{} min", secs / 60)
                    } else {
                        format!("{} dk", secs / 60)
                    }
                } else if en {
                    format!("{secs} s")
                } else {
                    format!("{secs} sn")
                };
                let way = match (ahead, en) {
                    (true, false) => "ileri",
                    (false, false) => "geri",
                    (true, true) => "ahead of",
                    (false, true) => "behind",
                };
                if secs > 300 {
                    run.end(
                        6,
                        StepState::Fail,
                        if en {
                            format!("Computer clock is {text} {way} the server. This causes certificate and link-expiry errors; set the clock automatically.")
                        } else {
                            format!("Bilgisayarın saati sunucuya göre {text} {way}. Sertifika ve bağlantı süresi hatalarına yol açar; saati otomatik ayarlayın.")
                        },
                        fix(Fix::Clock, en),
                    );
                } else if secs > 90 {
                    run.end(
                        6,
                        StepState::Warn,
                        if en {
                            format!("Clock is {text} {way} the server; acceptable for now.")
                        } else {
                            format!("Saat sunucuya göre {text} {way}; şimdilik sorun değil.")
                        },
                        fix(Fix::Clock, en),
                    );
                } else {
                    run.end(
                        6,
                        StepState::Ok,
                        tr_en(en, "Saat doğru.", "Clock is accurate."),
                        None,
                    );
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
                run.end(
                    7,
                    StepState::Warn,
                    tr_en(
                        en,
                        "Sunucu yanıt veriyor ama dosya yerine bir web sayfası gönderiyor (giriş ya da bekleme sayfası olabilir). Sayfadan indirme bağlantısını yeniden alın.",
                        "Server responded, but sent a web page instead of a file (it may be a sign-in or waiting page). Copy the download link again from the page.",
                    ),
                    fix(Fix::NewLink, en),
                );
            } else {
                let size = crate::download::total_from_headers(resp.headers())
                    .or(resp.content_length().filter(|_| status == 200));
                let size = size
                    .map(|n| format!(", {}", human_size(n, en)))
                    .unwrap_or_default();
                run.end(
                    7,
                    StepState::Ok,
                    if en {
                        format!(
                            "File is ready (HTTP {status}{size}). No issue found with this link."
                        )
                    } else {
                        format!("Dosya hazır (HTTP {status}{size}). Bağlantıda sorun görünmüyor.")
                    },
                    None,
                );
            }
        } else {
            let code = Code::from_status(status);
            let x = explain::explain_in(code, en);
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
                first.and_then(|k| fix(k, en)),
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

    #[test]
    fn formats_sizes_and_dns_names_in_both_languages() {
        assert_eq!(human_size(5_000, false), "5,0 KB");
        assert_eq!(human_size(5_000, true), "5.0 KB");
        assert_eq!(human_size(42, false), "42 bayt");
        assert_eq!(human_size(42, true), "42 bytes");
        assert_eq!(dns_name(&Dns::System, false), "sistem DNS'i");
        assert_eq!(dns_name(&Dns::System, true), "system DNS");
    }
}
