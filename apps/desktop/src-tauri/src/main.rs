//! Akış masaüstü kabuğu: arayüz ile `akis_core::Manager` arasındaki ince köprü.
//! Kalıcı durumu çekirdek yönetir; arayüze tek olay kanalı (`akis://event`) açılır.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adding;
mod appearance;
mod archive;
mod automation;
mod browsers;
mod cnl;
mod crash;
mod done;
mod drop_target;
mod explain;
mod extension;
mod extract_ui;
mod files;
mod fullscreen;
mod hotkey;
mod ipc;
mod lang;
mod login;
#[cfg(target_os = "macos")]
mod menu;
mod mini;
mod nmhost;
mod notify;
mod panel;
mod park;
mod perf;
mod pipeline_ui;
mod player;
mod portable;
mod preview;
mod progress;
mod remote_ui;
mod render;
mod setup;
mod shell;
mod sounds;
mod switches;
mod theme;
mod torrent_ui;
mod transfer;
mod update;
mod video_ui;
mod wake;
mod winstate;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akis_core::net::{CertCheck, TestReport};
use akis_core::{
    AddRequest, Category, DownloadId, DownloadSettings, DuplicatePolicy, HostProfile, MAIN_QUEUE,
    Manager, ManagerError, Network, NetworkConfig, Preferences, Queue, QueueId, Record, Schedule,
    SiteRule, Store,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager as _, State};
use tokio::sync::broadcast::error::RecvError;

pub(crate) const EVENT: &str = "akis://event";

pub(crate) type Mgr = Arc<Manager>;

/// Onay bekleyen dış komut (IDM `/d` sessiz değilken): arayüz ekleme alanını doldurur.
#[derive(Debug, Clone, Serialize)]
struct Prefill {
    url: String,
    dir: Option<PathBuf>,
    name: Option<String>,
    queue: bool,
}

#[derive(Default)]
struct Pending(Mutex<Option<Prefill>>);

#[derive(Debug, Deserialize)]
struct AddArgs {
    url: String,
    dir: Option<PathBuf>,
    name: Option<String>,
    connections: Option<usize>,
    sha256: Option<String>,
    #[serde(default)]
    settings: DownloadSettings,
    #[serde(default)]
    queue: bool,
    queue_id: Option<QueueId>,
    category: Option<String>,
    note: Option<String>,
    on_duplicate: Option<DuplicatePolicy>,
}

/// Ekleme hatası: yinelenen bağlantıda arayüz var olan kaydı görüp karar versin (A13).
#[derive(Debug, Serialize)]
struct AddError {
    message: String,
    duplicate: Option<Box<Record>>,
}

pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Varsayılan indirme klasörü; `AKIS_DOWNLOADS` verilmişse o (testler, `AKIS_DB` gibi), taşınabilir
/// kipte programın yanındaki veri klasörü (P04), sonra ilk açılışta seçilen klasör, en son sistemin
/// İndirilenler klasörü.
fn downloads_dir(app: &AppHandle) -> PathBuf {
    std::env::var_os("AKIS_DOWNLOADS")
        .map(PathBuf::from)
        .or_else(portable::downloads)
        .or_else(setup::saved_download_dir)
        .or_else(|| app.path().download_dir().ok())
        .unwrap_or_else(std::env::temp_dir)
}

#[tauri::command]
fn default_download_dir(app: AppHandle) -> PathBuf {
    downloads_dir(&app)
}

// `async`: her biten dosyanın yerinde durup durmadığına bakar; uyuyan bir diskte bu sürer.
#[tauri::command(async)]
fn list_downloads(
    m: State<'_, Mgr>,
    after: Option<(i64, i64)>,
    limit: Option<usize>,
) -> Result<Vec<Record>, String> {
    // Arayüz sayfa sayfa ister: 10.000 kaydı tek yanıtta göndermek çekirdekte geride ~17 MB
    // parçalı yığın bırakıyordu (docs/PERF.md).
    match limit {
        Some(n) => m.list_page(after, n),
        None => m.list(),
    }
    .map_err(err)
}

// Görev başlatan komutlar async: tokio çalışma zamanında koşmaları gerekir.
#[tauri::command]
async fn add_download(m: State<'_, Mgr>, req: AddArgs) -> Result<Record, AddError> {
    m.add(AddRequest {
        hold: false,
        adopt: None,
        url: req.url,
        dir: req.dir,
        name: req.name.filter(|n| !n.trim().is_empty()),
        connections: req.connections,
        expected_sha256: req.sha256,
        settings: req.settings,
        queue: req.queue,
        queue_id: req.queue_id,
        category: req.category,
        note: req.note,
        on_duplicate: req.on_duplicate,
    })
    .map_err(|e| AddError {
        message: e.to_string(),
        duplicate: match e {
            ManagerError::Duplicate(r) => Some(r),
            _ => None,
        },
    })
}

#[tauri::command]
async fn resume_download(m: State<'_, Mgr>, id: DownloadId) -> Result<Record, String> {
    m.resume(id).map_err(err)
}

#[tauri::command]
async fn restart_download(m: State<'_, Mgr>, id: DownloadId) -> Result<Record, String> {
    m.restart(id).map_err(err)
}

