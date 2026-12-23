//! Masaüstü kabuğu: menü çubuğu / tepsi simgesi (P01), bildirimler ve "kuyruk bitince" geri
//! sayımı (E05).
//!
//! - Sol tık: indirme paneli (`panel.rs`). Sağ tık menüsü: pencereyi göster, her kuyruğu başlat/durdur, tümünü durdur, çık. macOS'ta
//!   simgenin yanında toplam hız yazar.
//! - Bildirim: indirme bitti / başarısız / kuyruk bitti; pencere öndeyken gösterilmez.
//! - Kuyruk bitince bilgisayarı uyutan, kapatan veya Akış'tan çıkan işler 60 sn geri sayımla
//!   yapılır; pencere öne gelir, kullanıcı vazgeçebilir ya da hemen yaptırabilir.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use akis_core::{AfterQueue, DownloadId, Event, Manager, Queue, Status, power};
use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager as _, Wry};

use crate::lang::{self, t};
use crate::{EVENT, Mgr};

const TRAY_ID: &str = "akis";
/// Geri sayım süresi (sn).
pub const COUNTDOWN_SECS: u64 = 60;

/// Bekleyen "kuyruk ya da indirme bitince" işi; arayüz geri sayımı gösterir.
#[derive(Debug, Clone, Serialize)]
pub struct AfterPending {
    pub queue: String,
    #[serde(default)]
    pub is_download: bool,
    pub action: AfterQueue,
    /// İşin yapılacağı an (Unix ms).
    pub deadline_ms: i64,
    #[serde(skip)]
    token: u64,
}

#[derive(Default)]
pub struct Shell {
    /// Süren indirmelerin hızı (bayt/sn).
    bps: Mutex<HashMap<DownloadId, f64>>,
    /// Süren indirmelerin inen / toplam baytı: Dock ve görev çubuğu ilerlemesi (B15).
    progress: Mutex<HashMap<DownloadId, (u64, Option<u64>)>>,
    /// Bu oturumda "sürüyor" görülen indirmeler: bitince/başarısız olunca bildirilir.
    running: Mutex<HashSet<DownloadId>>,
    after: Mutex<Option<AfterPending>>,
    token: AtomicU64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Arayüzle aynı biçim, her zaman MB: "2,4 MB/sn" (Türkçe) ya da "2.4 MB/s" (İngilizce);
/// 1'in altında iki basamak, 100 ve üstünde basamaksız.
fn speed(bps: f64, en: bool) -> String {
    let unit = if en { "MB/s" } else { "MB/sn" };
    let v = bps.max(0.0) / 1e6;
    let n = if v == 0.0 {
        "0".to_string()
    } else if v < 0.01 {
        "< 0.01".to_string()
    } else if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 1.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    let n = if en { n } else { n.replace('.', ",") };
    format!("{n} {unit}")
}

pub fn show_main(app: &AppHandle) {
    // Dock simgesi gizlendiyse pencereyle birlikte geri gelir; menü çubuğu ve ⌘Tab de döner.
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    crate::park::cancel(app);
    // Tepside park edildiyse (bellek geri verildi) pencere yeniden kurulur.
    if let Some(w) = crate::park::ensure_main(app) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Pencereyi gizler (Akış menü çubuğunda / tepside sürer). "Dock simgesini gizle" açıksa
/// macOS'ta uygulama Dock'tan ve ⌘Tab'den de çekilir (P01). Pencere açıkken simge hep görünür,
/// çünkü simgesiz (accessory) uygulamanın menü çubuğu olmaz; Düzen menüsü kısayolları da gider.
pub fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    // Uzun süre gizli kalırsa pencere park edilir, belleği geri verilir.
    crate::park::schedule(app);
    #[cfg(target_os = "macos")]
    if app
        .try_state::<Mgr>()
        .is_some_and(|m| m.preferences().hide_dock)
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

/// "Simge durumuna küçültünce menü çubuğuna gizle" (P01): küçültülen ana pencere Dock / görev
/// çubuğuna gitmez, menü çubuğunda / tepside sürer; `show_main` pencereyi geri getirir.
fn wants_tray(app: &AppHandle) -> bool {
    app.try_state::<Mgr>()
        .is_some_and(|m| m.preferences().minimize_to_tray)
}

/// macOS: küçültme canlandırma başlamadan yakalanır. Sarı düğme, ⌘M ve başlık çubuğuna çift
/// tıklama sonunda pencerenin `miniaturize:` yöntemine varır; bu yöntem ana pencere için
/// değiştirilir. Tercih kapalıysa (ya da başka pencereyse) asıl yöntem çalışır. Küçültüldükten
/// sonra gizlemek işe yaramaz: `orderOut` Dock'taki küçük pencereyi kaldırmaz.
#[cfg(target_os = "macos")]
pub fn watch_minimize(app: &AppHandle) {
    let Some(ptr) = app
        .get_webview_window("main")
        .and_then(|w| w.ns_window().ok())
    else {
        return;
    };
    // SAFETY: ana iş parçacığında (kurulum) çağrılır; işaretçi ana pencerenin canlı `NSWindow`'u.
    unsafe { mac_minimize::install(app, ptr) };
}

/// Normal açılışta (`/startup` değil) ana pencere ilk 5 sn içinde simge durumuna düşer ama bunu
/// ne kullanıcı ne Akış yaptıysa (`miniaturize:` çağrılmadı: sarı düğme, ⌘M, çift tıklama ve
/// koddaki küçültme hep oradan geçer) pencere geri getirilir ve günlüğe yazılır. Yeni derlenen
/// paketin ilk açılışında pencere bir kez Dock'ta açılmıştı; neden bulunamadı (uçtan uca 8).
#[cfg(target_os = "macos")]
pub fn guard_launch_minimize(app: &AppHandle) {
    let start = mac_minimize::calls();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if mac_minimize::calls() != start {
                return;
            }
            let Some(w) = app.get_webview_window("main") else {
                return;
            };
            if w.is_minimized().unwrap_or(false) {
                log::warn!(
                    target: "akis",
                    "ana pencere açılışta kendiliğinden simge durumuna düştü; geri getirildi"
                );
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
                return;
            }
        }
    });
}

