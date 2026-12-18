//! Bildirime dayalı kural motoru, "tamamlanınca" işlem hattı, antivirüs taraması
//! ve bildirim kanalları (§6, §13 #11, #12, #13).
//!
//! - Koşullar: alan adı, dosya uzantısı, boyut aralığı, kategori, kaynak sayfa,
//!   URL düzenli ifadesi (regex) ve saat aralığı (`start_hour..end_hour`).
//! - Eylemler: SHA-256 / yan dosya doğrulama, antivirüs taraması (ClamAV / Defender / özel),
//!   arşiv çıkarma, şablonlu yeniden adlandırma & taşıma (`{date}`, `{host}`, `{title}`, `{ext}`,
//!   `{category}`, `{repo}`), onaylı betik (sınırlı ortam + zaman aşımı) ve bildirim kanalları
//!   (Webhook, ntfy, Telegram, Discord, SMTP).
//! - Deneme kipi (`dry_run_pipeline`) ve kalıcı eylem günlüğü (`pipeline_logs`).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;

use super::tools::safe_tool_command;
use super::torrent_rss::simple_regex_match;
use super::{Manager, ManagerError, Record};

const PIPELINE_RULES_KEY: &str = "pipeline_rules";
const PIPELINE_CHANNELS_KEY: &str = "pipeline_channels";
const PIPELINE_LOGS_KEY: &str = "pipeline_logs";
const PIPELINE_AV_KEY: &str = "pipeline_av_config";
const CHANNEL_SECRET_PREFIX: &str = "pipeline_channel:";
const MAX_PIPELINE_LOGS: usize = 200;
const NOTIFY_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineCondition {
    /// Alan adı kalıbı (`huggingface.co`, `*.github.com`).
    pub host: Option<String>,
    /// Dosya uzantıları (`["safetensors", "gguf"]`).
    pub extensions: Vec<String>,
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    pub category: Option<String>,
    pub source_contains: Option<String>,
    pub url_regex: Option<String>,
    /// Saat aralığı (0–23), ör. `start_hour: Some(22), end_hour: Some(6)` gece penceresi.
    pub start_hour: Option<u8>,
    pub end_hour: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PipelineAction {
    VerifyChecksum,
    ScanAntivirus,
    ExtractArchive {
        #[serde(default)]
        trash_after: bool,
    },
    RenameMove {
        /// Hedef klasör şablonu (ör. `~/Models/{repo}` veya `{dir}/{host}`).
        dest_dir: String,
        /// İsteğe bağlı dosya adı şablonu (ör. `{date}-{title}.{ext}`).
        name_template: Option<String>,
    },
    Notify {
        channel_id: String,
        #[serde(default)]
        message_template: Option<String>,
    },
    RunScript {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        /// §6: Betik yalnızca kullanıcının açık onayıyla çalıştırılır.
        #[serde(default)]
        approved: bool,
        #[serde(default = "default_script_timeout")]
        timeout_secs: u64,
    },
    /// İşlem hattı eklentisi (#29): dosyayı aynı klasörde eklentinin önerdiği adla yeniden
    /// adlandırır. Eklentiye yalnızca dosyanın adı verilir; dosyaya ve ağa erişimi yoktur.
    Plugin {
        id: String,
    },
}

/// İki yol aynı dosyayı mı gösteriyor (büyük/küçük harf ayırmayan dosya sisteminde
/// `Rapor.PDF` ile `rapor.pdf` gibi).
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        match (fs::metadata(a), fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        // Windows dosya sistemleri büyük/küçük harf ayırmaz: yalnızca harf büyüklüğü farklıysa
        // aynı dosyadır.
        a.parent() == b.parent()
            && a.file_name().map(|n| n.to_string_lossy().to_lowercase())
                == b.file_name().map(|n| n.to_string_lossy().to_lowercase())
    }
}

fn default_script_timeout() -> u64 {
    30
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub condition: PipelineCondition,
    pub actions: Vec<PipelineAction>,
}

impl Default for PipelineRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Yeni kural".into(),
            enabled: true,
            condition: PipelineCondition::default(),
            actions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyChannelKind {
    Webhook,
    Ntfy,
    Telegram,
    Discord,
    Smtp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyChannel {
    pub id: String,
    pub name: String,
    pub kind: NotifyChannelKind,
    /// Webhook/ntfy/Discord URL, Telegram için `https://api.telegram.org` (veya test sunucusu),
    /// SMTP için `host:port`, `smtp://host:587` (STARTTLS) ya da `smtps://host:465` (doğrudan TLS).
    pub endpoint: String,
    /// Telegram chat_id, ntfy başlığı veya SMTP alıcı e-posta.
    pub target: Option<String>,
    /// Sırlar (`SecretStore`'da saklanır); burada yalnızca varlığı gösterilir.
    pub has_secret: bool,
    /// SMTP gönderen adresi; parola varsa oturum açma kullanıcı adı da budur.
    pub sender: Option<String>,
}

impl Default for NotifyChannel {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Bildirim".into(),
            kind: NotifyChannelKind::Ntfy,
            endpoint: String::new(),
            target: None,
            has_secret: false,
            sender: None,
        }
    }
}

