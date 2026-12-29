//! Ekleme penceresi köprüsü (A01–A13): bağlantı bilgisi, klasör seçici, son listeler, site
//! girişleri, ayıklama ve şablon, liste içe/dışa aktarma, pano.
//!
//! Pano yalnızca iki durumda okunur: kullanıcı ekleme penceresini açınca (önceden doldurma) ve
//! "panoyu izle" açıkken (A08, varsayılan kapalı) saniyede bir.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use akis_core::ef2::{ListEntry, MAX_LIST_BYTES};
use akis_core::links::{self, Extracted, Wildcard};
use akis_core::manager::grabber::{GrabCheck, GrabOptions, GrabResult};
use akis_core::manager::hosts::{
    self, DebridAccount, DebridProvider, DeviceAuthStart, ResolvedLink,
};
use akis_core::manager::{AddRequest, Login, Recent, TargetCheck};
use akis_core::{
    AddSummary, BulkOptions, DownloadId, DownloadSettings, ImportedList, Inspection, ManagerError,
    QueueId,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{EVENT, Mgr, err};

/// Bilgi sorgusu hatası: giriş isteniyorsa arayüz kullanıcı adı/parola alanlarını açar.
#[derive(Debug, Serialize)]
pub struct InspectError {
    /// Arayüz dilinde, kullanıcıya gösterilecek açıklama.
    message: String,
    login_required: bool,
    user: Option<String>,
    /// Bilgi alınamasa da adresten tahmin edilen klasör ve kategori (pencere boş kalmasın).
    dir: Option<PathBuf>,
    category: Option<String>,
    /// Eklenip başlarken yeniden denenince geçebilir mi? Ret kararlarında (şifresiz HTTP gibi) hayır.
    retryable: bool,
    #[serde(skip)]
    source: Source,
}

#[tauri::command]
pub async fn inspect_link(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    name: Option<String>,
    settings: Option<DownloadSettings>,
) -> Result<Inspection, InspectError> {
    let name = name.filter(|n| !n.trim().is_empty());
    match m
        .inspect(&url, settings.unwrap_or_default(), name.clone())
        .await
    {
        Ok(ins) => Ok(ins),
        Err(e) => {
            let en = lang::is_en(&app);
            let mut out = InspectError::from(e);
            if !out.login_required {
                out.message = inspect_message(&out.message, &out.source, &url, en);
            }
            let parsed = tauri::Url::parse(url.trim()).ok();
            let cats = m.categories();
            let cat = akis_core::categories::classify(&cats, name.as_deref(), parsed.as_ref());
            let prefs = m.preferences();
            out.dir = Some(
                cat.filter(|_| prefs.category_folders)
                    .and_then(|c| c.dir.clone())
                    .unwrap_or_else(|| m.default_download_dir()),
            );
            out.category = cat.map(|c| c.id.clone());
            Err(out)
        }
    }
}

/// Çekirdeğin Türkçe hata metni yerine, biliniyorsa açıklayıcının (§13 madde 10) arayüz
/// dilindeki başlık ve açıklaması.
fn inspect_message(raw: &str, source: &Source, url: &str, en: bool) -> String {
    match source {
        Source::Code(code) => {
            let x = akis_core::explain::explain_in(*code, en);
            format!("{}. {}", x.title, x.why)
        }
        Source::Insecure
            if url
                .trim_start()
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("http://")) =>
        {
            t(
                en,
                "Şifresiz HTTP bağlantıları kapalı. Ayarlar > Bağlantılar ve site kuralları'ndan açabilirsiniz.",
                "Unencrypted HTTP links are turned off. You can allow them in Settings > Connections & site rules.",
            )
            .to_string()
        }
        _ => raw.to_string(),
    }
}

/// Hata iletisinin çevrilebilmesi için nereden geldiği (serileştirilmez).
#[derive(Debug, Default)]
enum Source {
    Code(akis_core::explain::Code),
    Insecure,
    #[default]
    Other,
}

impl From<ManagerError> for InspectError {
    fn from(e: ManagerError) -> Self {
        let source = match &e {
            ManagerError::Download(d) => Source::Code(d.code()),
            ManagerError::Refused(_) => Source::Insecure,
            _ => Source::Other,
        };
        InspectError {
            message: e.to_string(),
            login_required: matches!(e, ManagerError::LoginRequired(_)),
            retryable: !matches!(e, ManagerError::Refused(_)),
            user: match e {
                ManagerError::LoginRequired(u) => u,
                _ => None,
            },
            dir: None,
            category: None,
            source,
        }
    }
}

