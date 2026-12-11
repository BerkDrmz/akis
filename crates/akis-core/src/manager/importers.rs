//! Başka indirme yöneticilerinden içe aktarma (§13 #30):
//! - aria2 girdi / oturum dosyaları (`URL` + girintili `dir=` / `out=` / `header=` / `referer=`)
//! - JDownloader `.crawljob` paket dosyaları: eski anahtar=değer biçimi (`text=`, `packageName=`,
//!   `downloadFolder=`, `filename=`, `extractPasswords=`) ve yeni JSON biçimi (dizi ya da tek nesne)
//! - Motrix / aria2 RPC JSON dışa aktarımları (`uris` düz dize ya da `{"uri": …}` nesnesi)
//! - Chrome / Firefox indirme geçmişi JSON / CSV dışa aktarımları (CSV sütunları başlıktan, RFC 4180)
//!
//! Tanınmayan biçim sessizce 0 kayıt vermez, [`ImportError::Unrecognized`] döner. Atlanan her
//! kayıt `skipped` sayısına girer, nedeni `issues` listesine yazılır.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_IMPORT_ENTRIES: usize = 5_000;
/// Ayrıntısı tutulan en fazla sorun sayısı (sayım `skipped` içinde tamdır).
const MAX_ISSUES: usize = 50;
const MAX_DETAIL_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceKind {
    Aria2Session,
    JDownloaderCrawljob,
    MotrixJson,
    BrowserHistory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedTask {
    pub url: String,
    pub name: Option<String>,
    pub dir: Option<String>,
    pub package: Option<String>,
    pub headers: Vec<(String, String)>,
    pub archive_passwords: Vec<String>,
}

/// Bir kaydın atlanma ya da kısmen uygulanma nedeni.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportIssueKind {
    /// Adres desteklenmeyen bir şemada (blob:, file:, data: …).
    UnsupportedUrl,
    /// Kayıtta indirme adresi yok.
    MissingUrl,
    /// Kayıt üst sınırı aşıldı; `detail` alınmayan kayıt sayısıdır.
    LimitReached,
    /// Birden çok adresli blokta `filename` verilmişti; ad hiçbirine uygulanmadı.
    FilenameIgnored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportIssue {
    pub kind: ImportIssueKind,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagerImportBatch {
    pub source: ImportSourceKind,
    pub tasks: Vec<ImportedTask>,
    pub skipped: usize,
    #[serde(default)]
    pub issues: Vec<ImportIssue>,
}

/// İçe aktarma hatası; `Display` Türkçedir, [`ImportError::message`] iki dillidir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    Empty,
    Unrecognized,
    InvalidJson(String),
    CsvMissingUrlColumn,
    CsvUnclosedQuote,
}

impl ImportError {
    pub fn message(&self, en: bool) -> String {
        match (self, en) {
            (Self::Empty, false) => "İçe aktarılacak dosya boş.".into(),
            (Self::Empty, true) => "The import file is empty.".into(),
            (Self::Unrecognized, false) => "Bu dosya biçimi tanınmadı. Desteklenenler: aria2 oturumu, JDownloader .crawljob, Motrix / aria2 JSON, tarayıcı indirme geçmişi (JSON / CSV).".into(),
            (Self::Unrecognized, true) => "This file format was not recognized. Supported: aria2 session, JDownloader .crawljob, Motrix / aria2 JSON, browser download history (JSON / CSV).".into(),
            (Self::InvalidJson(e), false) => format!("Geçersiz JSON: {e}"),
            (Self::InvalidJson(e), true) => format!("Invalid JSON: {e}"),
            (Self::CsvMissingUrlColumn, false) => "CSV başlığında indirme adresi sütunu (url) bulunamadı.".into(),
            (Self::CsvMissingUrlColumn, true) => "The CSV header has no download address column (url).".into(),
            (Self::CsvUnclosedQuote, false) => "CSV dosyasında kapanmamış tırnak var.".into(),
            (Self::CsvUnclosedQuote, true) => "The CSV file has an unclosed quote.".into(),
        }
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message(false))
    }
}

