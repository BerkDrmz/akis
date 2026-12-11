//! Site modülleri (H01) ve Debrid hesapları (H02).
//!
//! - **H01**: Google Drive (virüs uyarısı onayı, kota iletisi, tarayıcı çereziyle özel dosya),
//!   MediaFire, Rapidgator, LuluStream, Gofile, `archive.org`.
//! - **H02**: Real-Debrid, AllDebrid, Premiumize, TorBox, Mega-Debrid.
//!   - Sırlar (API anahtarı / OAuth jetonu) asla SQLite'a yazılmaz; sistem anahtar deposunda
//!     veya taşınabilir kipte şifreli kasada (`EncryptedVault`) tutulur.
//!   - Kodla tarayıcıda oturum açmada (`device_code`) yalnızca servisin kendi resmi HTTPS adresi
//!     doğrulanıp açılır.
//!   - Tek bağlantıda Debrid'i atlayıp doğrudan indirme (`direct_bypass`) ve servis bakımında
//!     en fazla 1 saate kadar artan beklemeyle yeniden deneme desteklenir.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{Manager, ManagerError};

pub const DEBRID_ACCOUNTS_KEY: &str = "debrid_accounts";
pub const MAX_MAINTENANCE_WAIT_SECS: u64 = 3600;
const REQ_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HosterKind {
    GoogleDrive,
    MediaFire,
    Rapidgator,
    LuluStream,
    Gofile,
    ArchiveOrg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebridProvider {
    RealDebrid,
    AllDebrid,
    Premiumize,
    TorBox,
    MegaDebrid,
}

impl DebridProvider {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::RealDebrid => "Real-Debrid",
            Self::AllDebrid => "AllDebrid",
            Self::Premiumize => "Premiumize",
            Self::TorBox => "TorBox",
            Self::MegaDebrid => "Mega-Debrid",
        }
    }

    /// Kodla oturum açmada izin verilen resmi HTTPS alan adları (H02 güvenlik değişmezi).
    pub fn official_hosts(self) -> &'static [&'static str] {
        match self {
            Self::RealDebrid => &["real-debrid.com", "www.real-debrid.com"],
            Self::AllDebrid => &["alldebrid.com", "www.alldebrid.com"],
            Self::Premiumize => &["premiumize.me", "www.premiumize.me"],
            Self::TorBox => &["torbox.app", "www.torbox.app"],
            Self::MegaDebrid => &["mega-debrid.eu", "www.mega-debrid.eu"],
        }
    }

    pub fn supports_device_auth(self) -> bool {
        matches!(self, Self::RealDebrid | Self::AllDebrid)
    }
}

/// Kodla oturum açma için dönen doğrulama adresinin yalnızca servisin resmi HTTPS sayfası olduğunu
/// doğrular (oltalama / HTTP düşürme / açık yönlendirme koruması).
pub fn validate_official_auth_url(provider: DebridProvider, raw: &str) -> Result<String, String> {
    let u = Url::parse(raw.trim()).map_err(|_| "Geçersiz oturum açma adresi.")?;
    if u.scheme() != "https" {
        return Err("Oturum açma sayfası yalnızca HTTPS olabilir.".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("Oturum açma adresinde kimlik bilgisi olamaz.".into());
    }
    let host = u
        .host_str()
        .ok_or("Oturum açma adresinde sunucu adı yok.")?
        .to_ascii_lowercase();
    if !provider.official_hosts().iter().any(|&h| h == host) {
        return Err(format!(
            "Oturum açma adresi ({host}) {} resmi alan adına ait değil; engellendi.",
            provider.display_name()
        ));
    }
    Ok(u.into())
}

/// SQLite'ta tutulan Debrid hesap üst verisi (API anahtarı / jeton burada DEĞİL, anahtar deposunda).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebridAccount {
    pub id: String,
    pub provider: DebridProvider,
    pub label: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub priority: i32,
}

fn default_true() -> bool {
    true
}

impl DebridAccount {
    pub fn secret_key(id: &str) -> String {
        format!("debrid:{id}")
    }

    pub fn display_badge(&self) -> String {
        match &self.username {
            Some(u) if !u.trim().is_empty() => {
                format!("{} ({})", self.provider.display_name(), u.trim())
            }
            _ if !self.label.trim().is_empty() => {
                format!("{} ({})", self.provider.display_name(), self.label.trim())
            }
            _ => self.provider.display_name().to_string(),
        }
    }
}

/// Tarayıcıda kodla oturum açma adımı (H02).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceAuthStart {
    pub provider: DebridProvider,
    pub user_code: String,
    pub device_code: String,
    /// Yalnızca `validate_official_auth_url`'dan geçmiş resmi HTTPS adresi.
    pub verification_url: String,
    pub expires_in: u64,
    pub interval: u64,
    /// AllDebrid pin kontrolü için ikincil doğrulama kodu.
    pub check_code: Option<String>,
}