#[tauri::command]
fn list_queues(m: State<'_, Mgr>) -> Result<Vec<Queue>, String> {
    m.queues().map_err(err)
}

#[tauri::command]
fn set_queue_schedule(m: State<'_, Mgr>, id: QueueId, schedule: Schedule) -> Result<Queue, String> {
    m.set_queue_schedule(id, schedule).map_err(err)
}

/// Bu sistemde hazırda bekletme sunulur mu (macOS'ta yok).
#[tauri::command]
fn can_hibernate() -> bool {
    akis_core::power::CAN_HIBERNATE
}

#[tauri::command]
fn create_queue(m: State<'_, Mgr>, name: String, max_active: usize) -> Result<Queue, String> {
    m.create_queue(&name, max_active).map_err(err)
}

#[tauri::command]
async fn update_queue(
    m: State<'_, Mgr>,
    id: QueueId,
    name: String,
    max_active: usize,
) -> Result<Queue, String> {
    m.update_queue(id, &name, max_active).map_err(err)
}

#[tauri::command]
fn delete_queue(m: State<'_, Mgr>, id: QueueId) -> Result<(), String> {
    m.delete_queue(id).map_err(err)
}

#[tauri::command]
async fn start_queue(m: State<'_, Mgr>, id: Option<QueueId>) -> Result<usize, String> {
    m.start_queue(id.unwrap_or(MAIN_QUEUE)).map_err(err)
}

#[tauri::command]
fn stop_queue(m: State<'_, Mgr>, id: QueueId) -> Result<usize, String> {
    m.stop_queue(id).map_err(err)
}

#[tauri::command]
async fn move_to_queue(
    m: State<'_, Mgr>,
    ids: Vec<DownloadId>,
    queue: Option<QueueId>,
) -> Result<(), String> {
    m.move_to_queue(&ids, queue).map_err(err)
}

#[tauri::command]
fn reorder_queue(m: State<'_, Mgr>, queue: QueueId, ids: Vec<DownloadId>) -> Result<(), String> {
    m.reorder_queue(queue, &ids).map_err(err)
}

#[tauri::command]
fn get_categories(m: State<'_, Mgr>) -> Vec<Category> {
    m.categories()
}

#[tauri::command]
fn set_categories(m: State<'_, Mgr>, list: Vec<Category>) -> Result<Vec<Category>, String> {
    m.set_categories(list).map_err(err)
}

#[tauri::command]
fn restore_categories(m: State<'_, Mgr>) -> Result<Vec<Category>, String> {
    m.restore_categories().map_err(err)
}

#[tauri::command]
fn set_category(
    m: State<'_, Mgr>,
    ids: Vec<DownloadId>,
    category: Option<String>,
) -> Result<(), String> {
    m.set_category(&ids, category.as_deref()).map_err(err)
}

#[tauri::command]
fn set_note(m: State<'_, Mgr>, id: DownloadId, note: Option<String>) -> Result<Record, String> {
    m.set_note(id, note.as_deref()).map_err(err)
}

/// Geri alınabilir silme (süre dolunca bitmiş dosya istenirse çöpe gider).
#[tauri::command]
async fn delete_downloads(
    m: State<'_, Mgr>,
    ids: Vec<DownloadId>,
    with_file: bool,
) -> Result<usize, String> {
    m.delete(&ids, with_file).map_err(err)
}

#[tauri::command]
fn undo_delete(m: State<'_, Mgr>, ids: Vec<DownloadId>) -> Result<Vec<Record>, String> {
    m.undo_delete(&ids).map_err(err)
}

#[tauri::command]
async fn delete_missing(m: State<'_, Mgr>) -> Result<Vec<DownloadId>, String> {
    m.delete_missing().map_err(err)
}

#[tauri::command]
fn undo_window_ms(m: State<'_, Mgr>) -> u64 {
    m.undo_window().as_millis() as u64
}

#[tauri::command]
fn pause_all(m: State<'_, Mgr>) -> usize {
    m.pause_all()
}

/// Bitmiş dosyayı varsayılan uygulamasıyla açar.
#[tauri::command]
fn open_file(app: tauri::AppHandle, path: PathBuf) -> Result<(), String> {
    open_path(&path, lang::is_en(&app))
}

pub(crate) fn open_path(path: &std::path::Path, en: bool) -> Result<(), String> {
    // Galeri bir klasördür.
    if !path.exists() {
        return Err(lang::t(
            en,
            "Dosya bulunamadı; taşınmış veya silinmiş olabilir.",
            "File not found; it may have been moved or deleted.",
        )
        .into());
    }
    if akis_core::safety::is_dangerous(path) {
        return Err(pipeline_ui::danger_text(en).into());
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).status();
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(path).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(path).status();
    let r = r.map_err(err)?;
    // `explorer` başarıda da sıfırdan farklı döner; yalnızca diğerlerinin sonucuna bakılır.
    if !cfg!(windows) && !r.success() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if player::is_unplayable_media(&name) {
            return Err(player::needs_player(&name, en));
        }
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        let ext = ext.to_uppercase();
        return Err(if en {
            format!("No app on this computer can open this file ({ext}).")
        } else {
            format!("Bu bilgisayarda bu dosyayı ({ext}) açacak bir uygulama yok.")
        });
    }
    Ok(())
}