#[tauri::command(async)]
pub fn check_target(
    m: State<'_, Mgr>,
    dir: PathBuf,
    name: String,
    size: Option<u64>,
) -> TargetCheck {
    m.check_target(&dir, &name, size)
}

#[tauri::command]
pub fn recent_items(m: State<'_, Mgr>) -> Recent {
    m.recent()
}

#[tauri::command]
pub fn remember_recent(
    m: State<'_, Mgr>,
    url: Option<String>,
    dir: Option<PathBuf>,
) -> Result<Recent, String> {
    m.remember_recent(url.as_deref(), dir.as_deref())
        .map_err(err)
}

#[tauri::command]
pub fn clear_recent(m: State<'_, Mgr>) -> Result<(), String> {
    m.clear_recent().map_err(err)
}

#[tauri::command]
pub fn list_logins(m: State<'_, Mgr>) -> Vec<Login> {
    m.logins()
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn save_login(
    m: State<'_, Mgr>,
    url: String,
    path_prefix: Option<String>,
    user: String,
    password: String,
) -> Result<Login, String> {
    m.save_login_scoped(&url, path_prefix.as_deref(), &user, &password)
        .map_err(err)
}

/// #16: `s3://` indirmeleri için S3 profili (gizli anahtar arayüze dönmez).
#[tauri::command]
pub fn s3_profile_get(m: State<'_, Mgr>) -> Option<akis_core::manager::cloud::S3Profile> {
    m.s3_profile()
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn s3_profile_set(
    m: State<'_, Mgr>,
    profile: akis_core::manager::cloud::S3Profile,
    secret: Option<String>,
) -> Result<akis_core::manager::cloud::S3Profile, String> {
    m.set_s3_profile(profile, secret.as_deref()).map_err(err)
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn s3_profile_clear(m: State<'_, Mgr>) -> Result<(), String> {
    m.clear_s3_profile().map_err(err)
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn forget_login(
    m: State<'_, Mgr>,
    origin: String,
    path_prefix: Option<String>,
) -> Result<(), String> {
    m.forget_login_scoped(&origin, path_prefix.as_deref())
        .map_err(err)
}

/// H03: Taşınabilir kipte `<akis-data>/kasa.enc` şifreli kasasını parola ile açar.
// async: kasanın parolası yavaş bir anahtar türetmeyle açılır; pencere bu sırada donmasın.
#[tauri::command]
pub async fn portable_vault_unlock(m: State<'_, Mgr>, passphrase: String) -> Result<bool, String> {
    let Some(dir) = akis_core::portable_dir() else {
        return Err("Taşınabilir kip etkin değil.".into());
    };
    let vault = akis_core::secrets::EncryptedVault::open(dir.join("kasa.enc"), passphrase)?;
    m.set_secret_store(std::sync::Arc::new(vault));
    Ok(true)
}

/// H02: Kayıtlı Debrid hesapları (sır içermez).
#[tauri::command]
pub fn debrid_accounts(m: State<'_, Mgr>) -> Vec<DebridAccount> {
    m.debrid_accounts()
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn debrid_save(
    m: State<'_, Mgr>,
    provider: DebridProvider,
    label: String,
    api_key: String,
    username: Option<String>,
) -> Result<DebridAccount, String> {
    m.save_debrid_account(provider, &label, &api_key, username, true)
        .map_err(err)
}

#[tauri::command]
pub fn debrid_set_enabled(
    m: State<'_, Mgr>,
    id: String,
    enabled: bool,
) -> Result<Vec<DebridAccount>, String> {
    m.set_debrid_enabled(&id, enabled).map_err(err)
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn debrid_delete(m: State<'_, Mgr>, id: String) -> Result<Vec<DebridAccount>, String> {
    m.delete_debrid_account(&id).map_err(err)
}

#[tauri::command]
pub async fn debrid_device_start(
    m: State<'_, Mgr>,
    provider: DebridProvider,
) -> Result<DeviceAuthStart, String> {
    m.start_debrid_device_auth(provider).await.map_err(err)
}

#[tauri::command]
pub async fn debrid_device_poll(
    m: State<'_, Mgr>,
    start: DeviceAuthStart,
) -> Result<Option<DebridAccount>, String> {
    m.poll_debrid_device_auth(&start).await.map_err(err)
}

/// H02: Kodla oturum açmada yalnızca servisin kendi doğrulanmış HTTPS sayfasını açar.
#[tauri::command]
pub fn debrid_open_auth_url(provider: DebridProvider, url: String) -> Result<(), String> {
    let safe = hosts::validate_official_auth_url(provider, &url)?;
    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open").arg(&safe).spawn();
    #[cfg(target_os = "windows")]
    let res = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", &safe])
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let res = std::process::Command::new("xdg-open").arg(&safe).spawn();
    res.map(|_| ()).map_err(err)
}

#[tauri::command]
pub async fn debrid_send_magnet(m: State<'_, Mgr>, magnet: String) -> Result<String, String> {
    m.send_magnet_to_debrid(&magnet).await.map_err(err)
}

/// H01/H02: Bağlantıyı site modülü veya Debrid ile çözer (`direct_bypass` Debrid'i atlar).
#[tauri::command]
pub async fn resolve_link(
    m: State<'_, Mgr>,
    url: String,
    cookie: Option<String>,
    direct_bypass: bool,
) -> Result<Option<ResolvedLink>, String> {
    m.resolve_link(&url, cookie.as_deref(), direct_bypass)
        .await
        .map_err(err)
}

#[tauri::command]
pub fn extract_links(text: String) -> Extracted {
    links::extract(&text)
}

#[tauri::command]
pub fn expand_template(
    template: String,
    wildcard: Option<Wildcard>,
) -> Result<Vec<String>, String> {
    links::expand_template(&template, wildcard.as_ref()).map_err(err)
}

#[tauri::command]
pub async fn add_many(
    m: State<'_, Mgr>,
    entries: Vec<ListEntry>,
    options: BulkOptions,
) -> Result<AddSummary, String> {
    let dir = options.dir.clone();
    let sum = m.add_many(entries, options);
    if !sum.added.is_empty() && dir.is_some() {
        let _ = m.remember_recent(None, dir.as_deref());
    }
    Ok(sum)
}

#[tauri::command]
pub fn browser_user_agent() -> String {
    akis_core::browser::default_user_agent()
}

/// Klasör seçici; seçilmezse `None`.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, start: Option<PathBuf>) -> Option<PathBuf> {
    let en = lang::is_en(&app);
    let mut d = app
        .dialog()
        .file()
        .set_title(t(en, "Kaydetme klasörü", "Save folder"));
    if let Some(s) = start.filter(|s| s.is_dir()) {
        d = d.set_directory(s);
    }
    d.blocking_pick_folder().and_then(|p| p.into_path().ok())
}

fn read_list_path(
    m: &akis_core::Manager,
    path: &std::path::Path,
    en: bool,
) -> Result<ImportedList, String> {
    let meta = std::fs::metadata(path).map_err(err)?;
    if meta.len() > MAX_LIST_BYTES {
        return Err(t(
            en,
            "Dosya çok büyük (en fazla 64 MB).",
            "File is too large (maximum 64 MB).",
        )
        .into());
    }
    // Uzantısını bildiren içe aktarıcı eklenti varsa dosya ona verilir (#29).
    m.read_list_file(path).map_err(err)
}

/// Liste olarak okunan uzantılar: yerleşikler ve açık içe aktarıcı eklentilerinkiler (#29).
fn list_extensions(m: &akis_core::Manager) -> Vec<String> {
    let mut exts: Vec<String> = ["ef2", "txt", "lst", "csv"].map(String::from).to_vec();
    for e in m.importer_extensions() {
        if !exts.contains(&e) {
            exts.push(e);
        }
    }
    exts
}

/// Dosya seçici ile pencereye bırakma aynı uzantıları kabul etsin diye arayüze verilir.
#[tauri::command(async)]
pub fn list_file_extensions(m: State<'_, Mgr>) -> Vec<String> {
    list_extensions(&m)
}

/// `.ef2` / metin listesi seçtirip okur.
#[tauri::command]
pub async fn import_list(
    app: AppHandle,
    m: State<'_, Mgr>,
) -> Result<Option<ImportedList>, String> {
    let en = lang::is_en(&app);
    let exts = list_extensions(&m);
    let exts: Vec<&str> = exts.iter().map(String::as_str).collect();
    let picked = app
        .dialog()
        .file()
        .set_title(t(en, "İndirme listesini içe aktar", "Import download list"))
        .add_filter(t(en, "İndirme listesi", "Download list"), &exts)
        .blocking_pick_file();
    match picked.and_then(|p| p.into_path().ok()) {
        Some(p) => read_list_path(&m, &p, en).map(Some),
        None => Ok(None),
    }
}

/// Pencereye bırakılan dosyayı okur.
#[tauri::command(async)]
pub fn read_list_file(
    app: AppHandle,
    m: State<'_, Mgr>,
    path: PathBuf,
) -> Result<ImportedList, String> {
    read_list_path(&m, &path, lang::is_en(&app))
}

/// Seçili indirmeleri kaydettirir; yazılan yol döner.
#[tauri::command]
pub async fn export_list(
    app: AppHandle,
    m: State<'_, Mgr>,
    ids: Vec<DownloadId>,
    ef2: bool,
    cookies: bool,
) -> Result<Option<PathBuf>, String> {
    let en = lang::is_en(&app);
    let text = m.export_list(&ids, ef2, cookies).map_err(err)?;
    let (name, ext) = if ef2 {
        (t(en, "Akış listesi.ef2", "Akış list.ef2"), "ef2")
    } else {
        (t(en, "Akış listesi.txt", "Akış list.txt"), "txt")
    };
    let picked = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "İndirme listesini dışa aktar",
            "Export download list",
        ))
        .set_file_name(name)
        .add_filter(t(en, "İndirme listesi", "Download list"), &[ext])
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    std::fs::write(&path, text).map_err(err)?;
    Ok(Some(path))
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

/// Ekleme penceresi açılınca: panodaki bağlantılar (kullanıcı eylemiyle okunur).
#[tauri::command]
pub fn clipboard_links() -> Extracted {
    clipboard_text()
        .map(|t| links::extract(&t))
        .unwrap_or_default()
}

/// Metin kutusu bağlam menüsü (O03): yalnızca kullanıcının Yapıştır tıklamasıyla okunur.
#[tauri::command]
pub fn clipboard_read() -> Option<String> {
    clipboard_text()
}

/// Metin kutusu bağlam menüsü (O03): Kes / Kopyala ile panoya yazar.
#[tauri::command]
pub fn clipboard_write(text: String) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(err)
}

/// G07: Yalnızca bellekte tutulan paket arşiv çıkarım ve parola bilgisi (diske yazılmaz).
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PackageArchiveHint {
    pub package_name: String,
    pub password: Option<String>,
    pub extract_after: bool,
    pub trash_archives: bool,
}

static ARCHIVE_HINTS: OnceLock<Mutex<HashMap<DownloadId, PackageArchiveHint>>> = OnceLock::new();

fn archive_hints() -> &'static Mutex<HashMap<DownloadId, PackageArchiveHint>> {
    ARCHIVE_HINTS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[allow(dead_code)]
pub fn take_archive_hint(id: DownloadId) -> Option<PackageArchiveHint> {
    archive_hints().lock().unwrap().remove(&id)
}

#[derive(Debug, Deserialize)]
pub struct GrabItemSubmit {
    pub url: String,
    pub name: Option<String>,
    pub sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct GrabPackageSubmit {
    pub name: String,
    pub dir: Option<PathBuf>,
    #[serde(default)]
    pub use_category_folders: bool,
    pub archive_password: Option<String>,
    #[serde(default)]
    pub extract_after: bool,
    #[serde(default)]
    pub trash_archives: bool,
    pub items: Vec<GrabItemSubmit>,
}

#[derive(Debug, Serialize)]
pub struct GrabAddSummary {
    pub added: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// G01–G05: Tek adres (sayfa, Index of, FTP, HF, GitHub, Drive) veya metin bloğundan paketler çıkarır.
#[tauri::command]
pub async fn grab_links(
    m: State<'_, Mgr>,
    input: String,
    options: Option<GrabOptions>,
) -> Result<GrabResult, String> {
    m.grab_links(&input, options.unwrap_or_default())
        .await
        .map_err(err)
}

/// G06: Bağlantı listesini eşzamanlı HEAD yoklamalarıyla denetler.
#[tauri::command]
pub async fn check_grab_links(
    m: State<'_, Mgr>,
    urls: Vec<String>,
) -> Result<Vec<GrabCheck>, String> {
    let map = m.check_grab_links(urls.clone()).await;
    Ok(urls
        .into_iter()
        .map(|u| {
            map.get(&u).cloned().unwrap_or(GrabCheck {
                status: akis_core::manager::grabber::LinkStatus::Unchecked,
                size: None,
                is_html: false,
            })
        })
        .collect())
}

/// G07–G08: Seçili paketleri ve öğeleri Akış'a ekler; arşiv parolasını yalnızca bellekte saklar.
#[tauri::command]
pub async fn grab_add_packages(
    m: State<'_, Mgr>,
    packages: Vec<GrabPackageSubmit>,
    start: bool,
    queue: Option<QueueId>,
) -> Result<GrabAddSummary, String> {
    let mut added = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();
    let default_dir = m.default_download_dir();

    for pkg in packages {
        let pkg_folder_name = akis_core::name::sanitize(&pkg.name);
        let base_dir = pkg.dir.clone().unwrap_or_else(|| default_dir.clone());
        let pkg_dir = if pkg.use_category_folders {
            None
        } else if let Some(sub) = &pkg_folder_name {
            Some(base_dir.join(sub))
        } else {
            Some(base_dir.clone())
        };
        if let Some(d) = &pkg.dir {
            let _ = m.remember_recent(None, Some(d.as_path()));
        }
        let pass = pkg
            .archive_password
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        for item in pkg.items {
            let req = AddRequest {
                hold: false,
                adopt: None,
                url: item.url.clone(),
                dir: pkg_dir.clone(),
                name: item.name.filter(|s| !s.trim().is_empty()),
                connections: None,
                expected_sha256: item.sha256.filter(|s| !s.trim().is_empty()),
                settings: DownloadSettings::default(),
                queue: !start,
                queue_id: queue,
                category: None,
                note: (!pkg.name.trim().is_empty()).then(|| pkg.name.clone()),
                on_duplicate: None,
            };
            match m.add(req) {
                Ok(rec) => {
                    added += 1;
                    if pkg.extract_after || pass.is_some() {
                        archive_hints().lock().unwrap().insert(
                            rec.id,
                            PackageArchiveHint {
                                package_name: pkg.name.clone(),
                                password: pass.clone(),
                                extract_after: pkg.extract_after,
                                trash_archives: pkg.trash_archives,
                            },
                        );
                    }
                }
                Err(ManagerError::Duplicate(_)) => skipped += 1,
                Err(e) => errors.push(format!("{}: {e}", item.url)),
            }
        }
    }

    Ok(GrabAddSummary {
        added,
        skipped,
        errors,
    })
}

/// "Panoyu izle" açıkken panoya yeni kopyalanan dosya bağlantılarını arayüze bildirir.
pub fn watch_clipboard(app: AppHandle) {
    std::thread::Builder::new()
        .name("akis-pano".into())
        .spawn(move || {
            let mut last: Option<String> = None;
            let mut board: Option<arboard::Clipboard> = None;
            loop {
                std::thread::sleep(Duration::from_millis(1200));
                let Some(m) = app.try_state::<Mgr>() else {
                    continue;
                };
                if !m.preferences().watch_clipboard {
                    // Kapalıyken pano hiç okunmaz; açılınca o anki içerik yeni sayılmaz.
                    last = None;
                    board = None;
                    continue;
                }
                if board.is_none() {
                    board = arboard::Clipboard::new().ok();
                }
                let Some(text) = board.as_mut().and_then(|b| b.get_text().ok()) else {
                    continue;
                };
                let first = last.is_none();
                if last.as_deref() == Some(text.as_str()) {
                    continue;
                }
                last = Some(text.clone());
                if first {
                    continue;
                }
                let found = m.clipboard_links(&text);
                if !found.is_empty() {
                    let _ = app.emit(
                        EVENT,
                        serde_json::json!({ "kind": "clipboard", "links": found }),
                    );
                }
            }
        })
        .expect("pano iş parçacığı");
}
