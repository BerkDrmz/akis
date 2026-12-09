//! Grafik kartı yoksa yazılımsal çizime düşme (P08).
//!
//! WebView'in çizim yolu, WebView kurulmadan önce seçilir:
//! - Linux (WebKitGTK): `/dev/dri` altında grafik aygıtı yoksa ya da yazılımsal kip seçildiyse
//!   `WEBKIT_DISABLE_COMPOSITING_MODE`, `WEBKIT_DISABLE_DMABUF_RENDERER` ve `LIBGL_ALWAYS_SOFTWARE`
//!   tanımlanır. NVIDIA'nın kendi sürücüsü Wayland altında DMA-BUF ile boş pencere verebildiği
//!   için orada yalnızca DMA-BUF kapatılır. Kullanıcının kendi tanımladığı değişkenlere dokunulmaz.
//! - Windows (WebView2): yazılımsal kipte tüm pencereler `--disable-gpu` ile kurulur (WebView2
//!   aynı veri klasöründeki pencerelerde aynı bayrakları ister). Grafik kartı olmayan makinede
//!   WebView2 zaten WARP / SwiftShader'a düşer; arayüz bunu çizici adından anlar.
//! - macOS: WKWebView'in çizimini sistem yönetir, kapatılamaz; yazılımsal kip yalnızca görsel
//!   efektleri azaltır.
//!
//! Yedek: açılışta sayaç artar, arayüz ilk kez çizilince (`render_ready`) ya da uygulama normal
//! kapanınca sıfırlanır. Art arda iki açılış arayüz çizilmeden çöktüyse (WebView kurulurken
//! düşen sürücüler) üçüncü açılış yazılımsal kipe geçer; kullanıcı ayardan geri açabilir.
//!
//! Durum veri klasöründe `cizim.json` dosyasındadır; makineye özgü olduğu için ayar aktarımına
//! girmez.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

const FILE: &str = "cizim.json";
/// Bu kadar açılış arayüz çizilmeden biterse yazılımsal kipe düşülür.
const FAILED_STARTS: u8 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Kullanıcı grafik hızlandırmayı kapattı.
    off: bool,
    /// Açılışlar çizimden önce çöktüğü için kendiliğinden kapatıldı.
    fallback: bool,
    /// Arayüz çizilmeden biten ardışık açılışlar.
    pending: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Kullanıcı kapattı.
    User,
    /// Grafik aygıtı bulunamadı (Linux).
    NoGpu,
    /// Önceki açılışlar arayüz çizilmeden kapandı.
    Fallback,
}

/// Bu açılışta seçilen çizim yolu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub software: bool,
    pub reason: Option<Reason>,
}

/// Saf karar: kayıtlı durum ve aygıt bilgisinden bu açılışın çizim yolu ve yeni durum.
/// `gpu`: `Some(false)` grafik aygıtı kesin yok; `None` bilinmiyor.
fn decide(mut s: Saved, gpu: Option<bool>) -> (Mode, Saved) {
    if !s.off && !s.fallback && s.pending >= FAILED_STARTS {
        s.fallback = true;
    }
    let reason = if s.off {
        Some(Reason::User)
    } else if gpu == Some(false) {
        Some(Reason::NoGpu)
    } else if s.fallback {
        Some(Reason::Fallback)
    } else {
        None
    };
    s.pending = s.pending.saturating_add(1);
    (
        Mode {
            software: reason.is_some(),
            reason,
        },
        s,
    )
}

struct State {
    path: Option<PathBuf>,
    saved: Mutex<Saved>,
    mode: Mode,
    ready: AtomicBool,
    /// Arayüzün bildirdiği çizici (ör. "ANGLE (… Microsoft Basic Render Driver …)").
    renderer: Mutex<Option<(String, bool)>>,
}

static STATE: std::sync::OnceLock<State> = std::sync::OnceLock::new();