/// Diğer sistemlerde kullanıcının küçültmesi ayırt edilemiyor; dokunulmaz.
#[cfg(not(target_os = "macos"))]
pub fn guard_launch_minimize(_app: &AppHandle) {}

#[cfg(target_os = "macos")]
mod mac_minimize {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{ffi, sel};
    use tauri::AppHandle;

    type Miniaturize = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject);

    static APP: OnceLock<AppHandle> = OnceLock::new();
    /// Ana pencerenin adresi: aynı sınıftan başka pencereler (panel) asıl yöntemle sürer. Park
    /// edilen pencere yeniden kurulunca yeni adres yazılır.
    static MAIN: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL: OnceLock<Imp> = OnceLock::new();
    /// Ana pencerenin `miniaturize:` çağrı sayısı (`guard_launch_minimize`).
    static CALLS: AtomicUsize = AtomicUsize::new(0);

    pub fn calls() -> usize {
        CALLS.load(Ordering::SeqCst)
    }

    unsafe extern "C-unwind" fn miniaturize(
        this: *mut AnyObject,
        cmd: Sel,
        sender: *mut AnyObject,
    ) {
        let main = MAIN.load(Ordering::SeqCst) == this as usize;
        if main {
            CALLS.fetch_add(1, Ordering::SeqCst);
        }
        if main
            && let Some(app) = APP.get()
            && super::wants_tray(app)
        {
            super::hide_main(app);
            return;
        }
        if let Some(orig) = ORIGINAL.get() {
            // SAFETY: asıl `miniaturize:` uygulaması aynı imzayla.
            unsafe {
                let f: Miniaturize = std::mem::transmute(*orig);
                f(this, cmd, sender);
            }
        }
    }

    /// # Safety
    /// `window` canlı bir `NSWindow` olmalı; ana iş parçacığında çağrılmalı.
    pub unsafe fn install(app: &AppHandle, window: *mut c_void) {
        // macOS ana pencerenin durumunu (simge durumu dahil) kaydedip sonraki açılışta geri
        // yüklemesin: konum ve boyutu Akış kendisi saklar (`winstate`).
        // SAFETY: işaretçi canlı bir `NSWindow`; `setRestorable:` BOOL alır.
        unsafe {
            let w = &*(window as *const AnyObject);
            let _: () = objc2::msg_send![w, setRestorable: false];
        }
        if ORIGINAL.get().is_some() {
            // Yöntem zaten değiştirildi (aynı sınıf): yalnızca yeni ana pencere.
            MAIN.store(window as usize, Ordering::SeqCst);
            return;
        }
        let sel = sel!(miniaturize:);
        // SAFETY: işaretçi canlı bir Objective-C nesnesi; sınıfı uygulama boyunca yaşar.
        unsafe {
            let cls: &AnyClass = (*(window as *const AnyObject)).class();
            let method = ffi::class_getInstanceMethod(cls, sel);
            if method.is_null() {
                return;
            }
            let Some(orig) = ffi::method_getImplementation(method) else {
                return;
            };
            let types = ffi::method_getTypeEncoding(method);
            let _ = ORIGINAL.set(orig);
            let _ = APP.set(app.clone());
            MAIN.store(window as usize, Ordering::SeqCst);
            let imp: Imp = std::mem::transmute(miniaturize as Miniaturize);
            ffi::class_replaceMethod(cls as *const AnyClass as *mut AnyClass, sel, imp, types);
        }
    }
}

