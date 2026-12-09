//! Güncelleme denetimi ve kurulumu (P06), `tauri-plugin-updater` ile.
//!
//! - Güncelleme adresi ve Ed25519 (minisign) açık anahtarı `plugins.updater` ayarındadır; yayın
//!   derlemesinde `--config` ile verilir ve ikiliye gömülür, çalışırken değiştirilemez. Depodaki
//!   ayarda ikisi de boştur: o zaman güncelleme bu derlemede kapalıdır ve Akış ağa çıkmaz.
//! - Denetim açılıştan kısa süre sonra ve çalışırken günde bir yapılır; Genel → "Güncellemeleri
//!   denetle" ile kapatılır. İmzası doğrulanmayan ya da imzadaki sürümü duyurulan sürümle
//!   eşleşmeyen paket kurulmaz (`requireSignedVersion`).
//! - Kurulum yalnızca güncelleyicinin yerinde değiştirebildiği kopyalarda yapılır: macOS'ta
//!   yazılabilir klasördeki `.app`, Windows'ta NSIS kurulumu, Linux'ta AppImage. Taşınabilir kip,
//!   zip / `tar.gz` kopyası, Linux paket yöneticileri (dpkg, rpm, Flatpak, Snap) ve DMG'den ya da
//!   geçici yoldan çalışma için kullanıcıya ne yapacağı söylenir.
//! - Kurulumdan sonra yeniden başlatılır: macOS'ta eski süreç çıkınca yeni sürüm önde açılır
//!   (`relaunch_in_front`), diğerlerinde `request_restart`.
//!
//! Bilinen sınır: AppImage güncellemesi bütün dosyayı indirir (zsync ile yalnızca değişen kısmı
//! indirme yok).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akis_core::net::Proxy;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Error as UpError, Update, UpdaterExt};

use crate::{EVENT, Mgr};

/// Açılıştan sonra ilk denetime kadar beklenir; başlangıcı yavaşlatmasın.
const FIRST_DELAY: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_secs(60 * 60);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// Bu derlemede güncelleme yok.
    Unavailable {
        reason: String,
    },
    Idle,
    Checking,
    Current {
        version: String,
        /// Unix zamanı (sn).
        checked_at: u64,
    },
    Available {
        version: String,
        current: String,
        notes: Option<String>,
        install: Install,
    },
    Downloading {
        version: String,
        done: u64,
        total: Option<u64>,
    },
    Restarting {
        version: String,
    },
    Failed {
        message: String,
    },
}

/// Bu kopya güncelleyiciyle yerinde değiştirilebilir mi?
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Install {
    Auto,
    Manual { reason: String },
}

pub struct Updates {
    status: Mutex<Status>,
    pending: Mutex<Option<Update>>,
    busy: AtomicBool,
    last_check: Mutex<Option<Instant>>,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            status: Mutex::new(Status::Idle),
            pending: Mutex::new(None),
            busy: AtomicBool::new(false),
            last_check: Mutex::new(None),
        }
    }
}