/// Süresi dolan bağlantının yerine yeni adres; aynı dosya olduğu denetlenir.
#[tauri::command]
async fn refresh_link(m: State<'_, Mgr>, id: DownloadId, url: String) -> Result<Record, String> {
    let m = m.inner().clone();
    m.refresh_link(id, &url).await.map_err(err)
}

#[tauri::command]
fn update_download_settings(
    m: State<'_, Mgr>,
    id: DownloadId,
    settings: DownloadSettings,
) -> Result<Record, String> {
    m.update_settings(id, settings).map_err(err)
}

#[tauri::command]
fn pause_download(m: State<'_, Mgr>, id: DownloadId) -> bool {
    m.pause(id)
}

/// Sonu olmayan akışı durdurup gelen kısmı dosya olarak saklar (C02).
#[tauri::command]
fn stop_and_keep(m: State<'_, Mgr>, id: DownloadId) -> bool {
    m.stop_and_keep(id)
}

#[tauri::command]
fn remove_download(m: State<'_, Mgr>, id: DownloadId, delete_partial: bool) -> Result<(), String> {
    m.remove(id, delete_partial).map_err(err)
}

#[tauri::command]
fn get_site_rules(m: State<'_, Mgr>) -> Vec<SiteRule> {
    m.site_rules()
}

#[tauri::command]
fn set_site_rules(m: State<'_, Mgr>, rules: Vec<SiteRule>) -> Result<(), String> {
    m.set_site_rules(rules).map_err(err)
}

#[tauri::command]
fn get_preferences(m: State<'_, Mgr>) -> Preferences {
    m.preferences()
}

#[tauri::command]
fn set_preferences(
    app: AppHandle,
    m: State<'_, Mgr>,
    mut prefs: Preferences,
) -> Result<(), String> {
    let prev = m.preferences();
    // Genel kısayol yalnızca `set_toggle_shortcut` ile değişir (önce sisteme kaydedilmeli).
    prefs.toggle_shortcut = prev.toggle_shortcut;
    let lang_changed = prefs.language != prev.language;
    m.set_preferences(prefs).map_err(err)?;
    if lang_changed {
        lang::apply(&app, m.inner());
    }
    Ok(())
}

#[tauri::command]
fn list_hosts(m: State<'_, Mgr>) -> Result<Vec<HostProfile>, String> {
    m.hosts().map_err(err)
}

#[tauri::command]
fn forget_host(m: State<'_, Mgr>, host: String) -> Result<bool, String> {
    m.forget_host(&host).map_err(err)
}

/// Sitenin sertifikasını gösterir (geçerliyse de); onay penceresi parmak izini buradan alır.
#[tauri::command]
async fn check_certificate(m: State<'_, Mgr>, url: String) -> Result<CertCheck, String> {
    let n = m.network();
    akis_core::net::certificate(&n, &url).await
}

/// Sunucunun yeri (C03): ülke, uzaklık, yerel ağ, proxy, CDN. Yalnızca TCP bağlantısı açılır.
#[tauri::command]
async fn server_location(
    m: State<'_, Mgr>,
    id: i64,
) -> Result<akis_core::geo::ServerLocation, String> {
    m.server_location(id).await.map_err(err)
}

/// Kullanıcı onayladı: yalnızca bu parmak izi, yalnızca bu site için.
#[tauri::command]
fn trust_certificate(m: State<'_, Mgr>, host: String, sha256: String) -> Result<(), String> {
    m.trust_certificate(&host, &sha256).map_err(err)
}

/// Hata kartındaki "Bu siteye izin ver": yalnızca bu sitede şifresiz HTTP (site kuralı).
#[tauri::command]
fn allow_http_site(m: State<'_, Mgr>, host: String) -> Result<(), String> {
    m.allow_http_site(&host).map_err(err)
}

/// Her adres için şifresiz HTTP kullanılabilir mi (genel ayar ya da site kuralı).
#[tauri::command]
fn http_allowed(m: State<'_, Mgr>, urls: Vec<String>) -> Vec<bool> {
    urls.iter().map(|u| m.allow_http_for_str(u)).collect()
}

/// Arayüz açılırken bekleyen dış komutu alır (uygulama `/d` ile başlatıldıysa).
#[tauri::command]
fn take_pending(p: State<'_, Pending>) -> Option<Prefill> {
    p.0.lock().unwrap().take()
}

#[tauri::command]
fn get_network(m: State<'_, Mgr>) -> NetworkConfig {
    m.network().config().clone()
}

#[tauri::command]
fn set_network(m: State<'_, Mgr>, cfg: NetworkConfig) -> Result<(), String> {
    m.set_network(cfg).map_err(err)
}

/// Kaydetmeden önce deneme: verilen ayarla tek istek.
#[tauri::command]
async fn test_network(cfg: NetworkConfig) -> Result<TestReport, String> {
    let n = Network::new(cfg).map_err(err)?;
    akis_core::net::test(&n, akis_core::net::TEST_URL).await
}

#[tauri::command]
fn list_interfaces() -> Vec<String> {
    akis_core::net::interfaces()
}