/// Diğer sistemlerde küçültme olayı yok: ana pencere odağı kaybedince kısa süre küçültülmüş mü
/// diye bakılır (görev çubuğundan küçültme pencereyi önce odaktan çıkarır).
#[cfg(not(target_os = "macos"))]
pub fn watch_minimize(_app: &AppHandle) {}

#[cfg(not(target_os = "macos"))]
pub fn on_main_blur(app: &AppHandle) {
    if !wants_tray(app) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for _ in 0..15 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let Some(w) = app.get_webview_window("main") else {
                return;
            };
            if w.is_minimized().unwrap_or(false) {
                if wants_tray(&app) {
                    hide_main(&app);
                }
                return;
            }
            if w.is_focused().unwrap_or(false) || !w.is_visible().unwrap_or(false) {
                return;
            }
        }
    });
}

/// Genel kısayol: pencere öndeyse gizle, değilse göster.
pub fn toggle_main(app: &AppHandle) {
    if window_in_front(app) {
        hide_main(app);
    } else {
        show_main(app);
    }
}

fn window_in_front(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|w| {
        w.is_visible().unwrap_or(false)
            && !w.is_minimized().unwrap_or(false)
            && w.is_focused().unwrap_or(false)
    })
}

fn menu(app: &AppHandle, queues: &[Queue], en: bool) -> tauri::Result<Menu<Wry>> {
    let m = Menu::new(app)?;
    m.append(&MenuItem::with_id(
        app,
        "show",
        t(en, "Akış'ı göster", "Show Akış"),
        true,
        None::<&str>,
    )?)?;
    m.append(&MenuItem::with_id(
        app,
        "drop_target",
        t(en, "Bırakma hedefi penceresi", "Floating drop target"),
        true,
        None::<&str>,
    )?)?;
    m.append(&MenuItem::with_id(
        app,
        "mini",
        t(en, "Mini pencere", "Mini window"),
        true,
        None::<&str>,
    )?)?;
    m.append(&PredefinedMenuItem::separator(app)?)?;
    for q in queues {
        let qname = lang::queue_name(en, q.kind, &q.name);
        let text = if q.running {
            format!("{}: {qname}", t(en, "Durdur", "Stop"))
        } else {
            format!("{}: {qname}", t(en, "Başlat", "Start"))
        };
        m.append(&MenuItem::with_id(
            app,
            format!("q:{}", q.id),
            text,
            true,
            None::<&str>,
        )?)?;
    }
    m.append(&MenuItem::with_id(
        app,
        "pause_all",
        t(en, "Tümünü durdur", "Stop all"),
        true,
        None::<&str>,
    )?)?;
    m.append(&PredefinedMenuItem::separator(app)?)?;
    m.append(&MenuItem::with_id(
        app,
        "quit",
        t(en, "Akış'tan çık", "Quit Akış"),
        true,
        None::<&str>,
    )?)?;
    Ok(m)
}

/// Dil değişince tepsi sağ tık menüsünü yeniler.
pub fn refresh_language(app: &AppHandle, m: &Mgr, en: bool) {
    let queues = m.queues().unwrap_or_default();
    if let (Some(tray), Ok(m)) = (app.tray_by_id(TRAY_ID), menu(app, &queues, en)) {
        let _ = tray.set_menu(Some(m));
    }
}