/// Çözümlenmiş indirme bağlantısı.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedLink {
    pub url: String,
    pub filename: Option<String>,
    pub size: Option<u64>,
    pub headers: Vec<(String, String)>,
    /// Dosya bilgisi penceresinde gösterilecek kaynak/hesap adı ("Google Drive", "Real-Debrid (ali)").
    pub resolved_by: String,
    pub note: Option<String>,
}

/// Servis bakımda olduğunda artan bekleme takvimi (toplam en fazla 1 saat).
pub fn maintenance_backoff_delays(max_total_secs: u64) -> Vec<u64> {
    let cap = max_total_secs.min(MAX_MAINTENANCE_WAIT_SECS);
    let mut delays = Vec::new();
    let mut total = 0u64;
    let mut step = 15u64;
    while total < cap {
        let next = step.min(300).min(cap - total);
        if next == 0 {
            break;
        }
        delays.push(next);
        total += next;
        step = step.saturating_mul(2);
    }
    delays
}

/// Verilen bağlantının hangi H01 site modülüne uyduğunu algılar.
pub fn detect_hoster(raw: &str) -> Option<HosterKind> {
    let u = Url::parse(raw.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host == "drive.google.com" || host == "drive.usercontent.google.com" {
        if extract_gdrive_file_id(&u).is_some() {
            return Some(HosterKind::GoogleDrive);
        }
    } else if host == "mediafire.com" || host.ends_with(".mediafire.com") {
        if u.path().starts_with("/file/") || u.path().starts_with("/download/") {
            return Some(HosterKind::MediaFire);
        }
    } else if host == "rapidgator.net" || host.ends_with(".rapidgator.net") || host == "rg.to" {
        if u.path().contains("/file/") {
            return Some(HosterKind::Rapidgator);
        }
    } else if host.contains("lulustream.")
        || host.contains("luluvdo.")
        || host == "lulu.st"
        || host.ends_with(".lulu.st")
    {
        return Some(HosterKind::LuluStream);
    } else if host == "gofile.io" || host.ends_with(".gofile.io") {
        if u.path().starts_with("/d/") {
            return Some(HosterKind::Gofile);
        }
    } else if (host == "archive.org" || host == "www.archive.org")
        && u.path().starts_with("/details/")
    {
        return Some(HosterKind::ArchiveOrg);
    }
    None
}

pub fn extract_gdrive_file_id(u: &Url) -> Option<String> {
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() >= 3 && segs[0] == "file" && segs[1] == "d" {
        return Some(segs[2].to_string());
    }
    for (k, v) in u.query_pairs() {
        if k == "id" && !v.trim().is_empty() {
            return Some(v.into_owned());
        }
    }
    None
}

/// Google Drive HTML virüs uyarısı sayfasından `confirm` + `uuid` ya da kota hatasını ayrıştırır.
pub fn parse_gdrive_confirm_html(file_id: &str, html: &str) -> Result<String, String> {
    let lower = html.to_ascii_lowercase();
    if lower.contains("too many users have viewed or downloaded")
        || lower.contains("quota exceeded")
        || lower.contains("download quota exceeded")
    {
        return Err(
            "Google Drive indirme kotası aşıldı; bir süre sonra yeniden deneyin veya dosyayı kendi Drive'ınıza kopyalayın."
                .into(),
        );
    }
    let confirm = extract_input_value(html, "confirm").unwrap_or_else(|| "t".into());
    let uuid = extract_input_value(html, "uuid");
    let mut url = format!(
        "https://drive.usercontent.google.com/download?id={file_id}&export=download&confirm={confirm}"
    );
    if let Some(u) = uuid {
        url.push_str("&uuid=");
        url.push_str(&u);
    }
    Ok(url)
}

/// MediaFire HTML sayfasından doğrudan `download*.mediafire.com/...` indirme adresini çıkarır.
pub fn parse_mediafire_html(html: &str) -> Option<String> {
    // Önce id="downloadButton" yakındaki href'i ara.
    if let Some(pos) = html.find("downloadButton") {
        let start = pos.saturating_sub(200);
        let end = (pos + 600).min(html.len());
        if let Some(href) = find_https_href(&html[start..end], "mediafire.com") {
            return Some(href);
        }
    }
    // Yedek: doğrudan `https://download...mediafire.com/...` bağlantısı.
    let mut rest = html;
    while let Some(pos) = rest.find("https://download") {
        let slice = &rest[pos..];
        let end = slice
            .find(['"', '\'', '<', '>', ' ', '\r', '\n'])
            .unwrap_or(slice.len());
        let cand = &slice[..end];
        if cand.contains(".mediafire.com/") {
            return Some(cand.to_string());
        }
        rest = &slice[16..];
    }
    None
}

/// LuluStream HTML sayfasından doğrudan akış/video bağlantısını çıkarır.
pub fn parse_lulustream_html(html: &str) -> Option<String> {
    for marker in ["file:\"", "file: \"", "src=\"", "source src=\""] {
        let mut rest = html;
        while let Some(pos) = rest.find(marker) {
            let after = &rest[pos + marker.len()..];
            if let Some(end) = after.find('"') {
                let cand = after[..end].trim();
                if (cand.starts_with("https://") || cand.starts_with("http://"))
                    && (cand.contains(".m3u8")
                        || cand.contains(".mp4")
                        || cand.contains("/v/")
                        || cand.contains("video"))
                {
                    return Some(cand.to_string());
                }
            }
            rest = after;
        }
    }
    None
}

fn find_https_href(snippet: &str, domain_part: &str) -> Option<String> {
    let mut rest = snippet;
    while let Some(pos) = rest.find("href=\"") {
        let after = &rest[pos + 6..];
        if let Some(end) = after.find('"') {
            let cand = after[..end].trim();
            if cand.starts_with("https://") && cand.contains(domain_part) {
                return Some(cand.to_string());
            }
        }
        rest = after;
    }
    None
}

fn extract_input_value(html: &str, field_name: &str) -> Option<String> {
    let needle = format!("name=\"{field_name}\"");
    let pos = html.find(&needle)?;
    let window = &html[pos..(pos + 300).min(html.len())];
    let vpos = window.find("value=\"")?;
    let after = &window[vpos + 7..];
    let end = after.find('"')?;
    Some(after[..end].to_string())
}

impl Manager {
    // ------------------------------------------------------------------------
    // H02: Debrid hesap yönetimi
    // ------------------------------------------------------------------------

    pub fn debrid_accounts(&self) -> Vec<DebridAccount> {
        let mut list: Vec<DebridAccount> = self
            .store
            .setting(DEBRID_ACCOUNTS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        list.sort_by_key(|a| a.priority);
        list
    }

    pub fn save_debrid_account(
        &self,
        provider: DebridProvider,
        label: &str,
        api_key: &str,
        username: Option<String>,
        enabled: bool,
    ) -> Result<DebridAccount, ManagerError> {
        let key = api_key.trim();
        if key.is_empty() {
            return Err(ManagerError::Refused(
                "API anahtarı veya jeton boş olamaz.".into(),
            ));
        }
        let id = format!(
            "{}-{}",
            serde_json::to_value(provider)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_else(|| "debrid".into()),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        self.secrets
            .read()
            .unwrap()
            .set(&DebridAccount::secret_key(&id), key)
            .map_err(|e| ManagerError::Refused(format!("Hesap anahtarı saklanamadı: {e}")))?;

        let mut list = self.debrid_accounts();
        let priority = list.len() as i32;
        let acc = DebridAccount {
            id,
            provider,
            label: if label.trim().is_empty() {
                provider.display_name().to_string()
            } else {
                label.trim().to_string()
            },
            username,
            enabled,
            priority,
        };
        list.push(acc.clone());
        self.store.set_setting(DEBRID_ACCOUNTS_KEY, &list)?;
        Ok(acc)
    }

    pub fn set_debrid_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<Vec<DebridAccount>, ManagerError> {
        let mut list = self.debrid_accounts();
        for a in &mut list {
            if a.id == id {
                a.enabled = enabled;
            }
        }
        self.store.set_setting(DEBRID_ACCOUNTS_KEY, &list)?;
        Ok(list)
    }

    pub fn delete_debrid_account(&self, id: &str) -> Result<Vec<DebridAccount>, ManagerError> {
        let mut list = self.debrid_accounts();
        list.retain(|a| a.id != id);
        self.store.set_setting(DEBRID_ACCOUNTS_KEY, &list)?;
        let _ = self
            .secrets
            .read()
            .unwrap()
            .delete(&DebridAccount::secret_key(id));
        Ok(list)
    }

    /// H02: Tarayıcıda kodla oturum açma başlatır (Real-Debrid / AllDebrid).
    /// Dönen `verification_url` her zaman `validate_official_auth_url` ile denetlenir.
    pub async fn start_debrid_device_auth(
        &self,
        provider: DebridProvider,
    ) -> Result<DeviceAuthStart, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        match provider {
            DebridProvider::RealDebrid => {
                let url = "https://api.real-debrid.com/oauth/v2/device/code?client_id=X245A4XAIBGVM&new_credentials=yes";
                let resp = tokio::time::timeout(REQ_TIMEOUT, client.get(url).send())
                    .await
                    .map_err(|_| ManagerError::Refused("Real-Debrid yanıt vermedi.".into()))?
                    .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let val: serde_json::Value = serde_json::from_str(
                    &resp
                        .text()
                        .await
                        .map_err(|e| ManagerError::Refused(e.to_string()))?,
                )
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let raw_ver = val
                    .get("direct_verification_url")
                    .or_else(|| val.get("verification_url"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ManagerError::Refused("Doğrulama adresi alınamadı.".into()))?;
                let verification_url =
                    validate_official_auth_url(provider, raw_ver).map_err(ManagerError::Refused)?;
                Ok(DeviceAuthStart {
                    provider,
                    user_code: val
                        .get("user_code")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    device_code: val
                        .get("device_code")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    verification_url,
                    expires_in: val
                        .get("expires_in")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(600),
                    interval: val.get("interval").and_then(|v| v.as_u64()).unwrap_or(5),
                    check_code: None,
                })
            }
            DebridProvider::AllDebrid => {
                let url = "https://api.alldebrid.com/v4/pin/get?agent=Akis";
                let resp = tokio::time::timeout(REQ_TIMEOUT, client.get(url).send())
                    .await
                    .map_err(|_| ManagerError::Refused("AllDebrid yanıt vermedi.".into()))?
                    .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let val: serde_json::Value = serde_json::from_str(
                    &resp
                        .text()
                        .await
                        .map_err(|e| ManagerError::Refused(e.to_string()))?,
                )
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let data = val
                    .get("data")
                    .ok_or_else(|| ManagerError::Refused("AllDebrid PIN yanıtı eksik.".into()))?;
                let raw_ver = data
                    .get("user_url")
                    .or_else(|| data.get("base_url"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ManagerError::Refused("AllDebrid doğrulama adresi eksik.".into())
                    })?;
                let verification_url =
                    validate_official_auth_url(provider, raw_ver).map_err(ManagerError::Refused)?;
                Ok(DeviceAuthStart {
                    provider,
                    user_code: data
                        .get("pin")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    device_code: data
                        .get("pin")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    verification_url,
                    expires_in: data
                        .get("expires_in")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(600),
                    interval: 5,
                    check_code: data.get("check").and_then(|v| v.as_str()).map(String::from),
                })
            }
            _ => Err(ManagerError::Refused(format!(
                "{} için API anahtarıyla giriş yapın.",
                provider.display_name()
            ))),
        }
    }

    /// H02: Kodla oturum açmayı yoklar; onaylandıysa hesabı kaydedip döner (`Ok(None)` = bekliyor).
    pub async fn poll_debrid_device_auth(
        &self,
        start: &DeviceAuthStart,
    ) -> Result<Option<DebridAccount>, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        match start.provider {
            DebridProvider::RealDebrid => {
                let cred_url = format!(
                    "https://api.real-debrid.com/oauth/v2/device/credentials?client_id=X245A4XAIBGVM&code={}",
                    start.device_code
                );
                let resp = tokio::time::timeout(REQ_TIMEOUT, client.get(&cred_url).send())
                    .await
                    .map_err(|_| ManagerError::Refused("Real-Debrid yanıt vermedi.".into()))?
                    .map_err(|e| ManagerError::Refused(e.to_string()))?;
                if resp.status().as_u16() == 403 {
                    return Ok(None); // Kullanıcı henüz onaylamadı.
                }
                let val: serde_json::Value = serde_json::from_str(
                    &resp
                        .text()
                        .await
                        .map_err(|e| ManagerError::Refused(e.to_string()))?,
                )
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let (Some(cid), Some(csec)) = (
                    val.get("client_id").and_then(|v| v.as_str()),
                    val.get("client_secret").and_then(|v| v.as_str()),
                ) else {
                    return Ok(None);
                };
                let body = format!(
                    "client_id={cid}&client_secret={csec}&code={}&grant_type=http://oauth.net/grant_type/device/1.0",
                    start.device_code
                );
                let tok_resp = tokio::time::timeout(
                    REQ_TIMEOUT,
                    client
                        .post("https://api.real-debrid.com/oauth/v2/token")
                        .header(
                            reqwest::header::CONTENT_TYPE,
                            "application/x-www-form-urlencoded",
                        )
                        .body(body)
                        .send(),
                )
                .await
                .map_err(|_| ManagerError::Refused("Real-Debrid jeton alınamadı.".into()))?
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let tok_val: serde_json::Value = serde_json::from_str(
                    &tok_resp
                        .text()
                        .await
                        .map_err(|e| ManagerError::Refused(e.to_string()))?,
                )
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let access = tok_val
                    .get("access_token")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ManagerError::Refused("Real-Debrid erişim jetonu alınamadı.".into())
                    })?;
                let acc = self.save_debrid_account(
                    DebridProvider::RealDebrid,
                    "Real-Debrid",
                    access,
                    None,
                    true,
                )?;
                Ok(Some(acc))
            }
            DebridProvider::AllDebrid => {
                let check = start.check_code.as_deref().unwrap_or("");
                let url = format!(
                    "https://api.alldebrid.com/v4/pin/check?agent=Akis&check={check}&pin={}",
                    start.device_code
                );
                let resp = tokio::time::timeout(REQ_TIMEOUT, client.get(&url).send())
                    .await
                    .map_err(|_| ManagerError::Refused("AllDebrid yanıt vermedi.".into()))?
                    .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let val: serde_json::Value = serde_json::from_str(
                    &resp
                        .text()
                        .await
                        .map_err(|e| ManagerError::Refused(e.to_string()))?,
                )
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
                let data = val.get("data");
                if data
                    .and_then(|d| d.get("activated"))
                    .and_then(|v| v.as_bool())
                    != Some(true)
                {
                    return Ok(None);
                }
                let apikey = data
                    .and_then(|d| d.get("apikey"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ManagerError::Refused("AllDebrid anahtarı alınamadı.".into()))?;
                let acc = self.save_debrid_account(
                    DebridProvider::AllDebrid,
                    "AllDebrid",
                    apikey,
                    None,
                    true,
                )?;
                Ok(Some(acc))
            }
            _ => Ok(None),
        }
    }

    // ------------------------------------------------------------------------
    // H01 + H02: Bağlantı çözümleme (doğrudan atlama seçeneğiyle)
    // ------------------------------------------------------------------------

    /// Verilen bağlantıyı önce etkin Debrid hesapları (atlama kapalıysa), sonra H01 site
    /// modülleriyle (Google Drive, MediaFire, Rapidgator, LuluStream, Gofile, archive.org)
    /// doğrudan indirme adresine çözer.
    pub async fn resolve_link(
        &self,
        raw_url: &str,
        cookie: Option<&str>,
        direct_bypass: bool,
    ) -> Result<Option<ResolvedLink>, ManagerError> {
        let trimmed = raw_url.trim();
        let hoster = detect_hoster(trimmed);

        // 1. Etkin Debrid hesapları (direct_bypass kapalıysa ve magnet değilse).
        if !direct_bypass && !trimmed.starts_with("magnet:") {
            let accounts = self.debrid_accounts();
            for acc in accounts.into_iter().filter(|a| a.enabled) {
                let secret = self
                    .secrets
                    .read()
                    .unwrap()
                    .get(&DebridAccount::secret_key(&acc.id))
                    .ok()
                    .flatten();
                let Some(token) = secret else {
                    continue;
                };
                if let Ok(resolved) = self.unrestrict_with_account(&acc, &token, trimmed).await {
                    return Ok(Some(resolved));
                }
            }
        }

        // 2. H01 yerleşik site modülleri.
        match hoster {
            Some(HosterKind::GoogleDrive) => self.resolve_gdrive_file(trimmed, cookie).await.map(Some),
            Some(HosterKind::MediaFire) => self.resolve_mediafire(trimmed).await.map(Some),
            Some(HosterKind::Rapidgator) => Err(ManagerError::Refused(
                "Rapidgator bağlantıları için etkin bir Debrid hesabı ekleyin veya doğrudan premium oturum kullanın."
                    .into(),
            )),
            Some(HosterKind::LuluStream) => self.resolve_lulustream(trimmed).await.map(Some),
            Some(HosterKind::Gofile) => self.resolve_gofile(trimmed).await.map(Some),
            Some(HosterKind::ArchiveOrg) => self.resolve_archive_org(trimmed).await.map(Some),
            None => Ok(None),
        }
    }

    /// H02: Magnet bağlantısını ilk etkin Debrid hesabına gönderir (servis üzerinden indirme).
    pub async fn send_magnet_to_debrid(&self, magnet: &str) -> Result<String, ManagerError> {
        if !magnet.trim().starts_with("magnet:?") {
            return Err(ManagerError::Refused("Geçersiz magnet bağlantısı.".into()));
        }
        let accounts = self.debrid_accounts();
        let client = self.network().client_with(false, &[], None)?;
        for acc in accounts.into_iter().filter(|a| a.enabled) {
            let Some(token) = self
                .secrets
                .read()
                .unwrap()
                .get(&DebridAccount::secret_key(&acc.id))
                .ok()
                .flatten()
            else {
                continue;
            };
            let enc = percent_encoding::utf8_percent_encode(
                magnet.trim(),
                percent_encoding::NON_ALPHANUMERIC,
            )
            .to_string();
            let res = match acc.provider {
                DebridProvider::RealDebrid => {
                    client
                        .post("https://api.real-debrid.com/rest/1.0/torrents/addMagnet")
                        .bearer_auth(&token)
                        .header(
                            reqwest::header::CONTENT_TYPE,
                            "application/x-www-form-urlencoded",
                        )
                        .body(format!("magnet={enc}"))
                        .send()
                        .await
                }
                DebridProvider::AllDebrid => {
                    client
                        .post("https://api.alldebrid.com/v4/magnet/upload")
                        .bearer_auth(&token)
                        .header(
                            reqwest::header::CONTENT_TYPE,
                            "application/x-www-form-urlencoded",
                        )
                        .body(format!("agent=Akis&magnets[]={enc}"))
                        .send()
                        .await
                }
                DebridProvider::Premiumize => {
                    client
                        .post("https://www.premiumize.me/api/transfer/create")
                        .header(
                            reqwest::header::CONTENT_TYPE,
                            "application/x-www-form-urlencoded",
                        )
                        .body(format!("apikey={token}&src={enc}"))
                        .send()
                        .await
                }
                DebridProvider::TorBox => {
                    client
                        .post("https://api.torbox.app/v1/api/torrents/createtorrent")
                        .bearer_auth(&token)
                        .header(
                            reqwest::header::CONTENT_TYPE,
                            "application/x-www-form-urlencoded",
                        )
                        .body(format!("magnet={enc}"))
                        .send()
                        .await
                }
                DebridProvider::MegaDebrid => continue,
            };
            if let Ok(r) = res
                && r.status().is_success()
            {
                return Ok(acc.display_badge());
            }
        }
        Err(ManagerError::Refused(
            "Torrent gönderilebilecek etkin bir Debrid hesabı bulunamadı.".into(),
        ))
    }

    async fn unrestrict_with_account(
        &self,
        acc: &DebridAccount,
        token: &str,
        link: &str,
    ) -> Result<ResolvedLink, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        let enc = percent_encoding::utf8_percent_encode(link, percent_encoding::NON_ALPHANUMERIC)
            .to_string();
        let resp = match acc.provider {
            DebridProvider::RealDebrid => {
                client
                    .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
                    .bearer_auth(token)
                    .header(
                        reqwest::header::CONTENT_TYPE,
                        "application/x-www-form-urlencoded",
                    )
                    .body(format!("link={enc}"))
                    .send()
                    .await
            }
            DebridProvider::AllDebrid => {
                client
                    .get(format!(
                        "https://api.alldebrid.com/v4/link/unlock?agent=Akis&link={enc}"
                    ))
                    .bearer_auth(token)
                    .send()
                    .await
            }
            DebridProvider::Premiumize => {
                client
                    .post("https://www.premiumize.me/api/transfer/directdl")
                    .header(
                        reqwest::header::CONTENT_TYPE,
                        "application/x-www-form-urlencoded",
                    )
                    .body(format!("apikey={token}&src={enc}"))
                    .send()
                    .await
            }
            DebridProvider::TorBox => {
                client
                    .post("https://api.torbox.app/v1/api/webdl/createwebdownload")
                    .bearer_auth(token)
                    .header(
                        reqwest::header::CONTENT_TYPE,
                        "application/x-www-form-urlencoded",
                    )
                    .body(format!("link={enc}"))
                    .send()
                    .await
            }
            DebridProvider::MegaDebrid => {
                client
                    .post(format!(
                        "https://www.mega-debrid.eu/api.php?action=getLink&token={token}"
                    ))
                    .header(
                        reqwest::header::CONTENT_TYPE,
                        "application/x-www-form-urlencoded",
                    )
                    .body(format!("link={enc}"))
                    .send()
                    .await
            }
        }
        .map_err(|e| ManagerError::Refused(e.to_string()))?;

        if resp.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE {
            return Err(ManagerError::Refused(format!(
                "{} şu an bakımda (503); en fazla 1 saate kadar yeniden denenebilir.",
                acc.provider.display_name()
            )));
        }
        if !resp.status().is_success() {
            return Err(ManagerError::Refused(format!(
                "{} HTTP {}",
                acc.provider.display_name(),
                resp.status().as_u16()
            )));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let val: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| ManagerError::Refused(e.to_string()))?;

        let (dl, fname, size) = match acc.provider {
            DebridProvider::RealDebrid => (
                val.get("download")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                val.get("filename")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                val.get("filesize").and_then(|v| v.as_u64()),
            ),
            DebridProvider::AllDebrid => {
                let d = val.get("data");
                (
                    d.and_then(|x| x.get("link"))
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    d.and_then(|x| x.get("filename"))
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    d.and_then(|x| x.get("filesize")).and_then(|v| v.as_u64()),
                )
            }
            DebridProvider::Premiumize => (
                val.get("location")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                val.get("filename")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                val.get("filesize").and_then(|v| v.as_u64()),
            ),
            DebridProvider::TorBox => {
                let d = val.get("data");
                (
                    d.and_then(|x| x.get("link"))
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    d.and_then(|x| x.get("name"))
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    d.and_then(|x| x.get("size")).and_then(|v| v.as_u64()),
                )
            }
            DebridProvider::MegaDebrid => (
                val.get("debridLink")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                val.get("filename")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                val.get("size").and_then(|v| v.as_u64()),
            ),
        };

        let url =
            dl.ok_or_else(|| ManagerError::Refused("Debrid indirme adresi dönmedi.".into()))?;
        Ok(ResolvedLink {
            url,
            filename: fname,
            size,
            headers: Vec::new(),
            resolved_by: acc.display_badge(),
            note: None,
        })
    }

    async fn resolve_gdrive_file(
        &self,
        raw: &str,
        cookie: Option<&str>,
    ) -> Result<ResolvedLink, ManagerError> {
        let u = Url::parse(raw)
            .map_err(|_| ManagerError::Refused("Geçersiz Google Drive adresi.".into()))?;
        let id = extract_gdrive_file_id(&u).ok_or_else(|| {
            ManagerError::Refused("Google Drive dosya kimliği bulunamadı.".into())
        })?;
        let probe_url = format!(
            "https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t"
        );
        let client = self.network().client_with(false, &[], None)?;
        let mut req = client.get(&probe_url);
        let mut headers = Vec::new();
        if let Some(c) = cookie.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(reqwest::header::COOKIE, c);
            headers.push(("Cookie".into(), c.to_string()));
        }
        let resp = tokio::time::timeout(REQ_TIMEOUT, req.send())
            .await
            .map_err(|_| ManagerError::Refused("Google Drive yanıt vermedi.".into()))?
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let final_url = resp.url().to_string();
        if ct.contains("text/html") {
            let html = resp
                .text()
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
            let confirmed = parse_gdrive_confirm_html(&id, &html).map_err(ManagerError::Refused)?;
            return Ok(ResolvedLink {
                url: confirmed,
                filename: None,
                size: None,
                headers,
                resolved_by: "Google Drive".into(),
                note: Some("Büyük dosya virüs uyarısı onayı çözüldü.".into()),
            });
        }
        Ok(ResolvedLink {
            url: final_url,
            filename: None,
            size: resp
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse().ok()),
            headers,
            resolved_by: "Google Drive".into(),
            note: None,
        })
    }

    async fn resolve_mediafire(&self, raw: &str) -> Result<ResolvedLink, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        let html = tokio::time::timeout(REQ_TIMEOUT, client.get(raw).send())
            .await
            .map_err(|_| ManagerError::Refused("MediaFire yanıt vermedi.".into()))?
            .map_err(|e| ManagerError::Refused(e.to_string()))?
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let direct = parse_mediafire_html(&html)
            .ok_or_else(|| ManagerError::Refused("MediaFire indirme düğmesi bulunamadı.".into()))?;
        Ok(ResolvedLink {
            url: direct,
            filename: None,
            size: None,
            headers: Vec::new(),
            resolved_by: "MediaFire".into(),
            note: None,
        })
    }

    async fn resolve_lulustream(&self, raw: &str) -> Result<ResolvedLink, ManagerError> {
        let client = self.network().client_with(false, &[], None)?;
        let html = tokio::time::timeout(REQ_TIMEOUT, client.get(raw).send())
            .await
            .map_err(|_| ManagerError::Refused("LuluStream yanıt vermedi.".into()))?
            .map_err(|e| ManagerError::Refused(e.to_string()))?
            .text()
            .await
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let direct = parse_lulustream_html(&html)
            .ok_or_else(|| ManagerError::Refused("LuluStream medya akışı bulunamadı.".into()))?;
        Ok(ResolvedLink {
            url: direct,
            filename: None,
            size: None,
            headers: vec![("Referer".into(), raw.to_string())],
            resolved_by: "LuluStream".into(),
            note: None,
        })
    }

    async fn resolve_gofile(&self, raw: &str) -> Result<ResolvedLink, ManagerError> {
        let u =
            Url::parse(raw).map_err(|_| ManagerError::Refused("Geçersiz Gofile adresi.".into()))?;
        let content_id = u
            .path()
            .strip_prefix("/d/")
            .and_then(|s| s.split('/').next())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ManagerError::Refused("Gofile içerik kimliği bulunamadı.".into()))?;
        let client = self.network().client_with(false, &[], None)?;
        let acc_resp = tokio::time::timeout(
            REQ_TIMEOUT,
            client.post("https://api.gofile.io/accounts").send(),
        )
        .await
        .map_err(|_| ManagerError::Refused("Gofile oturumu açılamadı.".into()))?
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let acc_json: serde_json::Value = serde_json::from_str(
            &acc_resp
                .text()
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?,
        )
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let token = acc_json
            .pointer("/data/token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ManagerError::Refused("Gofile konuk jetonu alınamadı.".into()))?;
        let cont_resp = tokio::time::timeout(
            REQ_TIMEOUT,
            client
                .get(format!("https://api.gofile.io/contents/{content_id}"))
                .bearer_auth(token)
                .send(),
        )
        .await
        .map_err(|_| ManagerError::Refused("Gofile içeriği okunamadı.".into()))?
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let cont_json: serde_json::Value = serde_json::from_str(
            &cont_resp
                .text()
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?,
        )
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let children = cont_json
            .pointer("/data/children")
            .and_then(|v| v.as_object())
            .ok_or_else(|| ManagerError::Refused("Gofile içeriği boş.".into()))?;
        for (_, child) in children {
            if let Some(link) = child.get("link").and_then(|v| v.as_str()) {
                return Ok(ResolvedLink {
                    url: link.to_string(),
                    filename: child.get("name").and_then(|v| v.as_str()).map(String::from),
                    size: child.get("size").and_then(|v| v.as_u64()),
                    headers: vec![("Cookie".into(), format!("accountToken={token}"))],
                    resolved_by: "Gofile".into(),
                    note: None,
                });
            }
        }
        Err(ManagerError::Refused(
            "Gofile klasöründe indirilebilir dosya bulunamadı.".into(),
        ))
    }

    async fn resolve_archive_org(&self, raw: &str) -> Result<ResolvedLink, ManagerError> {
        let u = Url::parse(raw)
            .map_err(|_| ManagerError::Refused("Geçersiz archive.org adresi.".into()))?;
        let item_id = u
            .path()
            .strip_prefix("/details/")
            .and_then(|s| s.split('/').next())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ManagerError::Refused("archive.org öğe kimliği bulunamadı.".into()))?;
        let client = self.network().client_with(false, &[], None)?;
        let resp = tokio::time::timeout(
            REQ_TIMEOUT,
            client
                .get(format!("https://archive.org/metadata/{item_id}"))
                .send(),
        )
        .await
        .map_err(|_| ManagerError::Refused("archive.org yanıt vermedi.".into()))?
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let json: serde_json::Value = serde_json::from_str(
            &resp
                .text()
                .await
                .map_err(|e| ManagerError::Refused(e.to_string()))?,
        )
        .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let files = json
            .get("files")
            .and_then(|v| v.as_array())
            .ok_or_else(|| ManagerError::Refused("archive.org dosya listesi bulunamadı.".into()))?;
        // Önce `source == "original"` en büyük dosyayı seç.
        let best = files
            .iter()
            .filter(|f| {
                let n = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                !n.ends_with("_meta.xml") && !n.ends_with("_files.xml") && !n.is_empty()
            })
            .max_by_key(|f| {
                let orig = u64::from(f.get("source").and_then(|v| v.as_str()) == Some("original"));
                let sz = f
                    .get("size")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                (orig, sz)
            })
            .ok_or_else(|| ManagerError::Refused("archive.org öğesinde dosya yok.".into()))?;
        let name = best.get("name").and_then(|v| v.as_str()).unwrap_or("file");
        let size = best
            .get("size")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok());
        let encoded = percent_encoding::utf8_percent_encode(name, percent_encoding::CONTROLS);
        Ok(ResolvedLink {
            url: format!("https://archive.org/download/{item_id}/{encoded}"),
            filename: Some(name.to_string()),
            size,
            headers: Vec::new(),
            resolved_by: "archive.org".into(),
            note: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_only_official_https_debrid_auth_urls() {
        assert!(
            validate_official_auth_url(
                DebridProvider::RealDebrid,
                "https://real-debrid.com/device?code=ABCD"
            )
            .is_ok()
        );
        assert!(
            validate_official_auth_url(DebridProvider::AllDebrid, "https://alldebrid.com/pin/")
                .is_ok()
        );
        // HTTP, sahte alan adı ve kimlik bilgili URL reddedilmeli
        assert!(
            validate_official_auth_url(DebridProvider::RealDebrid, "http://real-debrid.com/device")
                .is_err()
        );
        assert!(
            validate_official_auth_url(
                DebridProvider::RealDebrid,
                "https://real-debrid.com.evil.example/device"
            )
            .is_err()
        );
        assert!(
            validate_official_auth_url(
                DebridProvider::RealDebrid,
                "https://user@real-debrid.com/device"
            )
            .is_err()
        );
    }

    #[test]
    fn parses_hosters_gdrive_confirm_quota_mediafire_and_lulustream() {
        assert_eq!(
            detect_hoster("https://drive.google.com/file/d/1AbCdEf/view"),
            Some(HosterKind::GoogleDrive)
        );
        assert_eq!(
            detect_hoster("https://www.mediafire.com/file/abc123/test.zip/file"),
            Some(HosterKind::MediaFire)
        );
        assert_eq!(
            detect_hoster("https://rapidgator.net/file/999/pack.rar.html"),
            Some(HosterKind::Rapidgator)
        );
        assert_eq!(
            detect_hoster("https://gofile.io/d/XyZ123"),
            Some(HosterKind::Gofile)
        );
        assert_eq!(
            detect_hoster("https://archive.org/details/sample-item"),
            Some(HosterKind::ArchiveOrg)
        );

        let html = r#"<form><input type="hidden" name="confirm" value="t"><input type="hidden" name="uuid" value="u-99"></form>"#;
        let url = parse_gdrive_confirm_html("1AbCd", html).unwrap();
        assert!(url.contains("confirm=t"));
        assert!(url.contains("uuid=u-99"));

        assert!(
            parse_gdrive_confirm_html("1AbCd", "Sorry, download quota exceeded for this file")
                .is_err()
        );

        let mf = r#"<a id="downloadButton" href="https://download2260.mediafire.com/xyz/test.zip">Download</a>"#;
        assert_eq!(
            parse_mediafire_html(mf).as_deref(),
            Some("https://download2260.mediafire.com/xyz/test.zip")
        );

        let lulu = r#"sources: [{file:"https://cdn.lulustream.com/v/master.m3u8"}]"#;
        assert_eq!(
            parse_lulustream_html(lulu).as_deref(),
            Some("https://cdn.lulustream.com/v/master.m3u8")
        );
    }

    #[test]
    fn maintenance_backoff_caps_at_one_hour() {
        let d = maintenance_backoff_delays(7200);
        let sum: u64 = d.iter().sum();
        assert_eq!(sum, MAX_MAINTENANCE_WAIT_SECS);
        assert!(!d.is_empty());
    }
}