impl std::error::Error for ImportError {}

impl From<ImportError> for String {
    fn from(e: ImportError) -> Self {
        e.message(false)
    }
}

fn is_supported_url(raw: &str) -> bool {
    let l = raw.trim().to_ascii_lowercase();
    l.starts_with("http://")
        || l.starts_with("https://")
        || l.starts_with("ftp://")
        || l.starts_with("ftps://")
        || l.starts_with("ftpes://")
        || l.starts_with("magnet:?")
}

/// Adrese benziyor mu (desteklensin ya da desteklenmesin)?
fn looks_like_url(raw: &str) -> bool {
    let l = raw.trim().to_ascii_lowercase();
    l.contains("://")
        || l.starts_with("magnet:")
        || l.starts_with("data:")
        || l.starts_with("blob:")
}

/// Yolun yalnızca son parçasını ad olarak alır (Windows `\` ayracı da dahil).
fn clean_filename(raw: &str) -> Option<String> {
    let base = raw.trim().rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() || base == "." || base == ".." {
        None
    } else {
        Some(base.to_string())
    }
}

fn short(raw: &str) -> String {
    let s = raw.trim();
    if s.chars().count() <= MAX_DETAIL_CHARS {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(MAX_DETAIL_CHARS).collect();
        out.push('…');
        out
    }
}

/// Görevleri, atlananları ve nedenleri toplar; üst sınırı tek yerde uygular.
#[derive(Default)]
struct Collector {
    tasks: Vec<ImportedTask>,
    skipped: usize,
    over_limit: usize,
    issues: Vec<ImportIssue>,
}

impl Collector {
    fn push(&mut self, task: ImportedTask) {
        if self.tasks.len() >= MAX_IMPORT_ENTRIES {
            self.skipped += 1;
            self.over_limit += 1;
        } else {
            self.tasks.push(task);
        }
    }

    fn note(&mut self, kind: ImportIssueKind, detail: &str) {
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(ImportIssue {
                kind,
                detail: short(detail),
            });
        }
    }

    fn skip(&mut self, kind: ImportIssueKind, detail: &str) {
        self.skipped += 1;
        self.note(kind, detail);
    }

    fn finish(mut self, source: ImportSourceKind) -> ManagerImportBatch {
        if self.over_limit > 0 {
            // Sınır uyarısı ayrıntı sınırından bağımsız olarak her zaman görünsün.
            self.issues.push(ImportIssue {
                kind: ImportIssueKind::LimitReached,
                detail: self.over_limit.to_string(),
            });
        }
        ManagerImportBatch {
            source,
            tasks: self.tasks,
            skipped: self.skipped,
            issues: self.issues,
        }
    }
}

fn task(url: &str) -> ImportedTask {
    ImportedTask {
        url: url.trim().to_string(),
        name: None,
        dir: None,
        package: None,
        headers: Vec::new(),
        archive_passwords: Vec::new(),
    }
}

/// Dosya adı ve içeriğe bakarak kaynak yönetici biçimini otomatik tanır ve içe aktarır.
pub fn import_from_manager_text(
    filename: &str,
    raw: &str,
) -> Result<ManagerImportBatch, ImportError> {
    let lower_name = filename.to_ascii_lowercase();
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(ImportError::Empty);
    }
    let is_crawljob_name = lower_name.ends_with(".crawljob");

    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let val: Value =
            serde_json::from_str(trimmed).map_err(|e| ImportError::InvalidJson(e.to_string()))?;
        if is_crawljob_name || json_looks_like_crawljob(&val) {
            return parse_jdownloader_json(&val);
        }
        return parse_json_manager_export(&val);
    }

    if is_crawljob_name || has_crawljob_keys(trimmed) {
        let batch = parse_jdownloader_crawljob(trimmed);
        if batch.tasks.is_empty() && batch.skipped == 0 {
            return Err(ImportError::Unrecognized);
        }
        return Ok(batch);
    }

    if lower_name.ends_with(".csv") || csv_header_looks_known(trimmed) {
        return parse_browser_history_csv(trimmed);
    }

    let batch = parse_aria2_session(trimmed);
    if batch.tasks.is_empty() && !trimmed.lines().any(looks_like_url) {
        return Err(ImportError::Unrecognized);
    }
    Ok(batch)
}