/// Simgeyi kurar ve hız göstergesini başlatır.
pub fn install(app: &AppHandle, m: &Mgr) -> tauri::Result<()> {
    let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    let queues = m.queues().unwrap_or_default();
    let en = lang::is_en_pref(m.preferences().language);
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .icon_as_template(true)
        .tooltip("Akış")
        .menu(&menu(app, &queues, en)?)
        // Sol tık panel, sağ tık menü (Linux'ta tıklama olayı gelmez; orada menü açılır).
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = e
            {
                crate::panel::toggle(tray.app_handle(), rect);
            }
        })
        .on_menu_event(|app, e| {
            let id = e.id().as_ref().to_string();
            let m = app.state::<Mgr>().inner().clone();
            match id.as_str() {
                "show" => show_main(app),
                "drop_target" => {
                    crate::drop_target::toggle(app);
                }
                "mini" => {
                    crate::mini::toggle(app);
                }
                "pause_all" => {
                    for q in m.queues().unwrap_or_default() {
                        if q.running {
                            let _ = m.stop_queue(q.id);
                        }
                    }
                    m.pause_all();
                }
                "quit" => app.exit(0),
                q => {
                    if let Some(qid) = q.strip_prefix("q:").and_then(|s| s.parse().ok()) {
                        tauri::async_runtime::spawn(async move {
                            match m.queue(qid) {
                                Ok(q) if q.running => {
                                    let _ = m.stop_queue(qid);
                                }
                                Ok(_) => {
                                    let _ = m.start_queue(qid);
                                }
                                Err(_) => {}
                            }
                        });
                    }
                }
            }
        })
        .build(app)?;

    // Toplam hız ve Dock / görev çubuğu ilerlemesi saniyede bir yazılır (yalnızca değişince).
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut last = String::new();
        let mut last_bar: Option<Option<u64>> = None;
        let mut last_window = crate::park::window_generation(&app2);
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let shell = app2.state::<Shell>();
            let bar = overall(&shell.progress.lock().unwrap());
            // Park edilen pencere yeniden kurulduysa ilerleme ona yeniden yazılır.
            let window = crate::park::window_generation(&app2);
            if last_bar != Some(bar) || last_window != window {
                set_bar(&app2, bar);
                last_bar = Some(bar);
                last_window = window;
            }
            let (n, total) = {
                let b = shell.bps.lock().unwrap();
                (b.len(), b.values().sum::<f64>())
            };
            let en = lang::is_en(&app2);
            let title = if n > 0 {
                format!("↓ {}", speed(total, en))
            } else {
                String::new()
            };
            if title == last {
                continue;
            }
            if let Some(tray) = app2.tray_by_id(TRAY_ID) {
                let _ = tray.set_title((!title.is_empty()).then_some(title.as_str()));
                let tip = if n > 0 {
                    if en {
                        let word = if n == 1 { "download" } else { "downloads" };
                        format!("Akış — {n} {word} running, {}", speed(total, true))
                    } else {
                        format!("Akış — {n} indirme sürüyor, {}", speed(total, false))
                    }
                } else {
                    "Akış".to_string()
                };
                let _ = tray.set_tooltip(Some(tip));
            }
            last = title;
        }
    });
    Ok(())
}

/// Sürenlerin boyuta göre ağırlıklı toplam ilerlemesi: `None` süren yok, `Some(yüzde)`, boyutu
/// bilinen hiçbiri yoksa `Some(u64::MAX)` (belirsiz çubuk).
fn overall(p: &HashMap<DownloadId, (u64, Option<u64>)>) -> Option<u64> {
    if p.is_empty() {
        return None;
    }
    let (done, total) = p
        .values()
        .filter_map(|(d, t)| t.filter(|t| *t > 0).map(|t| (*d, t)))
        .fold((0u64, 0u64), |(a, b), (d, t)| (a + d.min(t), b + t));
    if total == 0 {
        return Some(u64::MAX);
    }
    Some((done.saturating_mul(100) / total).min(100))
}

fn set_bar(app: &AppHandle, bar: Option<u64>) {
    use tauri::window::{ProgressBarState, ProgressBarStatus};
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let state = match bar {
        None => ProgressBarState {
            status: Some(ProgressBarStatus::None),
            progress: None,
        },
        Some(u64::MAX) => ProgressBarState {
            status: Some(ProgressBarStatus::Indeterminate),
            progress: None,
        },
        Some(p) => ProgressBarState {
            status: Some(ProgressBarStatus::Normal),
            progress: Some(p),
        },
    };
    let _ = w.set_progress_bar(state);
}

fn notify(app: &AppHandle, title: &str, body: &str, kind: crate::notify::Kind) {
    if window_in_front(app) {
        return;
    }
    crate::notify::show(app, title, body, kind);
}