/// Dosyayı sistem dosya yöneticisinde seçili gösterir. Yalnızca var olan dosya kabul edilir.
#[tauri::command]
fn reveal_in_folder(path: PathBuf) -> Result<(), String> {
    // Galeri bir klasördür.
    if !path.exists() {
        return Err("Dosya bulunamadı; taşınmış veya silinmiş olabilir.".into());
    }
    reveal(&path).map_err(err)
}

/// Dosyayı klasöründe seçili gösterir.
pub(crate) fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .status();
    #[cfg(windows)]
    let r = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open")
        .arg(path.parent().unwrap_or(path))
        .status();
    r.map(|_| ())
}

/// Dış komutu yürütür: ilk açılışta da, çalışan örneğe gelen komutta da.
fn run_command(app: &AppHandle, cmd: switches::Command, first_launch: bool) {
    let m: Mgr = app.state::<Mgr>().inner().clone();
    let window = app.get_webview_window("main");
    if cmd.exit {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            // Sürenler duraklatılır; açılışta kaldıkları yerden sürdürülebilir.
            m.pause_all();
            m.wait_idle(Duration::from_secs(5)).await;
            app.exit(0);
        });
        return;
    }
    if let Some(url) = cmd.url {
        if cmd.silent {
            let req = AddRequest {
                url,
                dir: cmd.dir,
                name: cmd.name,
                queue: cmd.queue,
                ..Default::default()
            };
            let m2 = m.clone();
            let app2 = app.clone();
            tauri::async_runtime::spawn(async move {
                let p = Prefill {
                    url: req.url.clone(),
                    dir: req.dir.clone(),
                    name: req.name.clone(),
                    queue: req.queue,
                };
                match m2.add(req) {
                    Ok(_) => {}
                    // Sessiz eklemede bile aynı dosya sorulmadan ikinci kez inmez.
                    Err(ManagerError::Duplicate(_)) => {
                        *app2.state::<Pending>().0.lock().unwrap() = Some(p.clone());
                        let _ = app2.emit(
                            EVENT,
                            serde_json::json!({ "kind": "prefill", "request": p }),
                        );
                    }
                    Err(e) => {
                        let _ = app2.emit(
                            EVENT,
                            serde_json::json!({ "kind": "notice", "text": e.to_string() }),
                        );
                    }
                }
            });
        } else {
            let p = Prefill {
                url,
                dir: cmd.dir,
                name: cmd.name,
                queue: cmd.queue,
            };
            // Arayüz henüz yüklenmediyse açılınca alır; yüklendiyse olayla gelir.
            *app.state::<Pending>().0.lock().unwrap() = Some(p.clone());
            let _ = app.emit(
                EVENT,
                serde_json::json!({ "kind": "prefill", "request": p }),
            );
        }
    }
    if cmd.start_queue {
        let m2 = m.clone();
        tauri::async_runtime::spawn(async move {
            let _ = m2.start_queue(MAIN_QUEUE);
        });
    }
    if cmd.startup {
        // Çalışan örnek olduğu gibi kalır. İlk açılışta pencere gösterilmez: menü çubuğunda
        // sürme açıksa gizli kalır (P01), değilse Dock'ta simge durumunda bekler.
        if first_launch && let Some(w) = window {
            let tray = m.preferences().close_to_tray;
            log::info!(
                target: "akis",
                "/startup ile açılış: pencere {}",
                if tray { "gizli (menü çubuğunda)" } else { "Dock'ta simge durumunda" }
            );
            if tray {
                // Gizli kalır; "Dock simgesini gizle" açıksa Dock'ta da görünmez.
                shell::hide_main(app);
            } else {
                let _ = w.show();
                let _ = w.minimize();
            }
        }
    } else {
        // Park edilmiş pencere de yeniden kurulup öne gelir.
        shell::show_main(app);
    }
}

/// Günlüğe yalnızca durum değişimleri yazılır: indirme numarası, durum ve hata kodu (adres ve
/// dosya adı yazılmaz).
fn log_event(
    e: &akis_core::manager::Event,
    seen: &mut std::collections::HashMap<i64, akis_core::state::Status>,
) {
    use akis_core::manager::Event;
    match e {
        Event::Updated { record: r } if seen.insert(r.id, r.status) != Some(r.status) => {
            let code = r
                .error_code
                .map(|c| format!(" ({c:?})"))
                .unwrap_or_default();
            log::info!(target: "akis::indirme", "#{} {:?}{code}", r.id, r.status);
        }
        Event::Removed { id } => {
            seen.remove(id);
            log::info!(target: "akis::indirme", "#{id} kaldırıldı");
        }
        Event::QueueDone { id, launched, .. } => {
            log::info!(target: "akis::kuyruk", "kuyruk {id} bitti ({launched} indirme)");
        }
        _ => {}
    }
}