/// aria2 oturum / girdi dosyası ayrıştırıcısı.
pub fn parse_aria2_session(raw: &str) -> ManagerImportBatch {
    let mut out = Collector::default();
    let mut current: Option<ImportedTask> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(ref mut cur) = current
                && let Some((k, v)) = trimmed.split_once('=')
            {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "dir" if !val.is_empty() => cur.dir = Some(val.to_string()),
                    "out" => cur.name = clean_filename(val),
                    "referer" if !val.is_empty() => {
                        cur.headers.push(("Referer".into(), val.to_string()))
                    }
                    "user-agent" if !val.is_empty() => {
                        cur.headers.push(("User-Agent".into(), val.to_string()))
                    }
                    "header" => {
                        if let Some((hk, hv)) = val.split_once(':') {
                            cur.headers.push((hk.trim().into(), hv.trim().into()));
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }

        if let Some(prev) = current.take() {
            out.push(prev);
        }
        // aria2 aynı satırda tab ile ayrılmış aynaları destekler; ilk desteklenen adresi al.
        match trimmed
            .split('\t')
            .map(str::trim)
            .find(|u| is_supported_url(u))
        {
            Some(u) => current = Some(task(u)),
            None => out.skip(ImportIssueKind::UnsupportedUrl, trimmed),
        }
    }
    if let Some(prev) = current.take() {
        out.push(prev);
    }
    out.finish(ImportSourceKind::Aria2Session)
}

/// Serbest metindeki adresleri ayıklar: (desteklenenler, adrese benzeyip desteklenmeyenler).
fn extract_text_urls(text: &str) -> (Vec<String>, Vec<String>) {
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    for token in text.split_whitespace() {
        let t = token.trim_matches(['"', '\'', '<', '>', ',', ';']);
        if is_supported_url(t) {
            ok.push(t.to_string());
        } else if looks_like_url(t) {
            bad.push(t.to_string());
        }
    }
    (ok, bad)
}

fn parse_password_list(raw: &str) -> Vec<String> {
    raw.trim()
        .trim_matches(['[', ']'])
        .split(',')
        .map(|p| p.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Bir JDownloader bloğu (eski biçimde boş satırla, JSON'da nesneyle ayrılır).
#[derive(Default)]
struct JdBlock {
    text: String,
    package: Option<String>,
    dir: Option<String>,
    filename: Option<String>,
    passwords: Vec<String>,
    any_key: bool,
}

impl JdBlock {
    fn flush(self, out: &mut Collector) {
        if !self.any_key {
            return;
        }
        let (urls, bad) = extract_text_urls(&self.text);
        for b in &bad {
            out.skip(ImportIssueKind::UnsupportedUrl, b);
        }
        if urls.is_empty() {
            if bad.is_empty() {
                let what = self
                    .package
                    .as_deref()
                    .or(self.filename.as_deref())
                    .unwrap_or("text");
                out.skip(ImportIssueKind::MissingUrl, what);
            }
            return;
        }
        // `filename` yalnızca tek adresli bloğa aittir; çok adreste aynı ad çakışırdı.
        let name = if urls.len() == 1 {
            self.filename.clone()
        } else {
            if let Some(f) = &self.filename {
                out.note(ImportIssueKind::FilenameIgnored, f);
            }
            None
        };
        for u in urls {
            out.push(ImportedTask {
                url: u,
                name: name.clone(),
                dir: self.dir.clone(),
                package: self.package.clone(),
                headers: Vec::new(),
                archive_passwords: self.passwords.clone(),
            });
        }
    }
}

fn has_crawljob_keys(raw: &str) -> bool {
    raw.lines().any(|l| {
        let Some((k, v)) = l.trim().split_once('=') else {
            return false;
        };
        let key = k.trim().to_ascii_lowercase();
        key == "packagename" || key == "downloadfolder" || (key == "text" && looks_like_url(v))
    })
}

/// JDownloader `.crawljob` ayrıştırıcısı (anahtar=değer blokları; boş satır yeni görev başlatır).
pub fn parse_jdownloader_crawljob(raw: &str) -> ManagerImportBatch {
    let mut out = Collector::default();
    let mut block = JdBlock::default();

    for line in raw.lines() {
        let s = line.trim();
        if s.is_empty() {
            std::mem::take(&mut block).flush(&mut out);
            continue;
        }
        if s.starts_with('#') {
            continue;
        }
        let Some((k, v)) = s.split_once('=') else {
            continue;
        };
        let val = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "text" => {
                block.text.push(' ');
                block.text.push_str(val);
                block.any_key = true;
            }
            "packagename" if !val.is_empty() => {
                block.package = Some(val.to_string());
                block.any_key = true;
            }
            "downloadfolder" if !val.is_empty() => {
                block.dir = Some(val.to_string());
                block.any_key = true;
            }
            "filename" => {
                block.filename = clean_filename(val);
                block.any_key = true;
            }
            "extractpasswords" => {
                block.passwords = parse_password_list(val);
                block.any_key = true;
            }
            _ => {}
        }
    }
    block.flush(&mut out);
    out.finish(ImportSourceKind::JDownloaderCrawljob)
}

fn json_objects(val: &Value) -> Vec<&Value> {
    match val {
        Value::Array(a) => a.iter().filter(|v| v.is_object()).collect(),
        Value::Object(_) => vec![val],
        _ => Vec::new(),
    }
}

fn json_looks_like_crawljob(val: &Value) -> bool {
    json_objects(val)
        .iter()
        .any(|o| o.get("text").is_some_and(Value::is_string))
}

fn json_str<'a>(it: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|k| it.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .find(|s| !s.is_empty())
}

/// JDownloader JSON `.crawljob` (dizi ya da tek nesne).
fn parse_jdownloader_json(val: &Value) -> Result<ManagerImportBatch, ImportError> {
    let items = json_objects(val);
    if items.is_empty() {
        return Err(ImportError::Unrecognized);
    }
    let mut out = Collector::default();
    for it in items {
        let passwords = match it.get("extractPasswords") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(String::from)
                .collect(),
            Some(Value::String(s)) => parse_password_list(s),
            _ => Vec::new(),
        };
        JdBlock {
            text: it
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            package: json_str(it, &["packageName"]).map(String::from),
            dir: json_str(it, &["downloadFolder"]).map(String::from),
            filename: json_str(it, &["filename"]).and_then(clean_filename),
            passwords,
            any_key: true,
        }
        .flush(&mut out);
    }
    Ok(out.finish(ImportSourceKind::JDownloaderCrawljob))
}

/// `uris` dizisinden adresleri çıkarır: düz dize ya da aria2 RPC `{"uri", "status"}` nesnesi.
/// `status: "used"` olanlar öne alınır.
fn uris_from(v: Option<&Value>) -> Vec<&str> {
    let Some(arr) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut used = Vec::new();
    let mut rest = Vec::new();
    for e in arr {
        match e {
            Value::String(s) => rest.push(s.as_str()),
            Value::Object(_) => {
                if let Some(u) = e.get("uri").and_then(Value::as_str) {
                    if e.get("status").and_then(Value::as_str) == Some("used") {
                        used.push(u);
                    } else {
                        rest.push(u);
                    }
                }
            }
            _ => {}
        }
    }
    used.extend(rest);
    used
}

/// Bir JSON kaydının aday adresleri (öncelik sırasıyla).
fn json_item_urls(it: &Value) -> Vec<String> {
    let mut c: Vec<String> = ["url", "finalUrl", "final_url", "uri", "download_url"]
        .iter()
        .filter_map(|k| it.get(*k).and_then(Value::as_str))
        .map(String::from)
        .collect();
    c.extend(uris_from(it.get("uris")).into_iter().map(String::from));
    if let Some(files) = it.get("files").and_then(Value::as_array) {
        for f in files {
            c.extend(uris_from(f.get("uris")).into_iter().map(String::from));
        }
    }
    // aria2 RPC torrent görevi: adres yok ama bilgi özeti var → magnet.
    if let Some(h) = it.get("infoHash").and_then(Value::as_str)
        && (h.len() == 40 || h.len() == 32)
        && h.chars().all(|ch| ch.is_ascii_alphanumeric())
    {
        c.push(format!("magnet:?xt=urn:btih:{h}"));
    }
    c.retain(|s| !s.trim().is_empty());
    c
}

fn json_item_known(it: &Value) -> bool {
    [
        "url",
        "finalUrl",
        "final_url",
        "uri",
        "download_url",
        "uris",
        "files",
        "infoHash",
        "gid",
        "target_path",
        "tab_url",
    ]
    .iter()
    .any(|k| it.get(*k).is_some())
}

/// Motrix / aria2 RPC görev JSON'ı veya tarayıcı indirme geçmişi JSON'ını ayrıştırır.
fn parse_json_manager_export(val: &Value) -> Result<ManagerImportBatch, ImportError> {
    let root = ["tasks", "downloads", "result", "items"]
        .iter()
        .find_map(|k| val.get(*k))
        .unwrap_or(val);
    let items: Vec<&Value> = match root {
        // aria2 `system.multicall` sonucu iç içe dizidir; bir düzey açılır.
        Value::Array(a) => a
            .iter()
            .flat_map(|v| match v {
                Value::Array(inner) => inner.iter().collect::<Vec<_>>(),
                other => vec![other],
            })
            .collect(),
        Value::Object(_) if json_item_known(root) => vec![root],
        _ => return Err(ImportError::Unrecognized),
    };
    if !items.is_empty() && !items.iter().any(|it| json_item_known(it)) {
        return Err(ImportError::Unrecognized);
    }

    let mut is_browser = false;
    let mut out = Collector::default();
    for it in items {
        if ["target_path", "tab_url", "tabUrl", "referrer", "finalUrl"]
            .iter()
            .any(|k| it.get(*k).is_some())
        {
            is_browser = true;
        }
        let urls = json_item_urls(it);
        let Some(u) = urls.iter().find(|u| is_supported_url(u)) else {
            match urls.first() {
                Some(first) => out.skip(ImportIssueKind::UnsupportedUrl, first),
                None => {
                    let what = json_str(it, &["gid", "name", "out", "filename"]).unwrap_or("?");
                    out.skip(ImportIssueKind::MissingUrl, what);
                }
            }
            continue;
        };
        let single_file_path = it
            .get("files")
            .and_then(Value::as_array)
            .filter(|f| f.len() == 1)
            .and_then(|f| f[0].get("path"))
            .and_then(Value::as_str);
        let name = json_str(it, &["out", "name", "filename", "target_path"])
            .or(single_file_path)
            .or_else(|| it.pointer("/bittorrent/info/name").and_then(Value::as_str))
            .and_then(clean_filename);
        let mut t = task(u);
        t.name = name;
        t.dir = json_str(it, &["dir"]).map(String::from);
        if let Some(r) = json_str(it, &["referer", "referrer", "tab_url", "tabUrl"]) {
            t.headers.push(("Referer".into(), r.to_string()));
        }
        out.push(t);
    }

    Ok(out.finish(if is_browser {
        ImportSourceKind::BrowserHistory
    } else {
        ImportSourceKind::MotrixJson
    }))
}

/// RFC 4180 CSV ayrıştırıcısı: tırnaklı alanda ayraç, `""` kaçışı ve satır sonu desteklenir.
/// Boş satırlar atlanır.
fn parse_csv(raw: &str, delim: char) -> Result<Vec<Vec<String>>, ImportError> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_started = false;
    let mut chars = raw.chars().peekable();

    let end_row = |row: &mut Vec<String>, rows: &mut Vec<Vec<String>>| {
        let r = std::mem::take(row);
        if !r.iter().all(|f| f.trim().is_empty()) {
            rows.push(r);
        }
    };

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if !field_started => {
                in_quotes = true;
                field_started = true;
            }
            c if c == delim => {
                row.push(std::mem::take(&mut field));
                field_started = false;
            }
            '\r' | '\n' => {
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                field_started = false;
                end_row(&mut row, &mut rows);
            }
            c => {
                if !c.is_whitespace() {
                    field_started = true;
                }
                field.push(c);
            }
        }
    }
    if in_quotes {
        return Err(ImportError::CsvUnclosedQuote);
    }
    if field_started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        end_row(&mut row, &mut rows);
    }
    Ok(rows)
}