fn display_name(r: &akis_core::Record) -> String {
    r.name.clone().unwrap_or_else(|| {
        let path = r.url.split(['?', '#']).next().unwrap_or(&r.url);
        match path.rsplit('/').next() {
            Some(last) if !last.is_empty() => last.to_string(),
            _ => r.url.clone(),
        }
    })
}

/// Çekirdekten gelen her olay buradan da geçer.
pub fn on_event(app: &AppHandle, m: &Manager, e: &Event) {
    let shell = app.state::<Shell>();
    match e {
        Event::Progress {
            id,
            bps,
            downloaded,
            total,
            name,
            ..
        } => {
            shell.bps.lock().unwrap().insert(*id, *bps);
            shell
                .progress
                .lock()
                .unwrap()
                .insert(*id, (*downloaded, *total));
            shell.running.lock().unwrap().insert(*id);
            crate::progress::on_progress(app, *id, *downloaded, *total, name.as_deref());
        }
        Event::Updated { record } => {
            if record.status == Status::Running {
                let fresh = shell.running.lock().unwrap().insert(record.id);
                if fresh {
                    crate::progress::on_started(app, record);
                }
                return;
            }
            shell.bps.lock().unwrap().remove(&record.id);
            shell.progress.lock().unwrap().remove(&record.id);
            crate::progress::on_status(app, record);
            if !shell.running.lock().unwrap().remove(&record.id)
                || crate::ipc::rejected_trial(record)
            {
                return;
            }
            let prefs = m.preferences();
            let en = lang::is_en_pref(prefs.language);
            match record.status {
                Status::Done => {
                    crate::sounds::cue(app, crate::sounds::Cue::Done);
                    if let Some(p) = &record.path {
                        crate::extract_ui::on_finished(app, record.id, p);
                    }
                    crate::pipeline_ui::on_finished(app, record.clone());
                    // "İndirme tamamlandı" penceresi (C05) gösterdiyse ya da grubunu
                    // bekliyorsa aynı şey bildirimle bir daha söylenmez.
                    if !crate::done::finished(app, m, record) && prefs.notify_done {
                        notify(
                            app,
                            t(en, "İndirme bitti", "Download finished"),
                            &display_name(record),
                            crate::notify::Kind::Done { id: record.id },
                        );
                    }
                }
                Status::Failed => {
                    crate::sounds::cue(app, crate::sounds::Cue::Failed);
                    crate::done::stopped(app, m, record);
                    if prefs.notify_failed {
                        let why = record
                            .error
                            .as_deref()
                            .unwrap_or_else(|| t(en, "bilinmeyen hata", "unknown error"));
                        notify(
                            app,
                            t(en, "İndirme başarısız", "Download failed"),
                            &format!("{}: {why}", display_name(record)),
                            crate::notify::Kind::Failed { id: record.id },
                        );
                    }
                }
                Status::Paused => crate::done::stopped(app, m, record),
                _ => {}
            }
        }
        Event::Removed { id } => {
            shell.bps.lock().unwrap().remove(id);
            shell.progress.lock().unwrap().remove(id);
            shell.running.lock().unwrap().remove(id);
            crate::progress::on_removed(app, *id);
        }
        Event::Queues { queues } => {
            crate::sounds::queues(app, queues);
            let en = lang::is_en_pref(m.preferences().language);
            if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY_ID), menu(app, queues, en)) {
                let _ = tray.set_menu(Some(menu));
            }
            #[cfg(target_os = "macos")]
            crate::menu::refresh(app, queues, en);
        }
        Event::QueueDone {
            name,
            launched,
            when_done,
            ..
        } => {
            if *launched == 0 {
                return;
            }
            let prefs = m.preferences();
            let en = lang::is_en_pref(prefs.language);
            let qname = lang::queue_name_text(en, name);
            if prefs.notify_queue {
                notify(
                    app,
                    t(en, "Kuyruk bitti", "Queue finished"),
                    qname,
                    crate::notify::Kind::Queue,
                );
            }
            match when_done {
                AfterQueue::Nothing => {}
                AfterQueue::Open { path } => {
                    if let Err(e) = power::open_path(path) {
                        let msg = if en {
                            format!("Could not open {}: {e}", path.display())
                        } else {
                            format!("{} açılamadı: {e}", path.display())
                        };
                        notice(app, &msg);
                    }
                }
                action => begin_countdown(app, qname, false, action.clone()),
            }
        }
    }
}