fn load(path: &Path) -> Saved {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn store(path: &Option<PathBuf>, s: &Saved) {
    let Some(path) = path else { return };
    let tmp = path.with_extension("json.yeni");
    let ok = serde_json::to_vec(s)
        .ok()
        .is_some_and(|b| std::fs::write(&tmp, b).is_ok());
    if ok {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Grafik aygıtı var mı? Yalnızca Linux'ta kesin "yok" denebilir.
fn gpu_present() -> Option<bool> {
    cfg!(target_os = "linux").then(|| dri_present(Path::new("/dev/dri")))
}

/// DRM aygıtı (`renderD*` / `card*`) var mı.
fn dri_present(dir: &Path) -> bool {
    std::fs::read_dir(dir).ok().is_some_and(|d| {
        d.flatten().any(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("renderD") || n.starts_with("card")
        })
    })
}

/// Açılış sayacını kaydeder. Tek örnek eklentisinden sonra, pencereler kurulmadan önce
/// çalışır: Akış zaten açıkken başlatılan ikinci süreç (komutunu iletip çıkar) sayılmaz.
pub fn plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("akis-cizim")
        .setup(|_, _| {
            if let Some(s) = STATE.get()
                && s.path
                    .as_ref()
                    .is_some_and(|p| p.parent().is_some_and(Path::is_dir))
            {
                store(&s.path, &s.saved.lock().unwrap());
            }
            Ok(())
        })
        .build()
}

/// `main` başında, başka iş parçacığı yokken ve WebView kurulmadan önce çağrılır; dosyaya
/// yazmaz (`plugin`).
pub fn prepare() -> Mode {
    let path = crate::crash::data_dir().map(|d| d.join(FILE));
    let saved = path.as_deref().map(load).unwrap_or_default();
    let (mode, next) = decide(saved, gpu_present());
    if cfg!(target_os = "linux") {
        linux_env(mode.software);
    }
    let _ = STATE.set(State {
        path,
        saved: Mutex::new(next),
        mode,
        ready: AtomicBool::new(false),
        renderer: Mutex::new(None),
    });
    mode
}

#[allow(unsafe_code)]
fn linux_env(software: bool) {
    let set = |k: &str, v: &str| {
        if std::env::var_os(k).is_none() {
            // SAFETY: `prepare` main'in başında, başka iş parçacığı yokken çağrılır.
            unsafe { std::env::set_var(k, v) };
        }
    };
    if software {
        set("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        set("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        set("LIBGL_ALWAYS_SOFTWARE", "1");
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && Path::new("/proc/driver/nvidia/version").exists()
    {
        set("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
}

/// Bu açılışın çizim yolu (`prepare` çağrılmadıysa donanım).
pub fn mode() -> Mode {
    STATE.get().map_or(
        Mode {
            software: false,
            reason: None,
        },
        |s| s.mode,
    )
}

/// WebView2 bayrakları: wry'nin varsayılanları korunur, yazılımsal kipte GPU kapatılır.
/// Tüm pencerelerde aynı olmalı.
pub fn browser_args() -> Option<&'static str> {
    (cfg!(windows) && mode().software).then_some(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-gpu --disable-gpu-compositing",
    )
}

/// Yapılandırmadan kurulan pencerelere bayrakları işler (`generate_context!` sonrası).
pub fn apply<R: tauri::Runtime>(ctx: &mut tauri::Context<R>) {
    if let Some(args) = browser_args() {
        for w in &mut ctx.config_mut().app.windows {
            w.additional_browser_args = Some(args.to_string());
        }
    }
}

/// Günlük açıldıktan sonra (setup) bu açılışın çizim yolunu yazar.
pub fn log_mode() {
    let m = mode();
    if m.software {
        log::info!(target: "akis", "yazılımsal çizim ({:?})", m.reason);
    }
}

/// Uygulama normal kapanıyor: çizilmeden kapanmış olsa da çökme sayılmaz.
pub fn on_exit() {
    mark_ok();
}

fn mark_ok() {
    let Some(s) = STATE.get() else { return };
    let mut saved = s.saved.lock().unwrap();
    if saved.pending != 0 {
        saved.pending = 0;
        store(&s.path, &saved);
    }
}

#[derive(Serialize)]
pub struct RenderInfo {
    /// Bu açılışta yazılımsal çizim.
    software: bool,
    reason: Option<Reason>,
    /// Kayıtlı tercih: grafik hızlandırma açık mı (bir sonraki açılış için).
    hardware: bool,
    /// Kapalılığın sebebi çizilemeyen açılışlar (kullanıcı değil).
    fallback: bool,
    /// Kayıtlı tercih bu açılıştakinden farklı: yeniden başlatınca geçerli olur.
    restart_needed: bool,
    /// Bu sistemde WebView'in grafik kartı kullanımı kapatılabilir mi.
    can_disable: bool,
    renderer: Option<String>,
}

fn info() -> RenderInfo {
    let m = mode();
    let (hardware, fallback) = STATE.get().map_or((true, false), |s| {
        let saved = s.saved.lock().unwrap();
        (!saved.off && !saved.fallback, !saved.off && saved.fallback)
    });
    let will_be_software = !hardware || m.reason == Some(Reason::NoGpu);
    RenderInfo {
        software: m.software,
        reason: m.reason,
        hardware,
        fallback,
        // macOS'ta yalnızca efektler değişir; arayüz bunu hemen uygular.
        restart_needed: !cfg!(target_os = "macos") && will_be_software != m.software,
        can_disable: !cfg!(target_os = "macos"),
        renderer: STATE
            .get()
            .and_then(|s| s.renderer.lock().unwrap().as_ref().map(|r| r.0.clone())),
    }
}

/// Arayüz ilk kez çizildi; isteğe bağlı olarak WebView'in çizici adı (WebGL'den).
#[tauri::command]
pub fn render_ready(renderer: Option<String>, software: Option<bool>) -> RenderInfo {
    if let Some(s) = STATE.get() {
        if !s.ready.swap(true, Ordering::SeqCst) {
            mark_ok();
        }
        if let Some(r) = renderer {
            let soft = software.unwrap_or(false);
            log::info!(
                target: "akis",
                "çizici: {r}{}",
                if soft { " (yazılımsal)" } else { "" }
            );
            *s.renderer.lock().unwrap() = Some((r, soft));
        }
    }
    info()
}

#[tauri::command]
pub fn render_info() -> RenderInfo {
    info()
}

/// Grafik hızlandırmayı aç / kapat; bir sonraki açılışta geçerli olur.
#[tauri::command]
pub fn set_hardware_acceleration(on: bool) -> RenderInfo {
    if let Some(s) = STATE.get() {
        let mut saved = s.saved.lock().unwrap();
        saved.off = !on;
        if on {
            saved.fallback = false;
        }
        store(&s.path, &saved);
        log::info!(target: "akis", "grafik hızlandırma {}", if on { "açıldı" } else { "kapatıldı" });
    }
    info()
}

/// Ayar değişince Akış'ı yeniden başlatır.
#[tauri::command]
pub fn restart_for_render(app: tauri::AppHandle) {
    crate::update::restart(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(off: bool, fallback: bool, pending: u8) -> Saved {
        Saved {
            off,
            fallback,
            pending,
        }
    }

    #[test]
    fn hardware_by_default_and_counts_the_start() {
        let (m, n) = decide(Saved::default(), None);
        assert!(!m.software);
        assert_eq!(n, s(false, false, 1));
        let (m, n) = decide(n, Some(true));
        assert!(!m.software);
        assert_eq!(n.pending, 2);
    }

    #[test]
    fn two_failed_starts_fall_back_to_software_and_stay() {
        let (m, n) = decide(s(false, false, 2), None);
        assert_eq!(m.reason, Some(Reason::Fallback));
        assert!(n.fallback);
        // Çizim sonrası sayaç sıfırlansa da yedek kip kullanıcı açana dek sürer.
        let (m, _) = decide(s(false, true, 0), None);
        assert_eq!(m.reason, Some(Reason::Fallback));
    }

    #[test]
    fn user_choice_and_missing_gpu_win() {
        let (m, n) = decide(s(true, false, 5), Some(true));
        assert_eq!(m.reason, Some(Reason::User));
        assert!(!n.fallback, "kullanıcı kapattıysa yedek işareti konmaz");
        let (m, n) = decide(Saved::default(), Some(false));
        assert_eq!(m.reason, Some(Reason::NoGpu));
        assert!(!n.fallback && !n.off, "aygıt gelince donanıma dönülür");
    }

    #[test]
    fn drm_devices_are_found() {
        let dir = std::env::temp_dir().join(format!("akis-dri-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!dri_present(&dir));
        assert!(!dri_present(&dir.join("yok")));
        std::fs::write(dir.join("by-path"), b"").unwrap();
        assert!(!dri_present(&dir));
        std::fs::write(dir.join("renderD128"), b"").unwrap();
        assert!(dri_present(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saved_state_survives_unknown_fields() {
        let dir = std::env::temp_dir().join(format!("akis-cizim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(FILE);
        std::fs::write(&p, br#"{"off":true,"gelecek":1}"#).unwrap();
        assert_eq!(load(&p), s(true, false, 0));
        store(&Some(p.clone()), &s(false, true, 1));
        assert_eq!(load(&p), s(false, true, 1));
        std::fs::write(&p, b"bozuk").unwrap();
        assert_eq!(load(&p), Saved::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