/// Başlık satırındaki en sık ayracı seçer (`,`, `;`, sekme); tırnak içindekiler sayılmaz.
fn detect_delimiter(raw: &str) -> char {
    let mut counts = [(',', 0usize), (';', 0), ('\t', 0)];
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '\n' if !in_quotes => break,
            _ if !in_quotes => {
                if let Some(slot) = counts.iter_mut().find(|(d, _)| *d == ch) {
                    slot.1 += 1;
                }
            }
            _ => {}
        }
    }
    counts
        .iter()
        .max_by_key(|(_, n)| *n)
        .filter(|(_, n)| *n > 0)
        .map_or(',', |(d, _)| *d)
}

fn norm_header(h: &str) -> String {
    h.trim()
        .trim_start_matches('\u{feff}')
        .to_ascii_lowercase()
        .replace([' ', '-'], "_")
}

const CSV_URL_COLS: &[&str] = &[
    "url",
    "download_url",
    "downloadurl",
    "final_url",
    "finalurl",
    "source_url",
    "uri",
];
const CSV_REFERRER_COLS: &[&str] = &[
    "referrer",
    "referer",
    "referrer_url",
    "tab_url",
    "taburl",
    "page_url",
];
const CSV_NAME_COLS: &[&str] = &[
    "target_path",
    "filename",
    "file_name",
    "current_path",
    "name",
    "path",
    "target",
];