pub fn notify_notice(app: &AppHandle, text: &str) {
    notice(app, text);
}

fn notice(app: &AppHandle, text: &str) {
    let _ = app.emit(EVENT, serde_json::json!({ "kind": "notice", "text": text }));
}

fn emit_after(app: &AppHandle) {
    let p = app.state::<Shell>().after.lock().unwrap().clone();
    let _ = app.emit(
        EVENT,
        serde_json::json!({ "kind": "afterqueue", "pending": p }),
    );
}

/// Tam ekran (oyun, sunum) sürerken geri sayım en çok bu kadar ertelenir (O08).
const COUNTDOWN_DEFER: Duration = Duration::from_secs(60 * 60);

/// Kuyruk (E05) ya da tek indirme (C04) bitince 60 sn geri sayımlı sistem işi başlatır.
pub fn start_countdown(app: &AppHandle, label: &str, is_download: bool, action: AfterQueue) {
    begin_countdown(app, label, is_download, action);
}

fn begin_countdown(app: &AppHandle, queue: &str, is_download: bool, action: AfterQueue) {
    let token = app.state::<Shell>().token.fetch_add(1, Ordering::SeqCst) + 1;
    let queue = queue.to_string();
    // O08: başka bir uygulama tam ekrandayken pencere öne gelmez, iş de yapılmaz; geri sayım tam
    // ekran bitince başlar.
    crate::fullscreen::after_free(app, COUNTDOWN_DEFER, "kuyruk geri sayımı", move |app| {
        {
            let shell = app.state::<Shell>();
            if shell.token.load(Ordering::SeqCst) != token {
                return;
            }
            *shell.after.lock().unwrap() = Some(AfterPending {
                queue,
                is_download,
                action,
                deadline_ms: now_ms() + COUNTDOWN_SECS as i64 * 1000,
                token,
            });
        }
        show_main(app);
        emit_after(app);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(COUNTDOWN_SECS)).await;
            let due = {
                let shell = app.state::<Shell>();
                let mut after = shell.after.lock().unwrap();
                if after.as_ref().is_some_and(|p| p.token == token) {
                    after.take()
                } else {
                    None
                }
            };
            if let Some(p) = due {
                perform(&app, &p.action);
            }
        });
    });
}

fn perform(app: &AppHandle, action: &AfterQueue) {
    emit_after(app);
    if *action == AfterQueue::Quit {
        app.exit(0);
        return;
    }
    if let Err(e) = power::run_system_action(action) {
        let msg = if lang::is_en(app) {
            format!("Could not run the after-queue action: {e}")
        } else {
            format!("Kuyruk bitince işi yapılamadı: {e}")
        };
        notice(app, &msg);
    }
}

#[tauri::command]
pub fn after_queue_pending(shell: tauri::State<'_, Shell>) -> Option<AfterPending> {
    shell.after.lock().unwrap().clone()
}

#[tauri::command]
pub fn cancel_after_queue(app: AppHandle) {
    app.state::<Shell>().after.lock().unwrap().take();
    emit_after(&app);
}

#[tauri::command]
pub fn run_after_queue_now(app: AppHandle) {
    let p = app.state::<Shell>().after.lock().unwrap().take();
    if let Some(p) = p {
        perform(&app, &p.action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overall_progress_weighs_by_size() {
        let mut p = HashMap::new();
        assert_eq!(overall(&p), None);
        p.insert(1, (10, None));
        assert_eq!(overall(&p), Some(u64::MAX));
        p.insert(2, (50, Some(100)));
        p.insert(3, (300, Some(300)));
        assert_eq!(overall(&p), Some(87));
    }

    #[test]
    fn speed_is_short_and_localized() {
        assert_eq!(speed(0.0, false), "0 MB/sn");
        assert_eq!(speed(2_400_000.0, false), "2,4 MB/sn");
        assert_eq!(speed(123_000_000.0, false), "123 MB/sn");
        assert_eq!(speed(350_000.0, false), "0,35 MB/sn");
        assert_eq!(speed(4_000.0, false), "< 0,01 MB/sn");
        assert_eq!(speed(0.0, true), "0 MB/s");
        assert_eq!(speed(350_000.0, true), "0.35 MB/s");
        assert_eq!(speed(2_400_000.0, true), "2.4 MB/s");
        assert_eq!(speed(123_000_000.0, true), "123 MB/s");
    }
}