/// §13 #12: Antivirüs tarama ayarları (ClamAV / Defender / kullanıcı tarayıcısı).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AntivirusConfig {
    pub enabled: bool,
    /// Boşsa sistemde otomatik aranır (`clamdscan`, `clamscan`, Windows `MpCmdRun.exe`).
    pub custom_scanner_path: Option<String>,
    /// Özel tarayıcı ek argümanları (`{file}` yer tutucusu dosya yoluyla değiştirilir).
    pub extra_args: Vec<String>,
    /// Enfekte dosya bulununca otomatik karantina/çöpe taşı.
    pub quarantine_infected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvVerdict {
    Clean,
    Infected,
    Unavailable,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AvScanReport {
    pub verdict: AvVerdict,
    pub scanner: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineStepResult {
    pub action: String,
    pub ok: bool,
    pub dry_run: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRunReport {
    pub rule_id: String,
    pub rule_name: String,
    pub matched: bool,
    pub steps: Vec<PipelineStepResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineLogEntry {
    pub at: i64,
    pub download_id: i64,
    pub file_name: String,
    pub rule_name: String,
    pub action: String,
    pub ok: bool,
    pub detail: String,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Düz HTTP yalnızca bu bilgisayardaki alıcıya: adres ayrıştırılır, ana makine gerçekten
/// `localhost` ya da geri döngü IP'si olmalı (`http://127.0.0.1.ornek.com` geçmez).
pub fn is_loopback_http(endpoint: &str) -> bool {
    let Ok(u) = Url::parse(endpoint) else {
        return false;
    };
    if u.scheme() != "http" {
        return false;
    }
    match u.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Saat koşulu kullanıcının yerel saatine göre (kuyruk zamanlayıcısı gibi); "22–06" Türkiye'de
/// gece 22'den sabah 6'ya demektir, UTC değil.
fn current_local_hour() -> u8 {
    jiff::ZonedDateTime::now().hour().clamp(0, 23) as u8
}

/// `{date}` şablonu: yerel tarih (YYYY-MM-DD). UTC olsaydı gece yarısından sonra bir gün geri kalırdı.
fn format_local_date() -> String {
    let d = jiff::ZonedDateTime::now();
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// Saat aralığı eşleşmesi (gece yarısını aşan pencereleri de destekler, ör. 22 → 6).
pub fn hour_in_range(hour: u8, start: Option<u8>, end: Option<u8>) -> bool {
    match (start, end) {
        (Some(s), Some(e)) => {
            if s <= e {
                hour >= s && hour <= e
            } else {
                hour >= s || hour <= e
            }
        }
        (Some(s), None) => hour >= s,
        (None, Some(e)) => hour <= e,
        (None, None) => true,
    }
}

/// Kural koşulunun bir indirme kaydıyla eşleşip eşleşmediğini sınar (§6).
pub fn condition_matches(
    cond: &PipelineCondition,
    rec: &Record,
    hour_override: Option<u8>,
) -> bool {
    let parsed = Url::parse(&rec.url).ok();
    let host = parsed
        .as_ref()
        .and_then(|u| u.host_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if let Some(ref want_host) = cond.host {
        let h = want_host.trim().to_ascii_lowercase();
        if !h.is_empty()
            && !parsed
                .as_ref()
                .is_some_and(|u| crate::rules::site_matches(&h, u))
        {
            return false;
        }
    }

    let file_name = rec
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .or(rec.name.as_deref())
        .unwrap_or("");
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if !cond.extensions.is_empty() {
        let hit = cond
            .extensions
            .iter()
            .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&ext));
        if !hit {
            return false;
        }
    }

    let sz = rec.size.unwrap_or(rec.downloaded);
    if let Some(min) = cond.min_bytes
        && sz < min
    {
        return false;
    }
    if let Some(max) = cond.max_bytes
        && sz > max
    {
        return false;
    }

    if let Some(ref cat) = cond.category {
        let want = cat.trim();
        if !want.is_empty()
            && !rec
                .category
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(want))
        {
            return false;
        }
    }

    if let Some(ref needle) = cond.source_contains {
        let n = needle.trim().to_ascii_lowercase();
        if !n.is_empty() {
            let referer = rec
                .settings
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                .map(|(_, v)| v.to_ascii_lowercase())
                .unwrap_or_default();
            if !referer.contains(&n)
                && !host.contains(&n)
                && !rec.url.to_ascii_lowercase().contains(&n)
            {
                return false;
            }
        }
    }

    if let Some(ref pat) = cond.url_regex {
        let p = pat.trim();
        if !p.is_empty() && !simple_regex_match(p, &rec.url) && !simple_regex_match(p, file_name) {
            return false;
        }
    }

    let hr = hour_override.unwrap_or_else(current_local_hour);
    hour_in_range(hr, cond.start_hour, cond.end_hour)
}

fn safe_token_segment(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .take(80)
        .collect();
    let trimmed = clean.trim_matches([' ', '.']);
    if trimmed.is_empty() || trimmed == ".." {
        "dosya".into()
    } else {
        trimmed.to_string()
    }
}

/// Şablon yer tutucularını (`{date}`, `{host}`, `{title}`, `{ext}`, `{category}`, `{repo}`) doldurur (§6).
pub fn expand_template(tpl: &str, rec: &Record) -> String {
    let parsed = Url::parse(&rec.url).ok();
    let host = parsed
        .as_ref()
        .and_then(|u| u.host_str())
        .map(safe_token_segment)
        .unwrap_or_else(|| "site".into());
    let repo = parsed
        .as_ref()
        .map(|u| {
            let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
            if segs.len() >= 2 {
                format!(
                    "{}-{}",
                    safe_token_segment(segs[0]),
                    safe_token_segment(segs[1])
                )
            } else if let Some(first) = segs.first() {
                safe_token_segment(first)
            } else {
                host.clone()
            }
        })
        .unwrap_or_else(|| host.clone());

    let fname = rec
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .or(rec.name.as_deref())
        .unwrap_or("dosya");
    let stem = Path::new(fname)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(safe_token_segment)
        .unwrap_or_else(|| "dosya".into());
    let ext = Path::new(fname)
        .extension()
        .and_then(|s| s.to_str())
        .map(safe_token_segment)
        .unwrap_or_default();
    let category = rec
        .category
        .as_deref()
        .map(safe_token_segment)
        .unwrap_or_else(|| "Genel".into());
    let date = format_local_date();

    let mut out = tpl
        .replace("{date}", &date)
        .replace("{host}", &host)
        .replace("{title}", &stem)
        .replace("{ext}", &ext)
        .replace("{category}", &category)
        .replace("{repo}", &repo)
        .replace("{dir}", &rec.dir.to_string_lossy());
    if let Some(rest) = out.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        out = PathBuf::from(home)
            .join(rest)
            .to_string_lossy()
            .into_owned();
    }
    out
}

/// Sistemde kurulu antivirüs tarayıcısını bulur (`clamdscan`, `clamscan`, Windows Defender; §13 #12).
pub fn find_antivirus_scanner(cfg: &AntivirusConfig) -> Option<PathBuf> {
    if let Some(ref custom) = cfg.custom_scanner_path {
        let p = PathBuf::from(custom.trim());
        if p.is_absolute() && p.is_file() {
            return Some(p);
        }
    }
    let candidates: &[&str] = if cfg!(target_os = "windows") {
        &[r"C:\Program Files\Windows Defender\MpCmdRun.exe"]
    } else if cfg!(target_os = "macos") {
        &[
            "/opt/homebrew/bin/clamdscan",
            "/opt/homebrew/bin/clamscan",
            "/usr/local/bin/clamdscan",
            "/usr/local/bin/clamscan",
        ]
    } else {
        &[
            "/usr/bin/clamdscan",
            "/usr/bin/clamscan",
            "/usr/local/bin/clamscan",
        ]
    };
    candidates.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// §13 #12: Dosyayı ClamAV / Windows Defender veya kullanıcının seçtiği tarayıcıyla tarar.
/// Çıkış kodu 0 → temiz, 1 → tehdit bulundu (Defender'da 2), diğerleri → hata.
pub fn scan_file_antivirus(file: &Path, cfg: &AntivirusConfig) -> AvScanReport {
    let Some(scanner) = find_antivirus_scanner(cfg) else {
        return AvScanReport {
            verdict: AvVerdict::Unavailable,
            scanner: "yok".into(),
            detail: "Kurulu antivirüs tarayıcısı (ClamAV / Defender) bulunamadı.".into(),
        };
    };
    let name = scanner
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("scanner")
        .to_string();
    let work_dir = file.parent().unwrap_or(Path::new("."));
    let mut cmd = safe_tool_command(&scanner, work_dir);
    if !cfg.extra_args.is_empty() {
        for a in &cfg.extra_args {
            if a == "{file}" {
                cmd.arg(file);
            } else {
                cmd.arg(a);
            }
        }
        if !cfg.extra_args.iter().any(|a| a == "{file}") {
            cmd.arg(file);
        }
    } else if name.to_ascii_lowercase().contains("mpcmdrun") {
        cmd.args(["-Scan", "-ScanType", "3", "-File"]).arg(file);
    } else {
        cmd.args(["--no-summary"]).arg(file);
    }

    let infected_code = if name.to_ascii_lowercase().contains("mpcmdrun") {
        2
    } else {
        1
    };
    match cmd.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let detail = if !stdout.is_empty() { stdout } else { stderr };
            match out.status.code() {
                Some(0) => AvScanReport {
                    verdict: AvVerdict::Clean,
                    scanner: name,
                    detail: if detail.is_empty() {
                        "Temiz".into()
                    } else {
                        detail
                    },
                },
                // ClamAV ve çoğu tarayıcı: 1 = tehdit, 2 = hata. Windows Defender (MpCmdRun): 2 = tehdit.
                Some(c) if c == infected_code => AvScanReport {
                    verdict: AvVerdict::Infected,
                    scanner: name,
                    detail: if detail.is_empty() {
                        "Tehdit algılandı!".into()
                    } else {
                        detail
                    },
                },
                code => AvScanReport {
                    verdict: AvVerdict::Error,
                    scanner: name,
                    detail: format!("Tarayıcı hata döndürdü (kod {code:?}): {detail}"),
                },
            }
        }
        Err(e) => AvScanReport {
            verdict: AvVerdict::Error,
            scanner: name,
            detail: format!("Tarayıcı çalıştırılamadı: {e}"),
        },
    }
}

impl Manager {
    pub fn pipeline_rules(&self) -> Vec<PipelineRule> {
        self.store
            .setting::<Vec<PipelineRule>>(PIPELINE_RULES_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_pipeline_rules(
        &self,
        rules: Vec<PipelineRule>,
    ) -> Result<Vec<PipelineRule>, ManagerError> {
        self.store.set_setting(PIPELINE_RULES_KEY, &rules)?;
        Ok(rules)
    }

    pub fn notify_channels(&self) -> Vec<NotifyChannel> {
        self.store
            .setting::<Vec<NotifyChannel>>(PIPELINE_CHANNELS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn save_notify_channel(
        &self,
        mut ch: NotifyChannel,
        secret: Option<&str>,
    ) -> Result<Vec<NotifyChannel>, ManagerError> {
        if ch.id.trim().is_empty() {
            ch.id = format!("ch-{}", now_unix());
        }
        if let Some(s) = secret.filter(|s| !s.trim().is_empty()) {
            let store = self.secrets.read().unwrap().clone();
            store
                .set(&format!("{CHANNEL_SECRET_PREFIX}{}", ch.id), s.trim())
                .map_err(|e| ManagerError::Refused(e.to_string()))?;
            ch.has_secret = true;
        }
        let mut list = self.notify_channels();
        if let Some(existing) = list.iter_mut().find(|x| x.id == ch.id) {
            if secret.is_none() {
                ch.has_secret = existing.has_secret;
            }
            *existing = ch;
        } else {
            list.push(ch);
        }
        self.store.set_setting(PIPELINE_CHANNELS_KEY, &list)?;
        Ok(list)
    }

    pub fn delete_notify_channel(&self, id: &str) -> Result<Vec<NotifyChannel>, ManagerError> {
        let mut list = self.notify_channels();
        list.retain(|x| x.id != id);
        self.store.set_setting(PIPELINE_CHANNELS_KEY, &list)?;
        let store = self.secrets.read().unwrap().clone();
        let _ = store.delete(&format!("{CHANNEL_SECRET_PREFIX}{id}"));
        Ok(list)
    }

    pub fn antivirus_config(&self) -> AntivirusConfig {
        self.store
            .setting::<AntivirusConfig>(PIPELINE_AV_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_antivirus_config(
        &self,
        cfg: AntivirusConfig,
    ) -> Result<AntivirusConfig, ManagerError> {
        self.store.set_setting(PIPELINE_AV_KEY, &cfg)?;
        Ok(cfg)
    }

    pub fn pipeline_logs(&self) -> Vec<PipelineLogEntry> {
        self.store
            .setting::<Vec<PipelineLogEntry>>(PIPELINE_LOGS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn append_pipeline_log(&self, entry: PipelineLogEntry) {
        let mut logs = self.pipeline_logs();
        logs.insert(0, entry);
        logs.truncate(MAX_PIPELINE_LOGS);
        let _ = self.store.set_setting(PIPELINE_LOGS_KEY, &logs);
    }

    /// §13 #13: Tek bir bildirim kanalına (Webhook, ntfy, Telegram, Discord, SMTP) ileti gönderir.
    pub async fn send_channel_notification(
        &self,
        channel_id: &str,
        title: &str,
        message: &str,
    ) -> Result<String, ManagerError> {
        let ch = self
            .notify_channels()
            .into_iter()
            .find(|c| c.id == channel_id)
            .ok_or_else(|| ManagerError::Refused("Bildirim kanalı bulunamadı.".into()))?;
        let sec = self
            .secrets
            .read()
            .unwrap()
            .clone()
            .get(&format!("{CHANNEL_SECRET_PREFIX}{}", ch.id))
            .ok()
            .flatten();

        if ch.kind == NotifyChannelKind::Smtp {
            let ep = SmtpEndpoint::parse(&ch.endpoint)?;
            // Kendinden imzalı posta sunucusu: kullanıcının onayladığı parmak izi (site kuralı).
            let trusted = url::Url::parse(&format!("https://{}/", ep.host))
                .map(|u| {
                    crate::rules::resolve(
                        &self.rules.read().unwrap(),
                        &u,
                        &crate::DownloadSettings::default(),
                    )
                    .trusted_certs
                })
                .unwrap_or_default();
            return send_smtp_mail(&ch, &ep, &trusted, sec.as_deref(), title, message).await;
        }

        let allow_http = self
            .allow_insecure_http
            .load(std::sync::atomic::Ordering::Relaxed)
            || is_loopback_http(&ch.endpoint);
        let client = self.network().client_with(allow_http, &[], None)?;

        let req = match ch.kind {
            NotifyChannelKind::Webhook => {
                let mut r = client
                    .post(&ch.endpoint)
                    .header("Content-Type", "application/json")
                    .body(
                        json!({ "title": title, "message": message, "source": "Akis" }).to_string(),
                    );
                if let Some(tok) = sec {
                    r = r.header("Authorization", format!("Bearer {tok}"));
                }
                r
            }
            NotifyChannelKind::Ntfy => {
                let ascii_title: String = title
                    .chars()
                    .map(|c| match c {
                        'ı' => 'i',
                        'İ' => 'I',
                        'ş' => 's',
                        'Ş' => 'S',
                        'ğ' => 'g',
                        'Ğ' => 'G',
                        'ü' => 'u',
                        'Ü' => 'U',
                        'ö' => 'o',
                        'Ö' => 'O',
                        'ç' => 'c',
                        'Ç' => 'C',
                        c if c.is_ascii_graphic() || c == ' ' => c,
                        _ => ' ',
                    })
                    .collect();
                let mut r = client
                    .post(&ch.endpoint)
                    .header("Title", ascii_title)
                    .body(message.to_string());
                if let Some(tok) = sec {
                    r = r.header("Authorization", format!("Bearer {tok}"));
                }
                r
            }
            NotifyChannelKind::Discord => client
                .post(&ch.endpoint)
                .header("Content-Type", "application/json")
                .body(json!({ "content": format!("**{title}**\n{message}") }).to_string()),
            NotifyChannelKind::Telegram => {
                let bot_token =
                    sec.ok_or_else(|| ManagerError::Refused("Telegram bot jetonu eksik.".into()))?;
                let chat_id = ch
                    .target
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| ManagerError::Refused("Telegram chat_id eksik.".into()))?;
                let base = if ch.endpoint.trim().is_empty() {
                    "https://api.telegram.org".to_string()
                } else {
                    ch.endpoint.trim_end_matches('/').to_string()
                };
                client
                    .post(format!("{base}/bot{bot_token}/sendMessage"))
                    .header("Content-Type", "application/json")
                    .body(
                        json!({ "chat_id": chat_id, "text": format!("{title}\n{message}") })
                            .to_string(),
                    )
            }
            NotifyChannelKind::Smtp => unreachable!(),
        };

        let resp = tokio::time::timeout(NOTIFY_TIMEOUT, req.send())
            .await
            .map_err(|_| ManagerError::Refused("Bildirim zaman aşımına uğradı.".into()))?
            .map_err(|e| ManagerError::Refused(format!("Bildirim gönderilemedi: {e}")))?;
        let st = resp.status();
        if !st.is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(ManagerError::Refused(format!(
                "Bildirim reddedildi ({st}): {txt}"
            )));
        }
        Ok(format!(
            "{} bildirimi iletildi (HTTP {})",
            ch.name,
            st.as_u16()
        ))
    }

    /// §6: Tüm etkin kuralları bir indirme üzerinde (gerçek veya deneme kipinde) çalıştırır.
    pub async fn run_pipeline_for_record(
        &self,
        rec: &Record,
        dry_run: bool,
        hour_override: Option<u8>,
    ) -> Vec<PipelineRunReport> {
        let rules = self.pipeline_rules();
        let mut reports = Vec::new();
        let mut current_path = rec.path.clone();
        // Antivirüs tehdit bulursa ya da tarayamazsa bu dosya için başka adım çalışmaz
        // (taşıma, açma, betik, "temiz" bildirimi...).
        let mut halted = false;

        for rule in rules {
            if halted {
                break;
            }
            if !rule.enabled {
                continue;
            }
            let matched = condition_matches(&rule.condition, rec, hour_override);
            if !matched {
                if dry_run {
                    reports.push(PipelineRunReport {
                        rule_id: rule.id,
                        rule_name: rule.name,
                        matched: false,
                        steps: Vec::new(),
                    });
                }
                continue;
            }
            let mut steps = Vec::new();
            for action in &rule.actions {
                if halted {
                    break;
                }
                let step = self
                    .execute_pipeline_action(rec, &mut current_path, action, dry_run, &mut halted)
                    .await;
                if !dry_run {
                    let fname = current_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .or(rec.name.as_deref())
                        .unwrap_or("dosya")
                        .to_string();
                    self.append_pipeline_log(PipelineLogEntry {
                        at: now_unix(),
                        download_id: rec.id,
                        file_name: fname,
                        rule_name: rule.name.clone(),
                        action: step.action.clone(),
                        ok: step.ok,
                        detail: step.detail.clone(),
                    });
                }
                steps.push(step);
            }
            reports.push(PipelineRunReport {
                rule_id: rule.id,
                rule_name: rule.name,
                matched: true,
                steps,
            });
        }
        reports
    }

    async fn execute_pipeline_action(
        &self,
        rec: &Record,
        current_path: &mut Option<PathBuf>,
        action: &PipelineAction,
        dry_run: bool,
        halted: &mut bool,
    ) -> PipelineStepResult {
        match action {
            PipelineAction::VerifyChecksum => {
                if dry_run {
                    return PipelineStepResult {
                        action: "verify_checksum".into(),
                        ok: true,
                        dry_run: true,
                        detail: "Dosya SHA-256 doğrulaması yapılacak.".into(),
                    };
                }
                match self.checksums(rec.id, &[crate::checksum::Algo::Sha256], None) {
                    Ok(sums) => {
                        let hex_v = sums.first().map(|s| s.1.as_str()).unwrap_or("");
                        PipelineStepResult {
                            action: "verify_checksum".into(),
                            ok: !hex_v.is_empty(),
                            dry_run: false,
                            detail: format!("SHA-256: {}", &hex_v[..hex_v.len().min(16)]),
                        }
                    }
                    Err(e) => PipelineStepResult {
                        action: "verify_checksum".into(),
                        ok: false,
                        dry_run: false,
                        detail: e.to_string(),
                    },
                }
            }
            PipelineAction::ScanAntivirus => {
                let cfg = self.antivirus_config();
                if dry_run {
                    let found = find_antivirus_scanner(&cfg)
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "bulunamadı".into());
                    return PipelineStepResult {
                        action: "scan_antivirus".into(),
                        ok: true,
                        dry_run: true,
                        detail: format!("Antivirüs taraması çalışacak (tarayıcı: {found})."),
                    };
                }
                let Some(path) = current_path.clone() else {
                    return PipelineStepResult {
                        action: "scan_antivirus".into(),
                        ok: false,
                        dry_run: false,
                        detail: "Taranacak dosya yolu yok.".into(),
                    };
                };
                let quarantine = cfg.quarantine_infected;
                let scanned = path.clone();
                let rep = tokio::task::spawn_blocking(move || scan_file_antivirus(&scanned, &cfg))
                    .await
                    .unwrap_or(AvScanReport {
                        verdict: AvVerdict::Error,
                        scanner: "scanner".into(),
                        detail: "tarama görevi iptal".into(),
                    });
                let mut detail = format!("[{:?}] {}: {}", rep.verdict, rep.scanner, rep.detail);
                match rep.verdict {
                    AvVerdict::Infected => {
                        *halted = true;
                        if quarantine {
                            let trash = self.trash_fn.read().unwrap().clone();
                            match trash(&path) {
                                Ok(()) => {
                                    *current_path = None;
                                    detail.push_str(" · Dosya çöpe taşındı.");
                                }
                                Err(e) => detail.push_str(&format!(" · Çöpe taşınamadı: {e}")),
                            }
                        }
                        detail.push_str(" · Sonraki adımlar çalıştırılmadı.");
                    }
                    AvVerdict::Error => {
                        *halted = true;
                        detail.push_str(" · Tarama tamamlanamadı; sonraki adımlar çalıştırılmadı.");
                    }
                    AvVerdict::Clean | AvVerdict::Unavailable => {}
                }
                PipelineStepResult {
                    action: "scan_antivirus".into(),
                    ok: rep.verdict == AvVerdict::Clean,
                    dry_run: false,
                    detail,
                }
            }
            PipelineAction::ExtractArchive { trash_after } => {
                if dry_run {
                    return PipelineStepResult {
                        action: "extract_archive".into(),
                        ok: true,
                        dry_run: true,
                        detail: format!("Arşiv çıkarılacak (sonra çöpe: {trash_after})."),
                    };
                }
                let Some(path) = current_path.clone() else {
                    return PipelineStepResult {
                        action: "extract_archive".into(),
                        ok: false,
                        dry_run: false,
                        detail: "Dosya yolu yok.".into(),
                    };
                };
                let mut cfg = super::extract::ArchiveSettings {
                    trash_after_extract: *trash_after,
                    ..Default::default()
                };
                let res = tokio::task::spawn_blocking(move || {
                    super::extract::extract_archive(&path, &mut cfg, None, None)
                })
                .await;
                match res {
                    Ok(Ok(out)) => PipelineStepResult {
                        action: "extract_archive".into(),
                        ok: true,
                        dry_run: false,
                        detail: format!(
                            "{} dosya çıkarıldı → {}",
                            out.extracted_files,
                            out.output_dir.display()
                        ),
                    },
                    Ok(Err(e)) => PipelineStepResult {
                        action: "extract_archive".into(),
                        ok: false,
                        dry_run: false,
                        detail: e,
                    },
                    Err(e) => PipelineStepResult {
                        action: "extract_archive".into(),
                        ok: false,
                        dry_run: false,
                        detail: e.to_string(),
                    },
                }
            }
            PipelineAction::RenameMove {
                dest_dir,
                name_template,
            } => {
                let target_dir = PathBuf::from(expand_template(dest_dir, rec));
                let target_name = name_template
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|t| safe_token_segment(&expand_template(t, rec)))
                    .unwrap_or_else(|| {
                        current_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .or(rec.name.as_deref())
                            .unwrap_or("dosya")
                            .to_string()
                    });
                let dest_path = target_dir.join(&target_name);
                if dry_run {
                    return PipelineStepResult {
                        action: "rename_move".into(),
                        ok: true,
                        dry_run: true,
                        detail: format!("Taşınacak: {}", dest_path.display()),
                    };
                }
                let Some(src) = current_path.clone() else {
                    return PipelineStepResult {
                        action: "rename_move".into(),
                        ok: false,
                        dry_run: false,
                        detail: "Kaynak dosya bulunamadı.".into(),
                    };
                };
                if let Err(e) = fs::create_dir_all(&target_dir) {
                    return PipelineStepResult {
                        action: "rename_move".into(),
                        ok: false,
                        dry_run: false,
                        detail: e.to_string(),
                    };
                }
                let moved = fs::rename(&src, &dest_path).or_else(|_| {
                    fs::copy(&src, &dest_path)?;
                    fs::remove_file(&src)
                });
                match moved {
                    Ok(()) => {
                        *current_path = Some(dest_path.clone());
                        PipelineStepResult {
                            action: "rename_move".into(),
                            ok: true,
                            dry_run: false,
                            detail: format!("Taşındı: {}", dest_path.display()),
                        }
                    }
                    Err(e) => PipelineStepResult {
                        action: "rename_move".into(),
                        ok: false,
                        dry_run: false,
                        detail: e.to_string(),
                    },
                }
            }
            PipelineAction::Plugin { id } => {
                let step = |ok: bool, dry: bool, detail: String| PipelineStepResult {
                    action: format!("plugin:{id}"),
                    ok,
                    dry_run: dry,
                    detail,
                };
                let Some(src) = current_path.clone() else {
                    return step(false, dry_run, "Kaynak dosya bulunamadı.".into());
                };
                let Some(name) = src.file_name().and_then(|n| n.to_str()).map(str::to_string)
                else {
                    return step(false, dry_run, "Dosya adı okunamadı.".into());
                };
                let new = match self.plugin_rename(id, &name) {
                    Ok(Some(n)) => n,
                    Ok(None) => return step(true, dry_run, "Eklenti adı değiştirmedi.".into()),
                    Err(e) => return step(false, dry_run, e),
                };
                let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
                if dry_run {
                    return step(true, true, format!("Yeni ad: {new}"));
                }
                // Var olan başka bir dosyanın üzerine yazılmaz. Yalnızca harf büyüklüğü
                // değişiyorsa hedef, büyük/küçük harf ayırmayan dosya sisteminde aynı dosyadır.
                let direct = dir.join(&new);
                let dest = if !direct.exists() || same_file(&src, &direct) {
                    direct
                } else {
                    crate::storage::free_name(&dir, &new)
                };
                match fs::rename(&src, &dest) {
                    Ok(()) => {
                        let shown = dest
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&new)
                            .to_string();
                        *current_path = Some(dest);
                        step(true, false, format!("Yeni ad: {shown}"))
                    }
                    Err(e) => step(false, false, e.to_string()),
                }
            }
            PipelineAction::Notify {
                channel_id,
                message_template,
            } => {
                let tpl = message_template
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("İndirme tamamlandı: {title}.{ext} ({host})");
                let msg = expand_template(tpl, rec);
                if dry_run {
                    return PipelineStepResult {
                        action: "notify".into(),
                        ok: true,
                        dry_run: true,
                        detail: format!("Bildirim ({channel_id}): {msg}"),
                    };
                }
                match self
                    .send_channel_notification(channel_id, "Akış", &msg)
                    .await
                {
                    Ok(info) => PipelineStepResult {
                        action: "notify".into(),
                        ok: true,
                        dry_run: false,
                        detail: info,
                    },
                    Err(e) => PipelineStepResult {
                        action: "notify".into(),
                        ok: false,
                        dry_run: false,
                        detail: e.to_string(),
                    },
                }
            }
            PipelineAction::RunScript {
                program,
                args,
                approved,
                timeout_secs,
            } => {
                if !approved {
                    return PipelineStepResult {
                        action: "run_script".into(),
                        ok: false,
                        dry_run,
                        detail: "Betik kullanıcı onayı olmadan çalıştırılamaz (§6).".into(),
                    };
                }
                let prog = PathBuf::from(program.trim());
                if !prog.is_absolute() {
                    return PipelineStepResult {
                        action: "run_script".into(),
                        ok: false,
                        dry_run,
                        detail: "Betik yolu mutlak olmalı (§10).".into(),
                    };
                }
                if dry_run {
                    return PipelineStepResult {
                        action: "run_script".into(),
                        ok: true,
                        dry_run: true,
                        detail: format!(
                            "Çalıştırılacak: {} {:?} ({timeout_secs}s)",
                            prog.display(),
                            args
                        ),
                    };
                }
                let file_str = current_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let expanded_args: Vec<String> = args
                    .iter()
                    .map(|a| expand_template(a, rec).replace("{file}", &file_str))
                    .collect();
                let work_dir = current_path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.default_dir());
                let timeout = Duration::from_secs((*timeout_secs).clamp(1, 300));
                let join = tokio::task::spawn_blocking(move || {
                    safe_tool_command(&prog, &work_dir)
                        .args(&expanded_args)
                        .output()
                });
                match tokio::time::timeout(timeout, join).await {
                    Ok(Ok(Ok(out))) if out.status.success() => PipelineStepResult {
                        action: "run_script".into(),
                        ok: true,
                        dry_run: false,
                        detail: "Betik başarıyla tamamlandı.".into(),
                    },
                    Ok(Ok(Ok(out))) => PipelineStepResult {
                        action: "run_script".into(),
                        ok: false,
                        dry_run: false,
                        detail: format!(
                            "Betik hata döndürdü ({:?}): {}",
                            out.status.code(),
                            String::from_utf8_lossy(&out.stderr).trim()
                        ),
                    },
                    Ok(Ok(Err(e))) => PipelineStepResult {
                        action: "run_script".into(),
                        ok: false,
                        dry_run: false,
                        detail: e.to_string(),
                    },
                    _ => PipelineStepResult {
                        action: "run_script".into(),
                        ok: false,
                        dry_run: false,
                        detail: format!("Betik {timeout_secs}s zaman aşımını aştı."),
                    },
                }
            }
        }
    }
}

/// SMTP uç noktası: `host:port`, `smtp://host[:587]`, `smtps://host[:465]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpEndpoint {
    pub host: String,
    pub port: u16,
    /// Bağlanır bağlanmaz TLS (465 / `smtps://`); değilse STARTTLS.
    pub implicit_tls: bool,
}

impl SmtpEndpoint {
    pub fn parse(raw: &str) -> Result<Self, ManagerError> {
        let bad = || ManagerError::Refused("SMTP sunucusu `sunucu:port` biçiminde olmalı.".into());
        let raw = raw.trim();
        let (scheme, rest) = match raw.split_once("://") {
            Some((s, r)) => (s.to_ascii_lowercase(), r),
            None => (String::new(), raw),
        };
        let rest = rest.trim_end_matches('/');
        let u = url::Url::parse(&format!("smtp://{rest}")).map_err(|_| bad())?;
        let host = u
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(bad)?
            .trim_matches(['[', ']'])
            .to_string();
        if !u.username().is_empty() || u.path().len() > 1 {
            return Err(bad());
        }
        let implicit = match scheme.as_str() {
            "smtps" => true,
            "" | "smtp" => u.port() == Some(465),
            _ => return Err(bad()),
        };
        let port = u.port().unwrap_or(if implicit { 465 } else { 587 });
        Ok(Self {
            host,
            port,
            implicit_tls: implicit,
        })
    }

    /// Şifresiz SMTP yalnızca bu bilgisayardaki bir aktarıcıya (ileti makineden çıkmaz).
    pub fn plaintext_allowed(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost")
            || self
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    }
}

fn smtp_address(raw: Option<&str>, what: &str) -> Result<Option<String>, ManagerError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        // Adres SMTP komutuna girer: satır sonu ya da köşeli ayraç komut sızdırabilir.
        Some(a) if a.contains('@') && !a.contains(['\r', '\n', '<', '>', ' ']) => {
            Ok(Some(a.to_string()))
        }
        Some(_) => Err(ManagerError::Refused(format!(
            "SMTP {what} adresi geçersiz."
        ))),
    }
}

/// SMTP gönderici (RFC 5321): 465'te doğrudan TLS, diğerlerinde zorunlu STARTTLS (yalnızca bu
/// bilgisayardaki aktarıcıda şifresiz), parola varsa AUTH PLAIN / LOGIN (§13 #13).
async fn send_smtp_mail(
    ch: &NotifyChannel,
    ep: &SmtpEndpoint,
    trusted_certs: &[String],
    secret: Option<&str>,
    title: &str,
    message: &str,
) -> Result<String, ManagerError> {
    use tokio::io::BufReader;
    use tokio::net::TcpStream;

    let to = smtp_address(ch.target.as_deref(), "alıcı")?
        .ok_or_else(|| ManagerError::Refused("SMTP alıcı adresi geçersiz.".into()))?;
    let sender = smtp_address(ch.sender.as_deref(), "gönderen")?;
    let secret = secret.filter(|s| !s.is_empty());
    if secret.is_some() && sender.is_none() {
        return Err(ManagerError::Refused(
            "SMTP parolası için gönderen adresi (kullanıcı adı) gerekli.".into(),
        ));
    }
    let mail = SmtpMail {
        to: &to,
        sender: sender.as_deref(),
        secret,
        title,
        message,
    };
    let refused = ManagerError::Refused;
    let tcp = tokio::time::timeout(
        NOTIFY_TIMEOUT,
        TcpStream::connect((ep.host.as_str(), ep.port)),
    )
    .await
    .map_err(|_| refused("SMTP bağlantısı zaman aşımı.".into()))?
    .map_err(|e| refused(format!("SMTP bağlanamadı: {e}")))?;
    let tls = tokio_rustls::TlsConnector::from(
        crate::net::ftp_tls(trusted_certs).map_err(|e| refused(e.to_string()))?,
    );
    let name = rustls::pki_types::ServerName::try_from(ep.host.clone())
        .map_err(|_| refused("SMTP sunucu adı geçersiz.".into()))?;
    let handshake = async |tcp: TcpStream| {
        tokio::time::timeout(NOTIFY_TIMEOUT, tls.connect(name.clone(), tcp))
            .await
            .map_err(|_| refused("SMTP TLS el sıkışması zaman aşımı.".into()))?
            .map_err(|e| {
                refused(format!(
                    "SMTP sunucusuyla güvenli bağlantı kurulamadı: {e}. Kendinden imzalı \
                     sertifikaysa parmak izini site kurallarında onaylayın."
                ))
            })
    };

    if ep.implicit_tls {
        let mut r = BufReader::new(handshake(tcp).await?);
        smtp_expect(&mut r, "bağlantı", &[220]).await?;
        let caps = smtp_ehlo(&mut r).await?;
        return smtp_deliver(&mut r, &caps, mail).await;
    }
    let mut r = BufReader::new(tcp);
    smtp_expect(&mut r, "bağlantı", &[220]).await?;
    let caps = smtp_ehlo(&mut r).await?;
    if caps.iter().any(|c| c.eq_ignore_ascii_case("STARTTLS")) {
        smtp_command(&mut r, "STARTTLS\r\n", "STARTTLS", &[220]).await?;
        // STARTTLS'ten önce sıkıştırılmış komut yanıtları şifreli oturuma taşınmasın.
        if !r.buffer().is_empty() {
            return Err(refused(
                "SMTP sunucusu STARTTLS'ten sonra beklenmedik veri gönderdi.".into(),
            ));
        }
        let mut r = BufReader::new(handshake(r.into_inner()).await?);
        let caps = smtp_ehlo(&mut r).await?;
        return smtp_deliver(&mut r, &caps, mail).await;
    }
    if !ep.plaintext_allowed() {
        return Err(refused(
            "SMTP sunucusu şifreleme (STARTTLS) sunmuyor; ileti ve parola açık giderdi. \
             Sağlayıcının 465 (SSL/TLS) ya da 587 (STARTTLS) portunu kullanın."
                .into(),
        ));
    }
    smtp_deliver(&mut r, &caps, mail).await
}

#[derive(Clone, Copy)]
struct SmtpMail<'a> {
    to: &'a str,
    sender: Option<&'a str>,
    secret: Option<&'a str>,
    title: &'a str,
    message: &'a str,
}

async fn smtp_expect<S: tokio::io::AsyncRead + Unpin>(
    r: &mut tokio::io::BufReader<S>,
    step: &str,
    ok: &[u16],
) -> Result<Vec<String>, ManagerError> {
    let (code, lines) = tokio::time::timeout(NOTIFY_TIMEOUT, smtp_reply(r))
        .await
        .map_err(|_| ManagerError::Refused(format!("SMTP yanıtı gelmedi ({step}).")))??;
    if ok.contains(&code) {
        Ok(lines)
    } else {
        Err(ManagerError::Refused(format!(
            "SMTP sunucusu reddetti ({step}): {code} {}",
            lines.last().map(String::as_str).unwrap_or("")
        )))
    }
}

async fn smtp_command<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    r: &mut tokio::io::BufReader<S>,
    cmd: &str,
    step: &str,
    ok: &[u16],
) -> Result<Vec<String>, ManagerError> {
    use tokio::io::AsyncWriteExt as _;
    let w = r.get_mut();
    w.write_all(cmd.as_bytes())
        .await
        .map_err(|e| ManagerError::Refused(format!("SMTP yazılamadı ({step}): {e}")))?;
    w.flush()
        .await
        .map_err(|e| ManagerError::Refused(format!("SMTP yazılamadı ({step}): {e}")))?;
    smtp_expect(r, step, ok).await
}