fn main() {
    // Çökme izleyicisi aynı programdır; Tauri hiç başlatılmaz (P07).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(crash::SWITCH) {
        std::process::exit(crash::monitor_main(&args[2..]));
    }
    // Tarayıcı Native Messaging köprüsü (M3): Tauri / WebView hiç kurulmaz.
    if args.get(1).map(String::as_str) == Some(nmhost::SWITCH) {
        std::process::exit(nmhost::main(&args[2..]));
    }
    perf::mark("main");
    crash::main_stack::remember();
    portable::prepare();
    // WebView kurulmadan, başka iş parçacığı yokken (Linux'ta ortam değişkenleri) (P08).
    render::prepare();
    let mut cmd = match switches::parse(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("akis-desktop: {e}");
            std::process::exit(2);
        }
    };
    if cmd.self_check {
        // Pencere açmadan ve veri klasörüne dokunmadan.
        let r = switches::self_check();
        println!("{}", r.line);
        std::process::exit(r.code);
    }
    // Safari uzantısının sessiz açma isteği; açık bir komut varsa o geçerlidir.
    if extension::take_quiet_launch() && cmd.is_empty() {
        cmd.startup = true;
    }
    // Profil açılışı ile web görünümünün kurulması birbirini beklemez.
    // İndirme kurtarma ve yöneticiyi başlatma tek örnek denetiminden sonra yapılır.
    #[cfg(any(target_os = "macos", windows))]
    let opening = akis_core::default_db_path().and_then(|path| {
        std::thread::Builder::new()
            .name("akis-profile".into())
            .spawn(move || {
                let result = Store::open(&path);
                perf::mark("profile-ready");
                result
            })
            .ok()
    });
    tauri::Builder::default()
        // Akış zaten çalışıyorsa komut ona gider; bu süreç hemen kapanır.
        .plugin(tauri_plugin_single_instance::init(
            |app, argv, _cwd| match switches::parse(argv.into_iter().skip(1)) {
                Ok(c) => run_command(app, c, false),
                Err(e) => {
                    let _ = app.emit(EVENT, serde_json::json!({ "kind": "notice", "text": e }));
                }
            },
        ))
        // Yalnızca ilk örnekte: çizilmeden biten açılışları sayar (P08).
        .plugin(render::plugin())
        .plugin(tauri_plugin_notification::init())
        .plugin(hotkey::plugin())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Pending::default())
        .manage(shell::Shell::default())
        .manage(panel::PanelState::default())
        .manage(park::Park::default())
        .manage(update::Updates::default())
        .setup(move |app| {
            // Yalnızca ilk örnek buraya gelir: ikinci örnek komutunu iletip kapanır.
            crash::start();
            crash::watch(app.handle());
            render::log_mode();
            // Pencere gösterilmeden eski yerine konur (P11).
            winstate::restore(app.handle());
            // Renk kipi ve arayüz boyutu pencere görünmeden uygulanır (O01).
            appearance::restore(app.handle());
            // "İndirme tamamlandı" penceresinin ayarı (C05).
            done::restore(app.handle());
            // İlerleme penceresinin ayarı (C01).
            progress::restore(app.handle());
            // Yüzen bırakma hedefi penceresi (A10).
            drop_target::restore(app.handle());
            // Mini pencere (P01).
            mini::restore(app.handle());
            // Tarayıcı entegrasyonu ayarları (M3; hiçbir tarayıcıya sorulmadan yazılmaz).
            browsers::restore(app.handle());
            cnl::restore(app.handle());
            extract_ui::restore(app.handle());
            perf::mark("profile-needed");
            #[cfg(any(target_os = "macos", windows))]
            let opened = match opening {
                Some(task) => task.join().map_err(|_| "Profil açma görevi başarısız")?,
                None => {
                    let path = akis_core::default_db_path()
                        .or_else(|| app.path().app_data_dir().ok().map(|d| d.join("akis.fjall")))
                        .ok_or("veritabanı konumu bulunamadı")?;
                    Store::open(&path)
                }
            };
            perf::mark("profile-joined");
            #[cfg(not(any(target_os = "macos", windows)))]
            let db = akis_core::default_db_path()
                .or_else(|| app.path().app_data_dir().ok().map(|d| d.join("akis.db")))
                .ok_or("veritabanı konumu bulunamadı")?;
            let downloads = downloads_dir(app.handle());
            #[cfg(not(any(target_os = "macos", windows)))]
            let opened = Store::open(&db);
            let store = opened.map_err(|e| match portable::dir() {
                Some(d) => format!(
                    "Taşınabilir veri klasörüne yazılamıyor ({}): {e}",
                    d.display()
                ),
                None => e.to_string(),
            })?;
            let manager = Manager::new(Arc::new(store), downloads)?;
            if portable::dir().is_some() {
                // Taşınabilir kipte parolalar bu bilgisayarın anahtar deposuna yazılmaz.
                manager.set_secret_store(Arc::new(akis_core::secrets::MemoryStore::default()));
            }
            // Sesler (O07): kuyrukların başlangıç durumu bilinmeli ki ilk başlatma sesi çalsın.
            sounds::restore(app.handle(), &manager.queues().unwrap_or_default());
            update::spawn(app.handle().clone());
            let mut rx = manager.subscribe();
            let handle = app.handle().clone();
            let m2 = manager.clone();
            tauri::async_runtime::spawn(async move {
                let mut seen = std::collections::HashMap::new();
                loop {
                    match rx.recv().await {
                        Ok(e) => {
                            log_event(&e, &mut seen);
                            shell::on_event(&handle, &m2, &e);
                            let _ = handle.emit(EVENT, e);
                        }
                        // Arayüz geride kaldıysa ilerleme olayları atlanır; durum olayları kayıttan yeniden okunur.
                        Err(RecvError::Lagged(_)) => {
                            let _ = handle.emit(EVENT, serde_json::json!({ "kind": "resync" }));
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
            });
            shell::install(app.handle(), &manager)?;
            shell::watch_minimize(app.handle());
            let p = manager.preferences();
            let en = lang::is_en_pref(p.language);
            // Yerelleştirilmiş macOS menü çubuğu ve Yardım menüsü (P12, O05).
            #[cfg(target_os = "macos")]
            match menu::build(app.handle(), &manager.queues().unwrap_or_default(), en) {
                Ok(m) => {
                    let _ = app.set_menu(m);
                    app.on_menu_event(|app, e| menu::on_event(app, e.id().as_ref()));
                }
                Err(e) => log::warn!(target: "akis", "menü kurulamadı: {e}"),
            }
            hotkey::install(app.handle(), &p);
            notify::init(
                app.handle(),
                p.notify_done || p.notify_failed || p.notify_queue,
                en,
            );
            // Zamanlayıcı: "açılışta başlat" kuyrukları ve saatli başlatma/durdurma (E03).
            let m3 = manager.clone();
            tauri::async_runtime::spawn(async move {
                m3.run_scheduler();
                // Seçili uzak PAC ve sistem PAC'ı açılışta yüklenir, saatte bir tazelenir (D01).
                m3.run_pac_keeper();
                // BitTorrent motoru: etkin torrent varken eşlere bağlanır, yoksa kapanır (K01–K08).
                m3.run_torrent_engine();
                // İzlenen klasöre atılan .torrent dosyaları (ayarda klasör seçiliyse).
                m3.run_torrent_watch();
            });
            // Akış'ın kurduğu yardımcı araçlar: ayarda açıksa açılıştan bir dakika sonra, günde en
            // çok bir kez resmî kaynaktan denetlenir (I11).
            let m_tools = manager.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                let _ = m_tools.auto_update_tools().await;
            });
            // Önceki oturumun önizleme kopyaları.
            manager.clear_previews();
            // Windows: uykudan uyandırma zamanlayıcısı süreçle bitti; kayıtlısı yeniden kurulur (E04).
            #[cfg(windows)]
            wake::restore(&manager);
            let m_auto = manager.clone();
            let m_remote = manager.clone();
            app.manage(manager);
            app.manage(video_ui::LiveRecorders::default());
            automation::restore(app.handle(), m_auto);
            remote_ui::restore(app.handle(), m_remote);
            // Güvenli yerel IPC sunucusu (M3, §10): 0600 Unix soketi / Windows named pipe.
            ipc::spawn(app.handle().clone());
            adding::watch_clipboard(app.handle().clone());
            // Pencere gizli yaratılır (tauri.conf.json); oturum açılışında (`/startup`) ve
            // `/exit`te hiç görünmesin diye burada açılır.
            if !cmd.startup && !cmd.exit {
                shell::show_main(app.handle());
                shell::guard_launch_minimize(app.handle());
                drop_target::maybe_reopen(app.handle());
                mini::maybe_reopen(app.handle());
            }
            perf::mark("setup");
            if !cmd.is_empty() {
                run_command(app.handle(), cmd.clone(), true);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            files::relocate_download,
            files::redownload,
            files::compute_checksums,
            files::verify_checksum,
            files::download_history,
            files::open_with,
            files::quick_look,
            preview::file_view,
            explain::explanations,
            explain::diagnose,
            explain::open_clock_settings,
            login::login_item,
            hotkey::set_toggle_shortcut,
            hotkey::toggle_shortcut_active,
            perf::perf_mode,
            perf::perf_mark,
            login::set_login_item,
            login::open_login_items_settings,
            preview::preview_download,
            preview::set_sequential,
            preview::drag_out,
            preview::title_bar_height,
            default_download_dir,
            list_downloads,
            add_download,
            resume_download,
            restart_download,
            start_queue,
            stop_queue,
            list_queues,
            set_queue_schedule,
            can_hibernate,
            shell::after_queue_pending,
            notify::notification_permission,
            notify::open_notification_settings,
            shell::cancel_after_queue,
            shell::run_after_queue_now,
            create_queue,
            update_queue,
            delete_queue,
            move_to_queue,
            reorder_queue,
            get_categories,
            set_categories,
            restore_categories,
            set_category,
            set_note,
            delete_downloads,
            undo_delete,
            delete_missing,
            undo_window_ms,
            pause_all,
            open_file,
            pipeline_ui::check_file,
            refresh_link,
            update_download_settings,
            pause_download,
            stop_and_keep,
            remove_download,
            reveal_in_folder,
            get_network,
            set_network,
            test_network,
            list_interfaces,
            get_site_rules,
            set_site_rules,
            get_preferences,
            set_preferences,
            list_hosts,
            forget_host,
            check_certificate,
            trust_certificate,
            allow_http_site,
            http_allowed,
            server_location,
            take_pending,
            adding::inspect_link,
            adding::check_target,
            adding::recent_items,
            adding::remember_recent,
            adding::clear_recent,
            adding::list_logins,
            adding::save_login,
            adding::forget_login,
            adding::s3_profile_get,
            adding::s3_profile_set,
            adding::s3_profile_clear,
            adding::extract_links,
            adding::expand_template,
            adding::add_many,
            adding::browser_user_agent,
            adding::pick_folder,
            archive::zip_list,
            archive::zip_extract,
            archive::cancel_zip,
            adding::import_list,
            adding::list_file_extensions,
            adding::read_list_file,
            adding::export_list,
            adding::clipboard_links,
            adding::clipboard_read,
            adding::clipboard_write,
            adding::grab_links,
            adding::check_grab_links,
            adding::grab_add_packages,
            adding::portable_vault_unlock,
            adding::debrid_accounts,
            adding::debrid_save,
            adding::debrid_set_enabled,
            adding::debrid_delete,
            adding::debrid_device_start,
            adding::debrid_device_poll,
            adding::debrid_open_auth_url,
            adding::debrid_send_magnet,
            adding::resolve_link,
            panel::panel_snapshot,
            panel::panel_hide,
            panel::panel_open_main,
            panel::panel_open_file,
            panel::panel_reveal,
            park::set_ui_busy,
            transfer::export_settings_file,
            transfer::copy_settings,
            transfer::pick_settings_file,
            transfer::paste_settings,
            transfer::import_settings,
            portable::portable_info,
            update::update_status,
            update::check_update,
            update::install_update,
            crash::crash_reports,
            crash::crash_report,
            crash::mark_crash_reports_seen,
            crash::delete_crash_report,
            crash::copy_crash_report,
            crash::reveal_crash_report,
            crash::reveal_logs,
            crash::problem_report,
            appearance::appearance,
            appearance::set_appearance,
            theme::themes_list,
            theme::theme_active,
            theme::theme_import_file,
            theme::theme_import_clipboard,
            theme::theme_export_file,
            theme::theme_copy,
            theme::theme_delete,
            done::done_items,
            done::done_close,
            done::done_focusable,
            done::done_pointer_inside,
            done::done_act,
            done::done_mute,
            done::done_enabled,
            done::set_done_enabled,
            sounds::sounds_get,
            sounds::sounds_set,
            sounds::sounds_pick,
            sounds::sounds_preview,
            progress::progress_open,
            progress::progress_close,
            progress::progress_snapshot,
            progress::progress_set_after,
            progress::progress_set_details,
            progress::progress_settings_get,
            progress::progress_settings_set,
            drop_target::drop_target_open,
            drop_target::drop_target_close,
            drop_target::drop_target_toggle,
            drop_target::drop_target_is_open,
            drop_target::drop_target_submit,
            drop_target::drop_target_take,
            mini::mini_toggle,
            mini::mini_close,
            mini::mini_is_open,
            mini::mini_snapshot,
            mini::mini_fit,
            browsers::browser_list,
            browsers::browser_config_get,
            browsers::browser_config_set,
            browsers::browser_install,
            browsers::browser_uninstall,
            browsers::browser_diagnose,
            browsers::browser_repair,
            browsers::browser_open_extensions,
            browsers::browser_reveal_extension,
            ipc::browser_inbox_take,
            cnl::cnl_status,
            cnl::cnl_set_enabled,
            cnl::cnl_pending,
            cnl::cnl_decide,
            cnl::cnl_remove_site,
            extract_ui::archive_settings_get,
            extract_ui::archive_settings_set,
            extract_ui::archive_detect_7zip,
            extract_ui::archive_pick_7zip,
            extract_ui::archive_extract_download,
            extract_ui::archive_test_download,
            extract_ui::archive_repair_zip,
            torrent_ui::torrent_list,
            torrent_ui::torrent_settings_get,
            torrent_ui::torrent_settings_set,
            torrent_ui::torrent_port_status,
            torrent_ui::torrent_add_magnet,
            torrent_ui::torrent_add_file,
            torrent_ui::torrent_pick_file,
            torrent_ui::torrent_pick_blocklist,
            torrent_ui::torrent_set_files,
            torrent_ui::torrent_set_file_priority,
            torrent_ui::torrent_watch_status,
            torrent_ui::torrent_pick_watch_dir,
            torrent_ui::torrent_rename_file,
            torrent_ui::torrent_recheck,
            torrent_ui::torrent_reannounce,
            torrent_ui::torrent_add_tracker,
            torrent_ui::torrent_set_sequential,
            torrent_ui::torrent_set_state,
            torrent_ui::torrent_delete,
            torrent_ui::torrent_copy_magnet,
            torrent_ui::torrent_parse_preview,
            torrent_ui::torrent_rss_state,
            torrent_ui::torrent_rss_save_feed,
            torrent_ui::torrent_rss_delete_feed,
            torrent_ui::torrent_rss_save_rule,
            torrent_ui::torrent_rss_delete_rule,
            torrent_ui::torrent_rss_poll,
            torrent_ui::torrent_stream_url,
            torrent_ui::torrent_watch,
            automation::automation_status,
            automation::automation_in_use,
            automation::automation_set_api,
            automation::automation_rotate_api_token,
            automation::automation_set_aria2,
            automation::automation_rotate_aria2_secret,
            automation::automation_schema_json,
            automation::automation_openapi_json,
            automation::automation_list_scoped_tokens,
            automation::automation_issue_scoped_token,
            automation::automation_revoke_scoped_token,
            video_ui::tools_present,
            video_ui::tools_inspect,
            video_ui::tools_config_get,
            video_ui::tools_config_set,
            video_ui::tools_pick_binary,
            video_ui::tools_pick_ytdlp_config,
            video_ui::tools_rollback,
            video_ui::tools_installing,
            video_ui::tools_update,
            video_ui::video_prefs_get,
            video_ui::video_prefs_set,
            video_ui::video_looks_like_url,
            video_ui::classify_url,
            video_ui::video_clip_estimate,
            video_ui::video_probe,
            video_ui::video_probe_playlist,
            video_ui::video_probe_cancel,
            video_ui::video_thumbnail,
            video_ui::video_add,
            video_ui::video_download_hls,
            video_ui::video_live_list,
            video_ui::video_live_start,
            video_ui::video_live_stop,
            video_ui::gallery_looks_like_url,
            video_ui::gallery_add,
            remote_ui::remote_status,
            remote_ui::remote_in_use,
            remote_ui::remote_set_config,
            remote_ui::remote_generate_code,
            remote_ui::remote_set_send_window,
            remote_ui::remote_unpair_device,
            remote_ui::remote_pair_peer,
            remote_ui::remote_remove_peer,
            remote_ui::remote_send_to_peer,
            pipeline_ui::pipeline_state,
            pipeline_ui::pipeline_save_rules,
            pipeline_ui::pipeline_save_channel,
            pipeline_ui::pipeline_delete_channel,
            pipeline_ui::pipeline_test_channel,
            pipeline_ui::pipeline_save_antivirus,
            pipeline_ui::pipeline_pick_scanner,
            pipeline_ui::pipeline_scan_download,
            pipeline_ui::pipeline_dry_run,
            pipeline_ui::integrity_find_duplicates,
            pipeline_ui::integrity_verify_sidecar,
            pipeline_ui::stats_summary,
            pipeline_ui::download_timeline,
            pipeline_ui::metered_status,
            pipeline_ui::metered_config_get,
            pipeline_ui::metered_config_set,
            pipeline_ui::video_download_subtitles_only,
            pipeline_ui::import_manager_file,
            pipeline_ui::sync_status,
            pipeline_ui::sync_export_encrypted,
            pipeline_ui::sync_import_encrypted,
            pipeline_ui::ecosystem_quick_look,
            pipeline_ui::ecosystem_set_finder_tag,
            pipeline_ui::throttle_config_get,
            pipeline_ui::throttle_config_set,
            pipeline_ui::throttle_set_download_limit,
            pipeline_ui::quota_status,
            pipeline_ui::network_detect_system_proxy,
            pipeline_ui::network_pick_pac_file,
            pipeline_ui::network_load_pac,
            pipeline_ui::priority_get_all,
            pipeline_ui::priority_set,
            pipeline_ui::plugins_snapshot,
            pipeline_ui::plugins_rollback,
            pipeline_ui::plugins_pick_bundle,
            pipeline_ui::plugins_install,
            pipeline_ui::plugins_set_enabled,
            pipeline_ui::plugins_remove,
            pipeline_ui::plugins_untrust,
            pipeline_ui::network_host_protocols,
            pipeline_ui::network_probe_protocol,
            pipeline_ui::power_plan_wake,
            pipeline_ui::power_list_wakes,
            wake::power_own_wakes,
            wake::power_schedule_wake,
            wake::power_cancel_wakes,
            crash::send_crash_report,
            render::render_ready,
            render::render_info,
            render::set_hardware_acceleration,
            render::restart_for_render,
            setup::setup_info,
            setup::setup_finish,
            setup::setup_set_download_dir,
            winstate::ui_state,
            winstate::set_ui_state
        ])
        .build({
            let mut ctx = tauri::generate_context!();
            render::apply(&mut ctx);
            ctx
        })
        .expect("Akış başlatılamadı")
        .run(|app, event| {
            winstate::on_event(app, &event);
            drop_target::on_event(app, &event);
            mini::on_event(app, &event);
            match event {
                // Pencere kapatılınca Akış menü çubuğunda / tepside sürer (P01); çıkış menüden.
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } if label == "main"
                    && app
                        .try_state::<Mgr>()
                        .is_some_and(|m| m.preferences().close_to_tray) =>
                {
                    api.prevent_close();
                    shell::hide_main(app);
                }
                // Menü çubuğunda sürme kapalıyken ana pencere kapandı: gizli panel uygulamayı açık
                // tutmasın.
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } if label == "main" && !park::is_parked(app) => app.exit(0),
                // Park edilen ana pencere (ve kapanmış panel) son pencereydi: Akış tepside sürer.
                tauri::RunEvent::ExitRequested {
                    code: None, api, ..
                } if park::is_parked(app) => {
                    api.prevent_exit();
                }
                // Ana pencereye geçildi: panel açık kalmasın (panel odak almamış olabilir).
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Focused(true),
                    ..
                } if label == "main" => panel::hide(app, false),
                #[cfg(not(target_os = "macos"))]
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Focused(false),
                    ..
                } if label == "main" => shell::on_main_blur(app),
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => shell::show_main(app),
                tauri::RunEvent::Exit => render::on_exit(),
                _ => {}
            }
        });
}
