//! Site kuralları (MDM C08 + C06 istisnaları) ve indirme başına bağlantı ayarları (C09).
//!
//! Öncelik, her ayar için ayrı ayrı: indirmenin kendi ayarı → adı tutan ilk site kuralı (o ayarı
//! veriyorsa) → genel ayarlar. Sunucunun kendiliğinden öğrenilen bağlantı sınırı yalnızca
//! kullanıcı bir sayı vermediyse uygulanır.

use serde::{Deserialize, Serialize};

/// Bir kuralın veya indirmenin proxy seçimi. Yoksa genel ağ ayarı geçerlidir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum RuleProxy {
    /// Genel ayar ne derse desin proxy'siz, doğrudan siteye.
    Direct,
    /// Bu proxy: `http://`, `https://`, `socks4(a)://`, `socks5(h)://`; şemasızsa `http://`.
    Manual { url: String },
}

impl RuleProxy {
    pub fn to_proxy(&self) -> crate::net::Proxy {
        match self {
            RuleProxy::Direct => crate::net::Proxy::None,
            RuleProxy::Manual { url } => crate::net::Proxy::Manual {
                url: if url.contains("://") {
                    url.trim().to_string()
                } else {
                    format!("http://{}", url.trim())
                },
            },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRule {
    /// `example.com`, `*.example.com` (alt alan adları), `files*.example.net`;
    /// başta şema (`https://example.com`) kuralı o şemayla sınırlar.
    pub site: String,
    #[serde(default)]
    pub user_agent: Option<String>,
    /// `Ad: değer` çiftleri; indirmenin aynı adlı başlığının yerine geçer.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// Bu sitenin bağlantı sayısı (MDM'deki "istisna").
    #[serde(default)]
    pub connections: Option<usize>,
    #[serde(default)]
    pub proxy: Option<RuleProxy>,
    /// Kullanıcının onayladığı sertifika parmak izleri (uç sertifikanın DER'inin SHA-256'sı,
    /// küçük harf onaltılık). Yalnızca bu sertifikalar ek olarak kabul edilir; diğerleri her
    /// zamanki gibi doğrulanır.
    #[serde(default)]
    pub trusted_certs: Vec<String>,
    /// Genel ayar kapalıyken bu sitede şifresiz HTTP'ye izin (hata kartındaki "Bu siteye izin
    /// ver"). Yalnızca bu sitenin adresleri ve onlardan başlayan indirmeler.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_http: bool,
}

/// Bir indirmenin kendi bağlantı ayarları (duraklatılmışken değiştirilebilir).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadSettings {
    /// İndirmenin kendi bağlantı sayısı; yoksa site kuralı, o da yoksa genel ayar.
    #[serde(default)]
    pub connections: Option<usize>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub proxy: Option<RuleProxy>,
    /// Aynı dosyanın başka adresleri. Bunlara indirmenin başlıkları ve çerezleri gitmez.
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// Baştan sona sırayla indir (indirilirken önizleme, B07).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sequential: bool,
    /// FTP'de pasif kip kapalı: veri bağlantısını sunucu açar (A14). Proxy ile çalışmaz.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ftp_active: bool,
    /// Gizli pencereden geldi (B16): listede kalır, çerezleri diske yazılmaz, satırda simge görünür.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Dosya değil video sayfası: yt-dlp ile bu seçimlerle iner (`manager::video_run`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<crate::manager::video_run::VideoSpec>,
    /// Dosya değil resim galerisi: klasöre 4'erli iner (`manager::gallery_run`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery: Option<crate::manager::gallery_run::GallerySpec>,
}

impl DownloadSettings {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Çerez başlıklarını (`Cookie`, `Set-Cookie`) ayardan söküp döndürür (B16).
    pub fn strip_cookies(&mut self) -> Vec<(String, String)> {
        let mut stripped = Vec::new();
        self.headers.retain(|(k, v)| {
            if is_cookie_header(k) {
                stripped.push((k.clone(), v.clone()));
                false
            } else {
                true
            }
        });
        stripped
    }
}

/// Çerez taşıyan HTTP başlığı mı (`Cookie` / `Set-Cookie`).
pub fn is_cookie_header(name: &str) -> bool {
    let k = name.trim();
    k.eq_ignore_ascii_case("cookie") || k.eq_ignore_ascii_case("set-cookie")
}

/// Bir adres için birleşmiş sonuç.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effective {
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Kullanıcının verdiği sayı (indirmenin kendisi veya kural). `None`: genel ayar ve
    /// sunucudan öğrenilen sınır.
    pub connections: Option<usize>,
    pub proxy: Option<RuleProxy>,
    pub trusted_certs: Vec<String>,
    /// Eşleşen bir kural şifresiz HTTP'ye izin veriyor.
    pub allow_http: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RuleError {
    #[error("site adı boş")]
    EmptySite,
    #[error("site adı geçersiz: {0}")]
    BadSite(String),
    #[error("başlık geçersiz: {0}")]
    BadHeader(String),
    #[error("bağlantı sayısı 1 ile {max} arasında olmalı", max = crate::download::MAX_CONNECTIONS_UNLOCKED)]
    BadConnections,
    #[error("proxy adresi geçersiz: {0}")]
    BadProxy(String),
    #[error("parmak izi 64 onaltılık karakter olmalı: {0}")]
    BadFingerprint(String),
    #[error("ayna adresi geçersiz: {0}")]
    BadMirror(String),
}

fn check_headers(h: &[(String, String)]) -> Result<(), RuleError> {
    for (k, v) in h {
        if reqwest::header::HeaderName::from_bytes(k.trim().as_bytes()).is_err()
            || reqwest::header::HeaderValue::from_str(v.trim()).is_err()
        {
            return Err(RuleError::BadHeader(format!("{k}: {v}")));
        }
    }
    Ok(())
}

fn check_proxy(p: &Option<RuleProxy>) -> Result<(), RuleError> {
    if let Some(rp) = p
        && let crate::net::Proxy::Manual { url } = rp.to_proxy()
    {
        let cfg = crate::net::NetworkConfig {
            proxy: crate::net::Proxy::Manual { url: url.clone() },
            ..Default::default()
        };
        cfg.validate().map_err(|_| RuleError::BadProxy(url))?;
    }
    Ok(())
}

impl SiteRule {
    pub fn validate(&self) -> Result<(), RuleError> {
        let site = self.site.trim();
        if site.is_empty() {
            return Err(RuleError::EmptySite);
        }
        let host = site.split_once("://").map_or(site, |(_, h)| h);
        if host.is_empty() || host.contains(['/', ' ', '?', '#']) {
            return Err(RuleError::BadSite(site.into()));
        }
        check_headers(&self.headers)?;
        if self
            .connections
            .is_some_and(|c| c == 0 || c > crate::download::MAX_CONNECTIONS_UNLOCKED)
        {
            return Err(RuleError::BadConnections);
        }
        check_proxy(&self.proxy)?;
        for fp in &self.trusted_certs {
            if normalize_fingerprint(fp).is_none() {
                return Err(RuleError::BadFingerprint(fp.clone()));
            }
        }
        Ok(())
    }

    /// Kural bu adresi kapsıyor mu?
    pub fn matches(&self, url: &url::Url) -> bool {
        site_matches(&self.site, url)
    }
}

/// Site kalıbı (`ornek.com`, `*.ornek.com`, `https://files*.ornek.net:8443`) adresi kapsıyor mu?
/// Site kuralları ve kategoriler ortak kullanır.
pub fn site_matches(pattern: &str, url: &url::Url) -> bool {
    let site = pattern.trim().to_ascii_lowercase();
    let (scheme, pattern) = match site.split_once("://") {
        Some((s, h)) => (Some(s.to_string()), h.to_string()),
        None => (None, site),
    };
    if scheme.is_some_and(|s| s != url.scheme()) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    // Kalıpta port varsa o da eşleşmeli.
    let (pattern, port) = match pattern.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_string(), p.parse::<u16>().ok())
        }
        _ => (pattern, None),
    };
    if port.is_some() && port != url.port_or_known_default() {
        return false;
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    glob(pattern.trim_end_matches('.').as_bytes(), host.as_bytes())
}

