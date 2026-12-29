//! Sunucu başına HTTP/1.1, HTTP/2 ve HTTP/3 (`Alt-Svc` RFC 7838) protokol öğrenme ve
//! zarif geri düşme önbelleği (§13 #1).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{Manager, ManagerError, now_ms};

pub(crate) const HOST_PROTOCOLS_KEY: &str = "host_protocols";
/// HTTP/3 hatasından sonra bu süre HTTP/2'de kalınır; sonra yeniden denenir (geçici UDP
/// engeli sunucuyu kalıcı olarak HTTP/3'ten düşürmesin).
const H3_RETRY_AFTER_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HttpProtocol {
    Http1,
    Http2,
    Http3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AltSvcEntry {
    pub alpn: String,
    pub host: Option<String>,
    pub port: u16,
    pub max_age_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProtocolProfile {
    pub host: String,
    pub negotiated: HttpProtocol,
    pub preferred: HttpProtocol,
    pub alt_svc: Vec<AltSvcEntry>,
    pub h3_failures: u32,
    pub updated_at: i64,
    /// Son HTTP/3 hatasının zamanı (ms).
    #[serde(default)]
    pub h3_failed_at: Option<i64>,
}

impl HostProtocolProfile {
    /// Bu adrese HTTP/3 ile gidilebilir mi (#1): sunucu aynı ad ve portta `h3` bildirdi, bildirimin
    /// süresi (`ma`) dolmadı ve son 24 saatte HTTP/3 hatası olmadı. Başka ad ya da porta işaret
    /// eden `Alt-Svc` kullanılmaz (istek başka bir yere gitmesin).
    pub fn http3_for(&self, url: &Url, now: i64) -> bool {
        if self.preferred != HttpProtocol::Http3 || url.scheme() != "https" {
            return false;
        }
        if self
            .h3_failed_at
            .is_some_and(|t| now.saturating_sub(t) < H3_RETRY_AFTER_MS)
        {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let port = url.port_or_known_default().unwrap_or(443);
        self.alt_svc.iter().any(|e| {
            e.alpn == "h3"
                && e.port == port
                && e.host
                    .as_deref()
                    .is_none_or(|h| h.eq_ignore_ascii_case(host))
                && self
                    .updated_at
                    .saturating_add((e.max_age_secs as i64).saturating_mul(1000))
                    >= now
        })
    }
}

/// RFC 7838 `Alt-Svc` başlığını ayrıştırır (ör. `h3=":443"; ma=86400, h2="alt.ornek:8443"; ma=3600`).
pub fn parse_alt_svc(header: &str) -> Vec<AltSvcEntry> {
    let trimmed = header.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("clear") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for entry in trimmed.split(',') {
        let mut parts = entry.trim().split(';');
        let Some(first) = parts.next() else { continue };
        let Some((alpn_raw, authority_raw)) = first.trim().split_once('=') else {
            continue;
        };
        let alpn = alpn_raw.trim().to_ascii_lowercase();
        if alpn.is_empty() {
            continue;
        }
        let authority = authority_raw.trim().trim_matches('"');
        let Some((h_part, p_part)) = authority.rsplit_once(':') else {
            continue;
        };
        let Ok(port) = p_part.parse::<u16>() else {
            continue;
        };
        let host = (!h_part.is_empty()).then(|| h_part.to_string());
        let mut max_age_secs = 86_400u64; // RFC 7838 varsayılanı: 24 saat
        for param in parts {
            if let Some((pk, pv)) = param.trim().split_once('=')
                && pk.trim().eq_ignore_ascii_case("ma")
                && let Ok(ma) = pv.trim().parse::<u64>()
            {
                max_age_secs = ma;
            }
        }
        out.push(AltSvcEntry {
            alpn,
            host,
            port,
            max_age_secs,
        });
    }
    out
}

fn advertised_best_protocol(entries: &[AltSvcEntry], fallback: HttpProtocol) -> HttpProtocol {
    if entries
        .iter()
        .any(|e| e.alpn == "h3" || e.alpn.starts_with("h3-"))
    {
        HttpProtocol::Http3
    } else if entries.iter().any(|e| e.alpn == "h2") {
        HttpProtocol::Http2
    } else {
        fallback
    }
}

impl Manager {
    /// Bu adres için indirme HTTP/3 ile denensin mi (#1; bkz. [`HostProtocolProfile::http3_for`]).
    pub fn http3_for(&self, url: &Url) -> bool {
        url.host_str()
            .and_then(|h| self.host_protocols().remove(&h.to_ascii_lowercase()))
            .is_some_and(|p| p.http3_for(url, now_ms()))
    }

    /// Öğrenilmiş tüm sunucu protokol profillerini döner.
    pub fn host_protocols(&self) -> HashMap<String, HostProtocolProfile> {
        self.store
            .setting::<HashMap<String, HostProtocolProfile>>(HOST_PROTOCOLS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Sunucu için anlaşılan HTTP sürümünü ve (varsa) `Alt-Svc` başlığını kaydeder.
    pub fn record_host_protocol(
        &self,
        host: &str,
        negotiated: HttpProtocol,
        alt_svc_header: Option<&str>,
    ) -> Result<HostProtocolProfile, ManagerError> {
        let prof = self.negotiated_profile(host, negotiated, alt_svc_header);
        let mut map = self.host_protocols();
        map.insert(prof.host.clone(), prof.clone());
        self.store.set_setting(HOST_PROTOCOLS_KEY, &map)?;
        Ok(prof)
    }

    pub(super) fn negotiated_profile(
        &self,
        host: &str,
        negotiated: HttpProtocol,
        alt_svc_header: Option<&str>,
    ) -> HostProtocolProfile {
        let key = host.trim().to_ascii_lowercase();
        let map = self.host_protocols();
        let prev = map.get(&key);
        let mut failures = prev.map(|p| p.h3_failures).unwrap_or(0);
        let mut failed_at = prev.and_then(|p| p.h3_failed_at);
        let mut alt_svc = alt_svc_header.map(parse_alt_svc).unwrap_or_default();
        if negotiated == HttpProtocol::Http3 {
            // HTTP/3 çalıştı: eski hatalar silinir. Sunucu HTTP/3 yanıtında `Alt-Svc`'yi
            // yinelemiyorsa öğrenilen bildirim korunur.
            failures = 0;
            failed_at = None;
            if alt_svc.is_empty()
                && let Some(p) = prev
            {
                alt_svc = p.alt_svc.clone();
            }
        }
        let now = now_ms();
        let mut preferred = advertised_best_protocol(&alt_svc, negotiated);
        let recent_failure = failed_at.is_none_or(|t| now.saturating_sub(t) < H3_RETRY_AFTER_MS);
        if preferred == HttpProtocol::Http3 && failures > 0 && recent_failure {
            preferred = HttpProtocol::Http2;
        }
        let prof = HostProtocolProfile {
            host: key.clone(),
            negotiated,
            preferred,
            alt_svc,
            h3_failures: failures,
            updated_at: now,
            h3_failed_at: failed_at,
        };
        prof
    }

    /// HTTP/3 (QUIC) bağlantısı başarısız olduğunda sunucuyu zarifçe HTTP/2'ye düşürür.
    pub fn record_h3_failure(
        &self,
        host: &str,
    ) -> Result<Option<HostProtocolProfile>, ManagerError> {
        let key = host.trim().to_ascii_lowercase();
        let mut map = self.host_protocols();
        let Some(prof) = map.get_mut(&key) else {
            return Ok(None);
        };
        prof.h3_failures = prof.h3_failures.saturating_add(1);
        prof.h3_failed_at = Some(now_ms());
        if prof.preferred == HttpProtocol::Http3 {
            prof.preferred = match prof.negotiated {
                HttpProtocol::Http2 => HttpProtocol::Http2,
                _ => HttpProtocol::Http1,
            };
        }
        prof.updated_at = now_ms();
        let out = prof.clone();
        self.store.set_setting(HOST_PROTOCOLS_KEY, &map)?;
        Ok(Some(out))
    }

    /// §13 #1: Sunucuya `HEAD` isteği göndererek anlaşılan HTTP sürümünü (h1/h2) ve `Alt-Svc`
    /// başlıklarını öğrenir ve önbelleğe kaydeder.
    pub async fn probe_host_protocol(
        &self,
        url: &str,
    ) -> Result<HostProtocolProfile, ManagerError> {
        let parsed =
            Url::parse(url).map_err(|e| ManagerError::Refused(format!("Geçersiz adres: {e}")))?;
        let host = parsed
            .host_str()
            .ok_or_else(|| ManagerError::Refused("Adreste sunucu adı yok.".into()))?
            .to_string();
        // İndirmeyle aynı ağ ayarları: site proxy'si ve kullanıcının bu site için onayladığı
        // sertifikalar. Yoksa güvenilen yerel sunucuda yoklama sertifika hatasıyla düşer.
        let opts = self.options_for(
            parsed.as_str(),
            self.default_dir(),
            &crate::DownloadSettings::default(),
        );
        let client = opts
            .network
            .client_with(parsed.scheme() == "http", &opts.trusted_certs, None)
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let resp = client
            .head(url)
            .send()
            .await
            .map_err(|e| ManagerError::Refused(format!("Protokol yoklaması başarısız: {e}")))?;
        let negotiated = match resp.version() {
            reqwest::Version::HTTP_3 => HttpProtocol::Http3,
            reqwest::Version::HTTP_2 => HttpProtocol::Http2,
            _ => HttpProtocol::Http1,
        };
        let alt_hdr = resp.headers().get("alt-svc").and_then(|v| v.to_str().ok());
        self.record_host_protocol(&host, negotiated, alt_hdr)
    }
}