/// EHLO; sunucunun duyurduğu yetenekler (ilk satır selamlama, atlanır).
async fn smtp_ehlo<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    r: &mut tokio::io::BufReader<S>,
) -> Result<Vec<String>, ManagerError> {
    let lines = smtp_command(r, "EHLO akis.local\r\n", "EHLO", &[250]).await?;
    Ok(lines.into_iter().skip(1).collect())
}

async fn smtp_deliver<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    r: &mut tokio::io::BufReader<S>,
    caps: &[String],
    mail: SmtpMail<'_>,
) -> Result<String, ManagerError> {
    use crate::links::base64_encode as b64;
    use tokio::io::AsyncWriteExt as _;

    if let (Some(pass), Some(user)) = (mail.secret, mail.sender) {
        let mechs: Vec<String> = caps
            .iter()
            .filter_map(|c| {
                let up = c.to_ascii_uppercase();
                up.strip_prefix("AUTH ")
                    .or_else(|| up.strip_prefix("AUTH="))
                    .map(str::to_string)
            })
            .flat_map(|m| m.split_whitespace().map(str::to_string).collect::<Vec<_>>())
            .collect();
        if mechs.iter().any(|m| m == "PLAIN") {
            let token = b64(format!("\0{user}\0{pass}").as_bytes());
            smtp_command(r, &format!("AUTH PLAIN {token}\r\n"), "oturum açma", &[235]).await?;
        } else if mechs.iter().any(|m| m == "LOGIN") {
            smtp_command(r, "AUTH LOGIN\r\n", "oturum açma", &[334]).await?;
            smtp_command(
                r,
                &format!("{}\r\n", b64(user.as_bytes())),
                "kullanıcı adı",
                &[334],
            )
            .await?;
            smtp_command(
                r,
                &format!("{}\r\n", b64(pass.as_bytes())),
                "parola",
                &[235],
            )
            .await?;
        } else {
            return Err(ManagerError::Refused(
                "SMTP sunucusu parolayla oturum açmayı (AUTH PLAIN / LOGIN) sunmuyor.".into(),
            ));
        }
    }
    let from = mail.sender.unwrap_or("akis@localhost");
    smtp_command(r, &format!("MAIL FROM:<{from}>\r\n"), "MAIL FROM", &[250]).await?;
    smtp_command(
        r,
        &format!("RCPT TO:<{}>\r\n", mail.to),
        "RCPT TO",
        &[250, 251],
    )
    .await?;
    smtp_command(r, "DATA\r\n", "DATA", &[354]).await?;
    smtp_command(
        r,
        &smtp_message(from, mail.to, mail.title, mail.message),
        "ileti",
        &[250],
    )
    .await?;
    let _ = r.get_mut().write_all(b"QUIT\r\n").await;
    let _ = r.get_mut().shutdown().await;
    Ok(format!("SMTP iletisi gönderildi → {}", mail.to))
}