impl DownloadSettings {
    pub fn validate(&self) -> Result<(), RuleError> {
        if self
            .connections
            .is_some_and(|c| c == 0 || c > crate::download::MAX_CONNECTIONS_UNLOCKED)
        {
            return Err(RuleError::BadConnections);
        }
        check_headers(&self.headers)?;
        check_proxy(&self.proxy)?;
        for m in &self.mirrors {
            match url::Url::parse(m.trim()) {
                Ok(u) if matches!(u.scheme(), "https" | "http") && u.host_str().is_some() => {}
                _ => return Err(RuleError::BadMirror(m.clone())),
            }
        }
        Ok(())
    }
}

/// `*` her metni (boş dahil) tutar; büyük/küçük harf duyarsız (çağıran küçültür).
fn glob(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if pi < p.len() && p[pi] == s[si] {
            pi += 1;
            si += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// `AB:CD:...` veya boşluklu yazımı 64 karakterlik küçük harf onaltılığa çevirir.
pub fn normalize_fingerprint(fp: &str) -> Option<String> {
    let hex: String = fp
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-'))
        .collect::<String>()
        .to_ascii_lowercase();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(hex)
}

fn merge_headers(base: &mut Vec<(String, String)>, over: &[(String, String)]) {
    for (k, v) in over {
        base.retain(|(b, _)| !b.eq_ignore_ascii_case(k.trim()));
        base.push((k.trim().to_string(), v.trim().to_string()));
    }
}

/// Kurallar listesi; sıra önemlidir (dar kural genişin üstünde).
pub fn resolve(rules: &[SiteRule], url: &url::Url, own: &DownloadSettings) -> Effective {
    let matching: Vec<&SiteRule> = rules.iter().filter(|r| r.matches(url)).collect();
    let first = |f: &dyn Fn(&SiteRule) -> bool| matching.iter().find(|r| f(r)).copied();

    let mut headers = Vec::new();
    // Kurallar sondan başa birleştirilir: aynı adlı başlıkta listedeki ilk kural kazanır.
    for r in matching.iter().rev() {
        merge_headers(&mut headers, &r.headers);
    }
    merge_headers(&mut headers, &own.headers);

    let mut trusted: Vec<String> = matching
        .iter()
        .flat_map(|r| {
            r.trusted_certs
                .iter()
                .filter_map(|f| normalize_fingerprint(f))
        })
        .collect();
    trusted.dedup();

    Effective {
        user_agent: own
            .user_agent
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                first(&|r| r.user_agent.as_ref().is_some_and(|s| !s.trim().is_empty()))
                    .and_then(|r| r.user_agent.clone())
            }),
        headers,
        connections: own
            .connections
            .or_else(|| first(&|r| r.connections.is_some()).and_then(|r| r.connections)),
        proxy: own
            .proxy
            .clone()
            .or_else(|| first(&|r| r.proxy.is_some()).and_then(|r| r.proxy.clone())),
        trusted_certs: trusted,
        allow_http: matching.iter().any(|r| r.allow_http),
    }
}

