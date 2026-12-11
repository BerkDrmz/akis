//! Ayarları dışa / içe aktarma (P03): dosya ya da panodaki metin, aynı JSON.
//!
//! Sırlar dışarıda kalır: site girişleri ve parolaları (anahtar deposunda), proxy adresindeki
//! kullanıcı adı / parola, kimlik taşıyan başlıklar (Authorization, Cookie, token…). Onaylanan
//! sertifikalar dışa yazılmaz ve içe alınmaz: bir dosya sertifika güveni veremez. Genel kısayol
//! makineye özgü olduğundan taşınmaz. İçe aktarılan dosya, isteğe bağlı gizlilik ayarlarını
//! (pano izleme) açamaz; kullanıcı kendisi açar.

use serde::{Deserialize, Serialize};

use super::{Manager, ManagerError, Preferences};
use crate::categories::{self, Category};
use crate::net::{NetworkConfig, Proxy};
use crate::rules::{RuleProxy, SiteRule};

/// Dosya biçiminin sürümü.
pub const SETTINGS_FORMAT: u32 = 1;
/// İçe aktarılan metnin üst sınırı.
pub const MAX_SETTINGS_BYTES: usize = 1 << 20;

/// Ayar dosyası. Olmayan bölüm içe aktarmada değiştirilmez.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsFile {
    /// Biçim sürümü; dosyayı tanımak için de kullanılır.
    pub akis_settings: u32,
    /// Bilgi: dosyayı yazan sürüm.
    #[serde(default)]
    pub app: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<Preferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_rules: Option<Vec<SiteRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<Vec<Category>>,
    /// Görünüm tercihleri (O01: renk kipi, tema kimliği, yakınlaştırma, yazı tipi/boyutu, hareket).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<serde_json::Value>,
}

/// Dışa / içe aktarılanın özeti; arayüz onaydan önce gösterir.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SettingsSummary {
    pub preferences: bool,
    pub network: bool,
    pub site_rules: Option<usize>,
    pub categories: Option<usize>,
    #[serde(default)]
    pub appearance: bool,
    /// Dışarıda bırakılan ya da uygulanmayan şeyler, kullanıcıya gösterilecek Türkçe cümleler.
    pub notes: Vec<String>,
}