fn find_col(headers: &[String], names: &[&str]) -> Option<usize> {
    names
        .iter()
        .find_map(|n| headers.iter().position(|h| h == n))
}

fn csv_header_looks_known(raw: &str) -> bool {
    let first = raw.lines().next().unwrap_or_default();
    let delim = detect_delimiter(first);
    let Ok(rows) = parse_csv(first, delim) else {
        return false;
    };
    let Some(header) = rows.first().filter(|h| h.len() >= 2) else {
        return false;
    };
    let header: Vec<String> = header.iter().map(|h| norm_header(h)).collect();
    [CSV_URL_COLS, CSV_REFERRER_COLS, CSV_NAME_COLS]
        .iter()
        .any(|names| find_col(&header, names).is_some())
}

/// Tarayıcı indirme geçmişi CSV'si: sütunlar başlık satırındaki adlardan seçilir.
fn parse_browser_history_csv(raw: &str) -> Result<ManagerImportBatch, ImportError> {
    let rows = parse_csv(raw, detect_delimiter(raw))?;
    let Some((header, body)) = rows.split_first() else {
        return Err(ImportError::Unrecognized);
    };
    let header: Vec<String> = header.iter().map(|h| norm_header(h)).collect();
    let url_col = find_col(&header, CSV_URL_COLS).ok_or(ImportError::CsvMissingUrlColumn)?;
    let ref_col = find_col(&header, CSV_REFERRER_COLS);
    let name_col = find_col(&header, CSV_NAME_COLS);
    let cell = |row: &[String], i: Option<usize>| -> String {
        i.and_then(|i| row.get(i))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };

    let mut out = Collector::default();
    for (i, row) in body.iter().enumerate() {
        let url = cell(row, Some(url_col));
        if url.is_empty() {
            // Satır numarası: başlık 1. satırdır.
            out.skip(ImportIssueKind::MissingUrl, &format!("#{}", i + 2));
            continue;
        }
        if !is_supported_url(&url) {
            out.skip(ImportIssueKind::UnsupportedUrl, &url);
            continue;
        }
        let mut t = task(&url);
        t.name = clean_filename(&cell(row, name_col));
        let referrer = cell(row, ref_col);
        if !referrer.is_empty() {
            t.headers.push(("Referer".into(), referrer));
        }
        out.push(t);
    }
    Ok(out.finish(ImportSourceKind::BrowserHistory))
}