/// `Ad: değer` satırlarını çifte çevirir (arayüz ve CLI için).
pub fn parse_header_line(line: &str) -> Option<(String, String)> {
    let (k, v) = line.split_once(':')?;
    let k = k.trim();
    (!k.is_empty()).then(|| (k.to_string(), v.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    fn rule(site: &str) -> SiteRule {
        SiteRule {
            site: site.into(),
            ..Default::default()
        }
    }

    #[test]
    fn wildcards_follow_mdm_rules() {
        assert!(rule("example.com").matches(&u("https://example.com/a")));
        assert!(rule("EXAMPLE.com").matches(&u("https://Example.COM./a")));
        assert!(!rule("example.com").matches(&u("https://dl.example.com/a")));
        assert!(rule("*.example.com").matches(&u("https://dl.example.com/a")));
        assert!(rule("*.example.com").matches(&u("https://a.b.example.com/a")));
        assert!(!rule("*.example.com").matches(&u("https://example.com/a")));
        assert!(rule("files*.example.net").matches(&u("https://files2.example.net/x")));
        assert!(!rule("files*.example.net").matches(&u("https://cdn.example.net/x")));
        assert!(rule("https://example.com").matches(&u("https://example.com/")));
        assert!(!rule("https://example.com").matches(&u("http://example.com/")));
        assert!(rule("127.0.0.1:8080").matches(&u("http://127.0.0.1:8080/x")));
        assert!(!rule("127.0.0.1:8080").matches(&u("http://127.0.0.1:9090/x")));
        assert!(rule("*").matches(&u("https://anything.test/")));
    }

    #[test]
    fn first_rule_wins_per_setting_and_own_settings_come_first() {
        let rules = vec![
            SiteRule {
                site: "dl.example.com".into(),
                connections: Some(2),
                headers: vec![("Accept-Language".into(), "de".into())],
                ..Default::default()
            },
            SiteRule {
                site: "*.example.com".into(),
                user_agent: Some("Kural/1".into()),
                connections: Some(16),
                headers: vec![
                    ("Accept-Language".into(), "en".into()),
                    ("X-Key".into(), "1".into()),
                ],
                proxy: Some(RuleProxy::Direct),
                ..Default::default()
            },
        ];
        let e = resolve(&rules, &u("https://dl.example.com/f"), &Default::default());
        assert_eq!(e.connections, Some(2));
        assert_eq!(e.user_agent.as_deref(), Some("Kural/1"));
        assert_eq!(e.proxy, Some(RuleProxy::Direct));
        let lang: Vec<_> = e
            .headers
            .iter()
            .filter(|(k, _)| k == "Accept-Language")
            .collect();
        assert_eq!(lang, [&("Accept-Language".to_string(), "de".to_string())]);
        assert!(e.headers.iter().any(|(k, v)| k == "X-Key" && v == "1"));

        let own = DownloadSettings {
            user_agent: Some("Kendi/2".into()),
            headers: vec![("x-key".into(), "2".into())],
            proxy: Some(RuleProxy::Manual {
                url: "127.0.0.1:3128".into(),
            }),
            ..Default::default()
        };
        let e = resolve(&rules, &u("https://dl.example.com/f"), &own);
        assert_eq!(e.user_agent.as_deref(), Some("Kendi/2"));
        assert_eq!(
            e.headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("x-key"))
                .count(),
            1
        );
        assert!(e.headers.contains(&("x-key".into(), "2".into())));
        assert_eq!(
            e.proxy.unwrap().to_proxy(),
            crate::net::Proxy::Manual {
                url: "http://127.0.0.1:3128".into()
            }
        );
        assert_eq!(
            resolve(&rules, &u("https://other.org/"), &Default::default()),
            Effective::default()
        );
    }

    #[test]
    fn validation_catches_mistakes() {
        assert_eq!(rule(" ").validate(), Err(RuleError::EmptySite));
        assert!(rule("example.com/yol").validate().is_err());
        let mut r = rule("example.com");
        r.connections = Some(0);
        assert_eq!(r.validate(), Err(RuleError::BadConnections));
        r.connections = Some(4);
        r.headers = vec![("Bad Name".into(), "x".into())];
        assert!(matches!(r.validate(), Err(RuleError::BadHeader(_))));
        r.headers.clear();
        r.trusted_certs = vec!["abc".into()];
        assert!(matches!(r.validate(), Err(RuleError::BadFingerprint(_))));
        r.trusted_certs = vec!["AB:".repeat(31) + "AB"];
        assert!(r.validate().is_ok());
        let s = DownloadSettings {
            mirrors: vec!["ftp://x/y".into()],
            ..Default::default()
        };
        assert!(matches!(s.validate(), Err(RuleError::BadMirror(_))));
    }

    #[test]
    fn header_lines_parse() {
        assert_eq!(
            parse_header_line("X-Api-Key:  abc:def "),
            Some(("X-Api-Key".into(), "abc:def".into()))
        );
        assert_eq!(parse_header_line("yok"), None);
        assert_eq!(parse_header_line(": değer"), None);
    }
}