/// Kimlik taşıyabilecek başlık mı?
fn secret_header(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    matches!(n.as_str(), "cookie" | "set-cookie")
        || [
            "auth", "token", "secret", "password", "passwd", "session", "api-key", "apikey",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// Adresteki kullanıcı adı ve parolayı siler; silindiyse `true`.
fn strip_userinfo(raw: &mut String) -> bool {
    // Şemasız proxy (`kullanıcı:parola@sunucu:port`): URL olarak ayrıştırılınca şema sanılır.
    if !raw.contains("://") {
        return match raw.rsplit_once('@') {
            Some((_, rest)) => {
                *raw = rest.to_string();
                true
            }
            None => false,
        };
    }
    let Ok(mut u) = url::Url::parse(raw.trim()) else {
        // Ayrıştırılamasa da `şema://…@sunucu` biçimindeki kimlik bilgisi yazılmaz.
        if let Some((scheme, rest)) = raw.split_once("://")
            && let Some((_, host)) = rest.rsplit_once('@')
        {
            *raw = format!("{scheme}://{host}");
            return true;
        }
        return false;
    };
    if u.username().is_empty() && u.password().is_none() {
        return false;
    }
    let _ = u.set_username("");
    let _ = u.set_password(None);
    *raw = u.to_string();
    true
}

/// Gelen adres, yereldekinin kimlik bilgisi silinmiş hâliyse yerel adres (parolasıyla) kalır.
fn keep_credentials(incoming: &mut String, local: &str) {
    let mut bare = local.to_string();
    if strip_userinfo(&mut bare) && bare.trim() == incoming.trim() {
        *incoming = local.to_string();
    }
}

fn strip_rule_proxy(p: &mut Option<RuleProxy>) -> bool {
    match p {
        Some(RuleProxy::Manual { url }) => strip_userinfo(url),
        _ => false,
    }
}

fn parse(text: &str) -> Result<SettingsFile, ManagerError> {
    let bad = |why: &str| ManagerError::Refused(format!("Akış ayar dosyası okunamadı: {why}"));
    if text.len() > MAX_SETTINGS_BYTES {
        return Err(bad("1 MB'tan büyük"));
    }
    let v: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| bad("JSON değil"))?;
    let Some(format) = v.get("akis_settings").and_then(|f| f.as_u64()) else {
        return Err(bad("Akış ayarları içermiyor"));
    };
    if format == 0 || format > u64::from(SETTINGS_FORMAT) {
        return Err(bad(
            "daha yeni bir Akış sürümünde yazılmış; Akış'ı güncelleyin",
        ));
    }
    serde_json::from_value(v).map_err(|e| bad(&e.to_string()))
}

impl Manager {
    /// Ayarları dışa aktarılacak metin olarak verir (sırlar hariç).
    pub fn export_settings(&self) -> (String, SettingsSummary) {
        let mut notes = vec![
            "Site girişleri ve parolalar dışarıda kaldı.".to_string(),
            "Onaylanan sertifikalar dışarıda kaldı.".to_string(),
            "Pencereyi göster / gizle kısayolu dışarıda kaldı.".to_string(),
        ];

        let mut prefs = self.preferences();
        prefs.toggle_shortcut = None;

        let mut network = self.network().config().clone();
        let mut proxy_creds = 0;
        if let Proxy::Manual { url } = &mut network.proxy
            && strip_userinfo(url)
        {
            proxy_creds += 1;
        }

        let mut rules = self.site_rules();
        let mut headers = 0;
        for r in &mut rules {
            r.trusted_certs.clear();
            let before = r.headers.len();
            r.headers.retain(|(k, _)| !secret_header(k));
            headers += before - r.headers.len();
            if strip_rule_proxy(&mut r.proxy) {
                proxy_creds += 1;
            }
        }
        if headers > 0 {
            notes.push(format!(
                "Kimlik taşıyabilecek {headers} başlık (Authorization, Cookie, token…) dışarıda kaldı."
            ));
        }
        if proxy_creds > 0 {
            notes.push("Proxy kullanıcı adı ve parolası dışarıda kaldı.".to_string());
        }

        let categories = self.categories();
        let appearance = self.appearance_snapshot();
        let summary = SettingsSummary {
            preferences: true,
            network: true,
            site_rules: Some(rules.len()),
            categories: Some(categories.len()),
            appearance: appearance.is_some(),
            notes,
        };
        let file = SettingsFile {
            akis_settings: SETTINGS_FORMAT,
            app: format!("Akış {}", env!("CARGO_PKG_VERSION")),
            preferences: Some(prefs),
            network: Some(network),
            site_rules: Some(rules),
            categories: Some(categories),
            appearance,
        };
        let text = serde_json::to_string_pretty(&file).expect("ayarlar JSON'a çevrilebilir");
        (text, summary)
    }

    /// Çekirdek ayar deposunda saklanan görünüm anlık görüntüsü (O01, P03 ve #32 eşitleme için).
    pub fn appearance_snapshot(&self) -> Option<serde_json::Value> {
        self.store
            .setting::<serde_json::Value>("appearance_transfer")
            .ok()
            .flatten()
    }

    /// Masaüstü görünümünü (`gorunum.json`) çekirdek ayar deposuna yansıtır (sır içermez).
    pub fn set_appearance_snapshot(&self, value: serde_json::Value) -> Result<(), ManagerError> {
        if !value.is_object() {
            return Err(ManagerError::Refused(
                "Görünüm ayarı geçerli bir JSON nesnesi olmalıdır.".into(),
            ));
        }
        self.store.set_setting("appearance_transfer", &value)?;
        Ok(())
    }

    /// İçe aktarmadan önce: dosya geçerli mi, neyi değiştirecek?
    pub fn inspect_settings(&self, text: &str) -> Result<SettingsSummary, ManagerError> {
        self.prepare(text).map(|(_, s)| s)
    }

    /// Ayarları uygular. Önce hepsi denetlenir; geçersiz bir bölüm varsa hiçbiri değişmez.
    pub fn import_settings(&self, text: &str) -> Result<SettingsSummary, ManagerError> {
        let (file, summary) = self.prepare(text)?;
        if let Some(n) = file.network {
            self.set_network(n)?;
        }
        if let Some(r) = file.site_rules {
            self.set_site_rules(r)?;
        }
        if let Some(c) = file.categories {
            self.set_categories(c)?;
        }
        if let Some(p) = file.preferences {
            self.set_preferences(p)?;
        }
        if let Some(a) = file.appearance {
            self.set_appearance_snapshot(a)?;
        }
        Ok(summary)
    }

    /// Okur, denetler ve yerel olarak korunacakları yerleştirir.
    fn prepare(&self, text: &str) -> Result<(SettingsFile, SettingsSummary), ManagerError> {
        let mut file = parse(text)?;
        let mut notes = Vec::new();

        if let Some(p) = &mut file.preferences {
            let here = self.preferences();
            p.toggle_shortcut = here.toggle_shortcut;
            if p.watch_clipboard && !here.watch_clipboard {
                p.watch_clipboard = false;
                notes.push(
                    "Pano izleme dosyada açık, ama içe aktarmayla açılmaz; isterseniz Genel penceresinden açın."
                        .to_string(),
                );
            }
        }

        if let Some(n) = &mut file.network {
            // Dışa aktarırken silinen proxy parolası, aynı proxy'ye dönülüyorsa yerinde kalır.
            if let (Proxy::Manual { url }, Proxy::Manual { url: local }) =
                (&mut n.proxy, &self.network().config().proxy)
            {
                keep_credentials(url, local);
            }
            n.validate()?;
        }

        if let Some(rules) = &mut file.site_rules {
            // Dosya sertifika güveni veremez; bu makinede onaylanmış olanlar aynı sitede kalır.
            let here = self.site_rules();
            let mut dropped = 0;
            for r in rules.iter_mut() {
                dropped += r.trusted_certs.len();
                let local = here.iter().find(|h| h.site == r.site);
                r.trusted_certs = local.map(|h| h.trusted_certs.clone()).unwrap_or_default();
                if let Some(h) = local {
                    // Dışa aktarılmayan gizli başlıklar ve proxy parolası bu makinede kalır.
                    for (k, v) in &h.headers {
                        if secret_header(k)
                            && !r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(k))
                        {
                            r.headers.push((k.clone(), v.clone()));
                        }
                    }
                    if let (Some(RuleProxy::Manual { url }), Some(RuleProxy::Manual { url: l })) =
                        (&mut r.proxy, &h.proxy)
                    {
                        keep_credentials(url, l);
                    }
                }
                r.validate()?;
            }
            let kept: usize = here
                .iter()
                .filter(|h| !h.trusted_certs.is_empty() && !rules.iter().any(|r| r.site == h.site))
                .count();
            if dropped > 0 {
                notes.push(format!(
                    "Dosyadaki {dropped} sertifika onayı alınmadı; sertifikayı bu makinede kendiniz onaylamalısınız."
                ));
            }
            if kept > 0 {
                notes.push(format!(
                    "Onaylı sertifikası olan {kept} site kuralı dosyada yok; içe aktarınca bu onaylar da kalkar."
                ));
            }
        }

        if let Some(c) = &mut file.categories {
            *c = categories::normalize(std::mem::take(c))?;
        }

        let summary = SettingsSummary {
            preferences: file.preferences.is_some(),
            network: file.network.is_some(),
            site_rules: file.site_rules.as_ref().map(Vec::len),
            categories: file.categories.as_ref().map(Vec::len),
            appearance: file.appearance.is_some(),
            notes,
        };
        if !summary.preferences
            && !summary.network
            && summary.site_rules.is_none()
            && summary.categories.is_none()
            && !summary.appearance
        {
            return Err(ManagerError::Refused(
                "Akış ayar dosyasında içe aktarılacak bir bölüm yok".into(),
            ));
        }
        Ok((file, summary))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_headers_are_recognised() {
        for h in [
            "Authorization",
            "cookie",
            "X-Api-Key",
            "X-Auth-Token",
            "Session-Id",
        ] {
            assert!(secret_header(h), "{h}");
        }
        for h in [
            "Accept-Language",
            "Referer",
            "User-Agent",
            "X-Requested-With",
        ] {
            assert!(!secret_header(h), "{h}");
        }
    }

    #[test]
    fn proxy_credentials_are_stripped() {
        let mut u = "socks5h://kullanici:gizli@proxy.example:1080".to_string();
        assert!(strip_userinfo(&mut u));
        assert_eq!(u, "socks5h://proxy.example:1080");
        let mut u = "kullanici:gizli@proxy.example:8080".to_string();
        assert!(strip_userinfo(&mut u));
        assert!(!u.contains("gizli"));
        let mut u = "http://proxy.example:8080".to_string();
        assert!(!strip_userinfo(&mut u));
    }

    #[test]
    fn foreign_and_future_files_are_refused() {
        assert!(parse("{}").is_err());
        assert!(parse("[1,2]").is_err());
        assert!(parse(r#"{"akis_settings": 99}"#).is_err());
        assert!(parse(r#"{"akis_settings": 1, "app": "x"}"#).is_ok());
    }
}