/// Çok satırlı SMTP yanıtı (`250-…` … `250 …`): kod ve satırların metni.
async fn smtp_reply<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<(u16, Vec<String>), ManagerError> {
    use tokio::io::AsyncBufReadExt as _;
    let mut line = String::new();
    let mut lines = Vec::new();
    for _ in 0..64 {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| ManagerError::Refused(format!("SMTP okunamadı: {e}")))?;
        if n == 0 {
            return Err(ManagerError::Refused("SMTP bağlantısı kapandı.".into()));
        }
        let t = line.trim_end();
        let code = t
            .get(..3)
            .and_then(|c| c.parse::<u16>().ok())
            .ok_or_else(|| ManagerError::Refused(format!("SMTP yanıtı anlaşılamadı: {t}")))?;
        lines.push(t.get(4..).unwrap_or("").to_string());
        if t.as_bytes().get(3) != Some(&b'-') {
            return Ok((code, lines));
        }
    }
    Err(ManagerError::Refused("SMTP yanıtı çok uzun.".into()))
}

/// İleti gövdesi: konu RFC 2047 ile kodlanır, satır sonları CRLF olur, "." ile başlayan satır
/// ikilenir (gövde erken bitmesin) ve `CRLF.CRLF` ile kapanır.
fn smtp_message(from: &str, to: &str, title: &str, message: &str) -> String {
    let subject: String = title.chars().filter(|c| !c.is_control()).collect();
    let subject = if subject.is_ascii() {
        subject
    } else {
        format!(
            "=?UTF-8?B?{}?=",
            crate::links::base64_encode(subject.as_bytes())
        )
    };
    let mut body = String::new();
    for l in message
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
    {
        if l.starts_with('.') {
            body.push('.');
        }
        body.push_str(l);
        body.push_str("\r\n");
    }
    format!(
        "Subject: {subject}\r\nFrom: {from}\r\nTo: {to}\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{body}.\r\n"
    )
}