/// Derlemeye gömülü ayarda anahtar ve adres var mı?
fn configured(app: &AppHandle) -> Result<(), String> {
    let c = app.config().plugins.0.get("updater");
    let key = c
        .and_then(|c| c.get("pubkey"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let urls = c
        .and_then(|c| c.get("endpoints"))
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    if key.trim().is_empty() || !urls {
        return Err(
            "Bu derlemede güncelleme adresi ve imza anahtarı yok; yeni sürümleri elle indirin."
                .into(),
        );
    }
    Ok(())
}

fn set(app: &AppHandle, s: Status) {
    match &s {
        Status::Available { version, .. } => {
            log::info!(target: "akis::guncelleme", "{version} sürümü bulundu");
        }
        Status::Restarting { version } => {
            log::info!(target: "akis::guncelleme", "{version} kuruldu, yeniden başlatılıyor");
        }
        Status::Failed { message } => log::warn!(target: "akis::guncelleme", "{message}"),
        _ => {}
    }
    *app.state::<Updates>().status.lock().unwrap() = s.clone();
    let _ = app.emit(EVENT, serde_json::json!({ "kind": "update", "status": s }));
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Kullanıcıya gösterilecek Türkçe açıklama.
fn describe(e: &UpError) -> String {
    match e {
        UpError::Minisign(_)
        | UpError::SignatureUtf8(_)
        | UpError::Base64(_)
        | UpError::SignedVersionMismatch { .. }
        | UpError::MissingSignedVersion => {
            "Güncellemenin imzası doğrulanamadı; hiçbir şey kurulmadı.".into()
        }
        UpError::Reqwest(_) | UpError::Network(_) => {
            format!("Güncelleme sunucusuna ulaşılamadı: {e}")
        }
        UpError::ReleaseNotFound | UpError::Serialization(_) | UpError::Semver(_) => {
            "Güncelleme bilgisi okunamadı.".into()
        }
        UpError::TargetNotFound(_) | UpError::TargetsNotFound(_) => {
            "Bu sistem için güncelleme paketi yayımlanmamış.".into()
        }
        UpError::InsecureTransportProtocol => "Güncelleme adresi https değil; denetlenmedi.".into(),
        UpError::PreviousAppNotRestored(p) => format!(
            "Güncelleme kurulamadı ve önceki sürüm yerine konamadı; şurada duruyor: {}",
            p.display()
        ),
        UpError::AuthenticationFailed => "Yönetici izni verilmedi; güncelleme kurulmadı.".into(),
        _ => format!("Güncelleme başarısız: {e}"),
    }
}

/// Kurulum yönteminin belirlenmesi için toplanan bilgiler (saf karar `decide`'de).
#[derive(Debug, Default)]
struct Probe {
    os: &'static str,
    portable: bool,
    /// macOS: App Translocation.
    translocated: bool,
    /// macOS: `.app`'in bulunduğu klasöre yazılabiliyor.
    writable: bool,
    /// Windows: yanında NSIS kaldırıcısı var (kurulumla gelmiş).
    nsis: bool,
    /// Linux.
    appimage: bool,
    flatpak: bool,
    snap: bool,
    /// Linux: dosyanın sahibi paket yöneticisi (`dpkg`, `rpm`).
    package: Option<&'static str>,
}

fn decide(p: &Probe) -> Install {
    let manual = |r: &str| Install::Manual { reason: r.into() };
    if p.portable {
        return manual(
            "Taşınabilir kipte kendiliğinden kurulmaz: yeni taşınabilir paketi indirip programı değiştirin; akis-data klasörü kalır.",
        );
    }
    match p.os {
        "macos" if p.translocated || !p.writable => manual(
            "Akış salt okunur ya da geçici bir yerden çalışıyor (ör. DMG). Önce Uygulamalar klasörüne taşıyıp oradan açın.",
        ),
        "windows" if !p.nsis => {
            manual("Bu kopya kurulumla gelmedi (zip). Yeni sürümü indirip eskisinin yerine koyun.")
        }
        "linux" if p.appimage => Install::Auto,
        "linux" if p.flatpak => manual(
            "Akış Flatpak ile kurulmuş: Yazılım Merkezi'nden ya da `flatpak update` ile güncelleyin.",
        ),
        "linux" if p.snap => manual("Akış Snap ile kurulmuş: `snap refresh` ile güncelleyin."),
        "linux" => match p.package {
            Some("dpkg") => manual(
                "Akış .deb paketiyle kurulmuş: yeni .deb paketini paket yöneticinizle (ör. `sudo apt install ./Akis-….deb`) kurun.",
            ),
            Some("rpm") => manual(
                "Akış .rpm paketiyle kurulmuş: yeni .rpm paketini paket yöneticinizle (ör. `sudo dnf install ./Akis-….rpm`) kurun.",
            ),
            _ => manual(
                "Bu kopya arşivden açılmış (tar.gz). Yeni sürümü indirip eskisinin yerine koyun.",
            ),
        },
        _ => Install::Auto,
    }
}

/// `X.app/Contents/MacOS/akis-desktop` → `X.app`'in bulunduğu klasör.
fn bundle_parent(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.parent()?.parent()?.parent()?.to_path_buf())
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".akis-yazma-denemesi-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(target_os = "linux")]
fn package_owner(exe: &Path) -> Option<&'static str> {
    use std::process::{Command, Stdio};
    let owns = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .arg(exe)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if owns("dpkg-query", &["-S"]) {
        Some("dpkg")
    } else if owns("rpm", &["-qf"]) {
        Some("rpm")
    } else {
        None
    }
}

fn install_mode() -> Install {
    let exe = std::env::current_exe().unwrap_or_default();
    #[allow(unused_mut)]
    let mut p = Probe {
        os: std::env::consts::OS,
        portable: crate::portable::dir().is_some(),
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    {
        p.translocated = crate::portable::translocated();
        p.writable = bundle_parent(&exe).is_some_and(|d| writable(&d));
    }
    #[cfg(windows)]
    {
        p.nsis = exe.with_file_name("uninstall.exe").is_file();
    }
    #[cfg(target_os = "linux")]
    {
        p.appimage = std::env::var_os("APPIMAGE").is_some();
        p.flatpak = Path::new("/.flatpak-info").exists();
        p.snap = std::env::var_os("SNAP").is_some();
        if !(p.appimage || p.flatpak || p.snap) {
            p.package = package_owner(&exe);
        }
    }
    let _ = (&exe, bundle_parent, writable);
    decide(&p)
}

/// Güncelleme isteği Akış'ın elle girilmiş proxy'sinden geçer; "Proxy yok" seçiliyse doğrudan.
pub(crate) fn proxy(app: &AppHandle) -> Option<Option<tauri::Url>> {
    let m = app.try_state::<Mgr>()?;
    match m.network().config().proxy.clone() {
        Proxy::None => Some(None),
        Proxy::Manual { url } => tauri::Url::parse(&url).ok().map(Some),
        Proxy::System => None,
    }
}

async fn find(app: &AppHandle) -> Result<Option<Update>, String> {
    configured(app)?;
    let mut b = app.updater_builder().timeout(Duration::from_secs(60));
    match proxy(app) {
        Some(Some(p)) => b = b.proxy(p),
        Some(None) => b = b.no_proxy(),
        None => {}
    }
    let u = b.build().map_err(|e| describe(&e))?;
    u.check().await.map_err(|e| describe(&e))
}

/// Denetler; sonucu durum olarak yayımlar. Başka bir denetim ya da kurulum sürüyorsa bekletmez.
pub async fn check(app: &AppHandle) -> Status {
    let st = app.state::<Updates>();
    if st.busy.swap(true, Ordering::AcqRel) {
        return st.status.lock().unwrap().clone();
    }
    set(app, Status::Checking);
    *st.last_check.lock().unwrap() = Some(Instant::now());
    let s = match find(app).await {
        Ok(Some(u)) => {
            let s = Status::Available {
                version: u.version.clone(),
                current: u.current_version.clone(),
                notes: u.body.clone().filter(|b| !b.trim().is_empty()),
                install: install_mode(),
            };
            *st.pending.lock().unwrap() = Some(u);
            s
        }
        Ok(None) => Status::Current {
            version: app.package_info().version.to_string(),
            checked_at: now(),
        },
        Err(message) => match configured(app) {
            Err(reason) => Status::Unavailable { reason },
            Ok(_) => Status::Failed { message },
        },
    };
    set(app, s.clone());
    st.busy.store(false, Ordering::Release);
    s
}

async fn install(app: &AppHandle) -> Result<(), String> {
    let st = app.state::<Updates>();
    let Some(u) = st.pending.lock().unwrap().clone() else {
        return Err("Kurulacak güncelleme yok; önce denetleyin.".into());
    };
    if let Install::Manual { reason } = install_mode() {
        return Err(reason);
    }
    let version = u.version.clone();
    set(
        app,
        Status::Downloading {
            version: version.clone(),
            done: 0,
            total: None,
        },
    );
    let mut done = 0u64;
    let mut shown = Instant::now();
    let bytes = u
        .download(
            |n, total| {
                done += n as u64;
                if shown.elapsed() >= Duration::from_millis(200) {
                    shown = Instant::now();
                    set(
                        app,
                        Status::Downloading {
                            version: version.clone(),
                            done,
                            total,
                        },
                    );
                }
            },
            || {},
        )
        .await
        .map_err(|e| describe(&e))?;
    // `install` imzayı (ve imzadaki sürümü) doğrular, sonra yerinde değiştirir.
    let u2 = u.clone();
    tauri::async_runtime::spawn_blocking(move || u2.install(bytes))
        .await
        .map_err(|e| format!("Güncelleme başarısız: {e}"))?
        .map_err(|e| describe(&e))?;
    st.pending.lock().unwrap().take();
    set(app, Status::Restarting { version });
    restart(app);
    Ok(())
}

/// Akış'ı yeniden başlatır; macOS'ta yeni süreç önde açılır.
pub(crate) fn restart(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if relaunch_in_front() {
        app.exit(0);
        return;
    }
    app.request_restart();
}

/// macOS: Tauri'nin yeniden başlatması yeni sürümü arka planda (`open -g`) açar; pencere başka
/// pencerelerin altında kalır. Kullanıcı güncellemeyi kendisi istediği için yeni sürüm önde
/// açılır: eski süreç tamamen çıkınca (tek örnek kilidi bırakılınca) `open -n` çalışır.
#[cfg(target_os = "macos")]
fn relaunch_in_front() -> bool {
    use std::process::{Command, Stdio};
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(bundle) = exe.parent().and_then(Path::parent).and_then(Path::parent) else {
        return false;
    };
    if bundle.extension().is_none_or(|e| e != "app") {
        return false;
    }
    Command::new("/bin/sh")
        .arg("-c")
        .arg(r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open -n "$2""#)
        .arg("akis-yeniden-ac")
        .arg(std::process::id().to_string())
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// Açılıştan sonra ve çalışırken günde bir denetler (tercih açıksa).
pub fn spawn(app: AppHandle) {
    if configured(&app).is_err() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_DELAY).await;
        loop {
            let on = app
                .try_state::<Mgr>()
                .is_some_and(|m| m.preferences().check_updates);
            let due = app
                .state::<Updates>()
                .last_check
                .lock()
                .unwrap()
                .is_none_or(|t| t.elapsed() >= EVERY);
            if on && due {
                check(&app).await;
            }
            tokio::time::sleep(TICK).await;
        }
    });
}

#[tauri::command]
pub fn update_status(app: AppHandle, st: State<'_, Updates>) -> Status {
    match configured(&app) {
        Err(reason) => Status::Unavailable { reason },
        Ok(()) => st.status.lock().unwrap().clone(),
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Status {
    check(&app).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let st = app.state::<Updates>();
    if st.busy.swap(true, Ordering::AcqRel) {
        return Err("Başka bir güncelleme işlemi sürüyor.".into());
    }
    let r = install(&app).await;
    if let Err(message) = &r {
        set(
            &app,
            Status::Failed {
                message: message.clone(),
            },
        );
    }
    app.state::<Updates>().busy.store(false, Ordering::Release);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(os: &'static str) -> Probe {
        Probe {
            os,
            ..Default::default()
        }
    }

    #[test]
    fn install_mode_follows_how_akis_was_installed() {
        let manual = |p: &Probe| matches!(decide(p), Install::Manual { .. });
        // macOS: yazılabilir klasörde kendiliğinden; DMG / geçici yol elle.
        let mut p = probe("macos");
        p.writable = true;
        assert_eq!(decide(&p), Install::Auto);
        p.translocated = true;
        assert!(manual(&p));
        assert!(manual(&probe("macos")));
        // Windows: NSIS kurulumu kendiliğinden, zip elle.
        let mut p = probe("windows");
        assert!(manual(&p));
        p.nsis = true;
        assert_eq!(decide(&p), Install::Auto);
        // Taşınabilir kip her zaman elle.
        p.portable = true;
        assert!(manual(&p));
        // Linux: AppImage kendiliğinden; paket yöneticileri ve arşiv elle.
        let mut p = probe("linux");
        p.appimage = true;
        assert_eq!(decide(&p), Install::Auto);
        for (flatpak, snap, package, word) in [
            (true, false, None, "Flatpak"),
            (false, true, None, "snap refresh"),
            (false, false, Some("dpkg"), ".deb"),
            (false, false, Some("rpm"), ".rpm"),
            (false, false, None, "tar.gz"),
        ] {
            let p = Probe {
                os: "linux",
                flatpak,
                snap,
                package,
                ..Default::default()
            };
            match decide(&p) {
                Install::Manual { reason } => assert!(reason.contains(word), "{reason}"),
                Install::Auto => panic!("{word} kendiliğinden kurulmamalı"),
            }
        }
    }

    #[test]
    fn signature_errors_are_reported_as_such() {
        let e = UpError::MissingSignedVersion;
        assert!(describe(&e).contains("imzası doğrulanamadı"));
        let e = UpError::SignedVersionMismatch {
            signed: "0.8.0".into(),
            announced: "0.9.0".into(),
        };
        assert!(describe(&e).contains("imzası doğrulanamadı"));
    }

    #[test]
    fn bundle_parent_is_next_to_the_app() {
        assert_eq!(
            bundle_parent(Path::new(
                "/Applications/Akış.app/Contents/MacOS/akis-desktop"
            )),
            Some(PathBuf::from("/Applications"))
        );
    }
}