/// İçe aktarılan klasörün reddedilme nedeni.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportDirRejection {
    /// Göreli yol (çalışma klasörüne göre çözülürdü).
    Relative,
    /// `..` içeriyor.
    ParentRef,
    /// Yok ya da klasör değil.
    Missing,
    /// Yazılamıyor.
    NotWritable,
    /// Gizli, sistem ya da uygulama verisi klasörü (ör. `~/.ssh`, `~/Library`, `/etc`).
    Protected,
}

impl ImportDirRejection {
    pub fn message(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Relative, false) => "göreli yol",
            (Self::Relative, true) => "relative path",
            (Self::ParentRef, false) => "\"..\" içeriyor",
            (Self::ParentRef, true) => "contains \"..\"",
            (Self::Missing, false) => "klasör yok",
            (Self::Missing, true) => "folder does not exist",
            (Self::NotWritable, false) => "klasöre yazılamıyor",
            (Self::NotWritable, true) => "folder is not writable",
            (Self::Protected, false) => "korumalı sistem ya da gizli klasör",
            (Self::Protected, true) => "protected system or hidden folder",
        }
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .and_then(|p| std::fs::canonicalize(p).ok())
}

fn is_protected_dir(p: &Path) -> bool {
    // Gizli klasörler (`.ssh`, `.config/autostart`, `.git/hooks` …).
    if p.components().any(|c| match c {
        Component::Normal(s) => s.to_string_lossy().starts_with('.'),
        _ => false,
    }) {
        return true;
    }
    if p.parent().is_none() {
        return true;
    }
    if let Some(home) = home_dir()
        && let Ok(rel) = p.strip_prefix(&home)
        && rel
            .components()
            .next()
            .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("Library"))
    {
        return true;
    }
    #[cfg(unix)]
    {
        const ROOTS: &[&str] = &[
            "/bin",
            "/sbin",
            "/usr",
            "/etc",
            "/boot",
            "/dev",
            "/proc",
            "/sys",
            "/System",
            "/Library",
            "/Applications",
            "/private/etc",
            "/var/root",
            "/private/var/root",
        ];
        if ROOTS.iter().any(|r| p.starts_with(r)) {
            return true;
        }
    }
    #[cfg(windows)]
    {
        for var in [
            "WINDIR",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            if let Some(root) = std::env::var_os(var).and_then(|v| std::fs::canonicalize(v).ok())
                && p.starts_with(&root)
            {
                return true;
            }
        }
    }
    false
}

fn is_writable_dir(p: &Path) -> bool {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let probe = p.join(format!(
        ".akis-yazma-denemesi-{}-{stamp}",
        std::process::id()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Dışarıdan gelen bir indirme klasörünü denetler; geçerliyse kanonik yolu döndürür.
/// Varsayılan indirme klasörü ve altı her zaman kabul edilir (yazılabiliyorsa).
pub fn vet_import_dir(raw: &str, default_dir: &Path) -> Result<PathBuf, ImportDirRejection> {
    let p = Path::new(raw.trim());
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ImportDirRejection::ParentRef);
    }
    if !p.is_absolute() {
        return Err(ImportDirRejection::Relative);
    }
    let canon = std::fs::canonicalize(p).map_err(|_| ImportDirRejection::Missing)?;
    if !canon.is_dir() {
        return Err(ImportDirRejection::Missing);
    }
    let inside_default = std::fs::canonicalize(default_dir)
        .ok()
        .is_some_and(|d| canon.starts_with(d));
    if !inside_default && is_protected_dir(&canon) {
        return Err(ImportDirRejection::Protected);
    }
    if !is_writable_dir(&canon) {
        return Err(ImportDirRejection::NotWritable);
    }
    Ok(canon)
}
