//! Çökme, panik ve donma raporları (P07).
//!
//! - Akış açılırken kendi programını `--crash-monitor <soket> <veri klasörü>` ile ayrı bir süreç
//!   olarak başlatır (izleyici). İzleyici geçici klasörde bir Unix soketi dinler (`minidumper`);
//!   ana süreç bağlanınca `crash-handler` işaret / Mach istisnası yakalayıcısını kurar.
//! - Çökmede (SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT; Windows istisnaları) minidump'ı izleyici
//!   yazar: çöken süreçte iş yapılmaz. İzleyici dökümü `minidump-processor` ile çözer (çerçeve
//!   işaretçisi, gerekirse yığın taraması); Akış'ın kendi çerçevelerini aynı programın
//!   sembolleriyle adlandırır (sembol dosyası gerekmez).
//! - Panik: kanca iletiyi, konumu ve yığını izleyiciye yollar (arka plan iş parçacığındaki panik
//!   uygulamayı kapatmasa da rapor yazılır). Ardından süreç düşerse döküm aynı rapora eklenir.
//! - Donma: ana iş parçacığı 8 sn boyunca sıradaki işi almazsa bekçi iş parçacığı onun yığınını
//!   aynı süreçten okur (`main_stack`; macOS'ta askıya alıp çerçeve işaretçisi zinciri) ve
//!   izleyiciye yollar; izleyici rapor yazar, uygulama toparlanınca süre eklenir. Başka sürece
//!   erişen araçlar (`sample`) kullanılmaz: yetki penceresi açıp bekleyebiliyorlar. Bekçinin
//!   kendi uykusu uzadıysa (uyku, askıya alma) o tur sayılmaz.
//! - Raporlar veri klasöründe `raporlar/` (0700, dosyalar 0600), en yeni 10'u tutulur. Metin
//!   `logs::redact`'tan geçer; son 200 günlük satırı eklenir. Hiçbir şey kendiliğinden gönderilmez:
//!   arayüz raporu gösterir, gönderim adresi derlemede varsa ve kullanıcı onaylarsa gönderir;
//!   bellek dökümü ayrıca seçilmedikçe gönderilmez.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use akis_core::logs;
use serde::Serialize;
use tauri::AppHandle;

pub const SWITCH: &str = "--crash-monitor";
const REPORTS: &str = "raporlar";
const KEEP: usize = 10;
const HANG_AFTER: Duration = Duration::from_secs(8);
/// Derlemeye gömülen gönderim adresi; boşsa "Gönder" görünmez.
const REPORT_URL: Option<&str> = option_env!("AKIS_REPORT_URL");

const MSG_HELLO: u32 = 1;
const MSG_PANIC: u32 = 2;
const MSG_HANG: u32 = 3;
const MSG_HANG_END: u32 = 4;

pub fn reports_dir(data: &Path) -> PathBuf {
    data.join(REPORTS)
}

pub(crate) fn data_dir() -> Option<PathBuf> {
    akis_core::default_db_path().and_then(|p| p.parent().map(Path::to_path_buf))
}

fn version_line() -> String {
    format!(
        "Akış {} ({} {}){}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) {
            ", hata ayıklama derlemesi"
        } else {
            ""
        }
    )
}

// ---------------------------------------------------------------- ana süreç

static CLIENT: OnceLock<Mutex<minidumper::Client>> = OnceLock::new();
static STARTED: OnceLock<Instant> = OnceLock::new();
/// Panik kancası yığını çözerken (hata ayıklama derlemesinde saniyeler sürebilir) donma sayılmaz.
static PANICKING: AtomicBool = AtomicBool::new(false);

fn send(kind: u32, body: &str) {
    if let Some(c) = CLIENT.get()
        && let Ok(c) = c.lock()
    {
        // `ping` kullanılmaz: macOS'ta yanıtı gelmeyebiliyor ve çağıran (panikte ana iş
        // parçacığı) sonsuza dek bekliyordu.
        // Uzun ileti macOS soketinde kesilebiliyor: 7 KB ile sınırlı.
        let mut end = body.len().min(7 * 1024);
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        let _ = c.send_message(kind, &body[..end]);
    }
}

/// Günlüğü, panik kancasını ve izleyiciyi başlatır. Pencereyi bekletmemek için bağlantı arka
/// planda kurulur.
pub fn start() {
    STARTED.get_or_init(Instant::now);
    let Some(data) = data_dir() else {
        return;
    };
    if let Err(e) = logs::init(&logs::dir_for(&data.join("akis.db"))) {
        eprintln!("akis-desktop: günlük açılamadı: {e}");
    }
    log::info!(target: "akis", "{} başladı", version_line());
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICKING.store(true, Ordering::Relaxed);
        let thread = std::thread::current();
        let text = format!(
            "{}\nİş parçacığı: {}\n\nYığın:\n{}",
            info,
            thread.name().unwrap_or("adsız"),
            panic_frames(&std::backtrace::Backtrace::force_capture().to_string())
        );
        log::error!(target: "akis", "panik: {info}");
        send(MSG_PANIC, &text);
        prev(info);
        // Ana iş parçacığındaki panikten sonra olay döngüsü durur ve pencere donuk kalır: süreç
        // sonlandırılır, izleyici dökümü aynı rapora ekler.
        PANICKING.store(false, Ordering::Relaxed);
        if thread.name() == Some("main") && CLIENT.get().is_some() {
            // Döküm Mach kapısından ayrı yoldan gider: önce panik iletisi işlensin.
            std::thread::sleep(Duration::from_millis(300));
            std::process::abort();
        }
    }));
    if std::env::var_os("AKIS_NO_CRASH_MONITOR").is_some() {
        return;
    }
    let sock = std::env::temp_dir().join(format!("akis-izleyici-{}.sock", std::process::id()));
    let _ = fs::remove_file(&sock);
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let child = std::process::Command::new(exe)
        .arg(SWITCH)
        .arg(&sock)
        .arg(&data)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let child = match child {
        Ok(c) => c,
        Err(e) => {
            log::warn!(target: "akis", "çökme izleyicisi başlatılamadı: {e}");
            return;
        }
    };
    std::thread::spawn(move || connect(&sock, child.id()));
}

/// Yığından panik kancasının kendi çerçevelerini atar (ilk `panic_fmt` / `begin_panic` dahil),
/// en çok 40 çerçeve bırakır.
fn panic_frames(bt: &str) -> String {
    let lines: Vec<&str> = bt.lines().collect();
    let is_frame = |l: &str| {
        let t = l.trim_start();
        t.split_once(':')
            .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let cut = lines
        .iter()
        .rposition(|l| {
            is_frame(l)
                && (l.contains("core::panicking::")
                    || l.contains("std::panicking::begin_panic")
                    || l.contains("rust_begin_unwind"))
        })
        .map(|i| {
            // Kesilen çerçevenin "at …" satırını da atla.
            let mut j = i + 1;
            while j < lines.len() && !is_frame(lines[j]) {
                j += 1;
            }
            j
        })
        .unwrap_or(0);
    let mut out = Vec::new();
    let mut frames = 0;
    for l in &lines[cut..] {
        if is_frame(l) {
            frames += 1;
            if frames > 40 {
                out.push("      …");
                break;
            }
        }
        out.push(l);
    }
    out.join("\n")
}

fn connect(sock: &Path, monitor: u32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let client = loop {
        match minidumper::Client::with_name(minidumper::SocketName::Path(sock)) {
            Ok(c) => break c,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                log::warn!(target: "akis", "çökme izleyicisine bağlanılamadı: {e}");
                return;
            }
        }
    };
    let _ = client.send_message(
        MSG_HELLO,
        format!("{}\n{}", std::process::id(), version_line()),
    );
    if CLIENT.set(Mutex::new(client)).is_err() {
        return;
    }
    // Çökme anında kilit alınamazsa (başka iş parçacığı yazıyorsa) kısa süre beklenir.
    #[allow(unsafe_code)]
    let handler = crash_handler::CrashHandler::attach(unsafe {
        crash_handler::make_crash_event(move |ctx: &crash_handler::CrashContext| {
            let Some(m) = CLIENT.get() else {
                return crash_handler::CrashEventResult::Handled(false);
            };
            let mut guard = None;
            for _ in 0..50 {
                if let Ok(g) = m.try_lock() {
                    guard = Some(g);
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if let Some(c) = guard {
                let _ = c.request_dump(ctx);
            }
            // Döküm alındıktan sonra da "işlenmedi": süreç sistemin olağan yoluyla sonlanır.
            // macOS'ta "işlendi" yanıtı iş parçacığını sürdürür ve uygulama bozuk durumda açık kalır.
            crash_handler::CrashEventResult::Handled(false)
        })
    });
    match handler {
        Ok(h) => {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            h.set_ptracer(Some(monitor));
            let _ = monitor;
            std::mem::forget(h);
            log::info!(target: "akis", "çökme izleyicisi hazır");
        }
        Err(e) => log::warn!(target: "akis", "çökme yakalayıcısı kurulamadı: {e}"),
    }
}

/// Ana iş parçacığını izler: 8 sn boyunca sıradaki işi almazsa izleyiciye haber verir.
pub fn watch(handle: &AppHandle) {
    let app = handle.clone();
    std::thread::Builder::new()
        .name("akis-donma-bekçisi".into())
        .spawn(move || {
            let origin = Instant::now();
            let now_ms = move || origin.elapsed().as_millis() as u64;
            let tick = Arc::new(AtomicU64::new(now_ms()));
            let mut hung_since: Option<u64> = None;
            loop {
                let before = Instant::now();
                let t = tick.clone();
                let _ = app.run_on_main_thread(move || t.store(now_ms(), Ordering::Relaxed));
                std::thread::sleep(Duration::from_secs(1));
                if before.elapsed() > Duration::from_secs(3) || PANICKING.load(Ordering::Relaxed) {
                    // Bekçinin kendisi uyutuldu (sistem uykusu, askıya alma): bu tur sayılmaz.
                    tick.store(now_ms(), Ordering::Relaxed);
                    continue;
                }
                let age = now_ms().saturating_sub(tick.load(Ordering::Relaxed));
                match hung_since {
                    None if age >= HANG_AFTER.as_millis() as u64 => {
                        hung_since = Some(now_ms() - age);
                        log::warn!(target: "akis", "ana iş parçacığı {age} ms yanıt vermiyor");
                        send(MSG_HANG, &main_stack::capture());
                    }
                    Some(start) if age < 1500 => {
                        let total = now_ms().saturating_sub(start);
                        hung_since = None;
                        log::warn!(target: "akis", "ana iş parçacığı {total} ms sonra toparlandı");
                        send(MSG_HANG_END, &total.to_string());
                    }
                    _ => {}
                }
            }
        })
        .ok();
    test_fault(handle);
}

/// Yalnızca hata ayıklama derlemesinde: `AKIS_TEST_FAULT=hang|panic|crash|thread-panic`, açılıştan
/// 6 sn sonra (P07 uçtan uca denemesi).
fn test_fault(app: &AppHandle) {
    if !cfg!(debug_assertions) {
        return;
    }
    let Ok(kind) = std::env::var("AKIS_TEST_FAULT") else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        match kind.as_str() {
            "hang" => {
                let _ = app.run_on_main_thread(|| std::thread::sleep(Duration::from_secs(25)));
            }
            "panic" => {
                let _ = app.run_on_main_thread(|| {
                    panic!("deneme paniği (https://ornek.com/gizli?anahtar=1)")
                });
            }
            "thread-panic" => panic!("arka plan deneme paniği"),
            "crash" => {
                let _ = app.run_on_main_thread(|| {
                    #[allow(unsafe_code)]
                    unsafe {
                        std::ptr::write_volatile(std::ptr::null_mut::<u64>(), 42)
                    }
                });
            }
            _ => {}
        }
    });
}

/// Donmada ana iş parçacığının yığını, aynı süreçten (başka sürece erişim yetkisi gerekmez):
/// ana iş parçacığı kısa süre askıya alınır ve yazmaçları okunur. macOS'ta çerçeve işaretçisi
/// zinciri, Windows'ta (x64 / ARM64) sistemin geri sarma tabloları (`RtlVirtualUnwind`) yürünür.
/// Askıdayken bellek ayrılmaz (yığın kilidi ana iş parçacığında olabilir); adlar sonra çözülür.
pub mod main_stack {
    #[cfg(target_os = "macos")]
    static MAIN: std::sync::OnceLock<(u32, usize, usize)> = std::sync::OnceLock::new();
    /// Ana iş parçacığının gerçek tutamacı (`GetCurrentThread` yalnızca sözde tutamaç verir).
    #[cfg(windows)]
    static MAIN: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

    /// Ana iş parçacığında, Tauri başlamadan çağrılır.
    pub fn remember() {
        #[cfg(target_os = "macos")]
        #[allow(unsafe_code)]
        unsafe {
            let me = libc::pthread_self();
            let port = libc::pthread_mach_thread_np(me);
            let hi = libc::pthread_get_stackaddr_np(me) as usize;
            let lo = hi.saturating_sub(libc::pthread_get_stacksize_np(me));
            let _ = MAIN.set((port, lo, hi));
        }
        #[cfg(windows)]
        #[allow(unsafe_code)]
        unsafe {
            use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
            let mut h = std::ptr::null_mut();
            let me = GetCurrentProcess();
            if DuplicateHandle(
                me,
                GetCurrentThread(),
                me,
                &mut h,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) != 0
            {
                let _ = MAIN.set(h as usize);
            }
        }
    }

    /// Ana iş parçacığının çerçeveleri, en içten dışa, adları çözülmüş. Desteklenmiyorsa boş.
    pub fn capture() -> String {
        #[cfg(any(target_os = "macos", windows))]
        {
            let mut addrs = [0usize; 96];
            let n = walk(&mut addrs);
            format(&addrs[..n])
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            String::new()
        }
    }

    #[cfg(all(windows, any(target_arch = "aarch64", target_arch = "x86_64")))]
    #[allow(unsafe_code)]
    fn walk(out: &mut [usize]) -> usize {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            CONTEXT, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER,
        };
        use windows_sys::Win32::System::Threading::{ResumeThread, SuspendThread};
        /// `GetThreadContext` 16 bayt hizalı yapı ister.
        #[repr(C, align(16))]
        struct Aligned(CONTEXT);
        let Some(&h) = MAIN.get() else {
            return 0;
        };
        let h = h as windows_sys::Win32::Foundation::HANDLE;
        let mut n = 0;
        unsafe {
            let mut c: Aligned = std::mem::zeroed();
            #[cfg(target_arch = "aarch64")]
            {
                c.0.ContextFlags =
                    windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_FULL_ARM64;
            }
            #[cfg(target_arch = "x86_64")]
            {
                c.0.ContextFlags =
                    windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_FULL_AMD64;
            }
            if SuspendThread(h) == u32::MAX {
                return 0;
            }
            if GetThreadContext(h, &mut c.0) != 0 {
                let ctx = &mut c.0;
                while n < out.len() {
                    #[cfg(target_arch = "aarch64")]
                    let pc = ctx.Pc as usize;
                    #[cfg(target_arch = "x86_64")]
                    let pc = ctx.Rip as usize;
                    if pc == 0 || (n > 0 && pc == out[n - 1]) {
                        break;
                    }
                    out[n] = pc;
                    n += 1;
                    let mut base = 0;
                    let f = RtlLookupFunctionEntry(pc as _, &mut base, std::ptr::null_mut());
                    if f.is_null() {
                        // Tablosuz yaprak işlev: dönüş adresi LR'de (ARM64) ya da yığının tepesinde
                        // (x64). Yalnızca en içteki çerçevede güvenilir.
                        if n > 1 {
                            break;
                        }
                        #[cfg(target_arch = "aarch64")]
                        {
                            ctx.Pc = ctx.Anonymous.Anonymous.Lr;
                        }
                        #[cfg(target_arch = "x86_64")]
                        {
                            ctx.Rip = *(ctx.Rsp as *const u64);
                            ctx.Rsp += 8;
                        }
                        continue;
                    }
                    let mut data = std::ptr::null_mut();
                    let mut frame = 0;
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        base,
                        pc as _,
                        f,
                        ctx,
                        &mut data,
                        &mut frame,
                        std::ptr::null_mut(),
                    );
                }
            }
            ResumeThread(h);
        }
        n
    }

    #[cfg(all(windows, not(any(target_arch = "aarch64", target_arch = "x86_64"))))]
    fn walk(_out: &mut [usize]) -> usize {
        0
    }

    /// Adlar `backtrace` ile (Windows'ta dbghelp; PDB yanındaysa dosya:satır) çözülür.
    #[cfg(windows)]
    fn format(addrs: &[usize]) -> String {
        let mut out = String::new();
        for (i, &a) in addrs.iter().enumerate() {
            // Dönüş adresleri çağrının ardını gösterir: çağrı yeri için bir geri.
            let at = if i == 0 { a } else { a.saturating_sub(1) };
            let module = module_name(at);
            let mut text = None;
            backtrace::resolve(at as *mut std::ffi::c_void, |sym| {
                if text.is_some() {
                    return;
                }
                let Some(name) = sym.name() else { return };
                let mut t = format!("{name:#}");
                if let Some(addr) = sym.addr() {
                    t.push_str(&format!(" + {}", at.saturating_sub(addr as usize)));
                }
                if let (Some(file), Some(line)) = (sym.filename(), sym.lineno()) {
                    let file = file
                        .file_name()
                        .map_or_else(|| file.to_string_lossy(), |f| f.to_string_lossy());
                    t.push_str(&format!(" ({file}:{line})"));
                }
                text = Some(t);
            });
            let text = text.unwrap_or_else(|| format!("{a:#x}"));
            out.push_str(&format!("  {i:>2} {module} {text}\n"));
        }
        out
    }

    /// Adresin bulunduğu modülün dosya adı (`akis-desktop.exe`, `ntdll.dll`…).
    #[cfg(windows)]
    #[allow(unsafe_code)]
    fn module_name(at: usize) -> String {
        use windows_sys::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            GetModuleFileNameW, GetModuleHandleExW,
        };
        let mut m = std::ptr::null_mut();
        let flags =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        let mut buf = [0u16; 260];
        let len = unsafe {
            if GetModuleHandleExW(flags, at as *const u16, &mut m) == 0 {
                return String::new();
            }
            GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) as usize
        };
        let path = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
        path.rsplit('\\').next().unwrap_or_default().to_string()
    }

    #[cfg(target_os = "macos")]
    #[allow(unsafe_code)]
    fn walk(out: &mut [usize]) -> usize {
        use mach2::kern_return::KERN_SUCCESS;
        let Some(&(port, lo, hi)) = MAIN.get() else {
            return 0;
        };
        // arm64e işaretli dönüş adreslerinden PAC bitleri atılır.
        let strip = |a: u64| (a & ((1u64 << 47) - 1)) as usize;
        let mut n = 0;
        unsafe {
            if mach2::thread_act::thread_suspend(port) != KERN_SUCCESS {
                return 0;
            }
            #[cfg(target_arch = "aarch64")]
            let (pc, mut fp, lr) = {
                let mut st = mach2::structs::arm_thread_state64_t::new();
                let mut count = mach2::structs::arm_thread_state64_t::count();
                let ok = mach2::thread_act::thread_get_state(
                    port,
                    mach2::thread_status::ARM_THREAD_STATE64,
                    (&raw mut st).cast(),
                    &mut count,
                ) == KERN_SUCCESS;
                if ok {
                    (strip(st.__pc), st.__fp as usize, strip(st.__lr))
                } else {
                    (0, 0, 0)
                }
            };
            #[cfg(target_arch = "x86_64")]
            let (pc, mut fp, lr) = {
                let mut st = mach2::structs::x86_thread_state64_t::new();
                let mut count = mach2::structs::x86_thread_state64_t::count();
                let ok = mach2::thread_act::thread_get_state(
                    port,
                    mach2::thread_status::x86_THREAD_STATE64,
                    (&raw mut st).cast(),
                    &mut count,
                ) == KERN_SUCCESS;
                if ok {
                    (st.__rip as usize, st.__rbp as usize, 0)
                } else {
                    (0, 0, 0)
                }
            };
            if pc != 0 {
                out[0] = pc;
                n = 1;
                // Yaprak işlevde dönüş adresi henüz yığına yazılmamış olabilir.
                if lr != 0 && n < out.len() {
                    out[n] = lr;
                    n += 1;
                }
                while n < out.len() && fp >= lo && fp + 16 <= hi && fp % 8 == 0 {
                    let next = *(fp as *const usize);
                    let ret = strip(*((fp + 8) as *const u64));
                    if ret == 0 {
                        break;
                    }
                    if !(n == 2 && ret == out[1]) {
                        out[n] = ret;
                        n += 1;
                    }
                    if next <= fp {
                        break;
                    }
                    fp = next;
                }
            }
            mach2::thread_act::thread_resume(port);
        }
        n
    }

    /// Adlar `dladdr` ile (sembol tablosu; hata ayıklama bilgisi okunmaz, anında biter) çözülür.
    #[cfg(target_os = "macos")]
    fn format(addrs: &[usize]) -> String {
        let mut out = String::new();
        for (i, &a) in addrs.iter().enumerate() {
            // Dönüş adresleri çağrının ardını gösterir: çağrı yeri için bir geri.
            let at = if i == 0 { a } else { a.saturating_sub(1) };
            let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
            #[allow(unsafe_code)]
            let ok = unsafe { libc::dladdr(at as *const std::ffi::c_void, &mut info) } != 0;
            let cstr = |p: *const libc::c_char| {
                #[allow(unsafe_code)]
                (!p.is_null()).then(|| {
                    unsafe { std::ffi::CStr::from_ptr(p) }
                        .to_string_lossy()
                        .into_owned()
                })
            };
            let module = if ok { cstr(info.dli_fname) } else { None }
                .map(|p| p.rsplit('/').next().unwrap_or_default().to_string())
                .unwrap_or_default();
            let sym = if ok { cstr(info.dli_sname) } else { None }.map(|n| {
                let n = n
                    .strip_prefix('_')
                    .filter(|r| r.starts_with("_R") || r.starts_with("_ZN"))
                    .unwrap_or(&n);
                let name = match rustc_demangle::try_demangle(n) {
                    Ok(d) => format!("{d:#}"),
                    Err(_) => n.to_string(),
                };
                format!("{name} + {}", at.saturating_sub(info.dli_saddr as usize))
            });
            let text = sym.unwrap_or_else(|| format!("{a:#x}"));
            out.push_str(&format!("  {i:>2} {module} {text}\n"));
        }
        out
    }
}

// ---------------------------------------------------------------- izleyici süreç

#[derive(Default)]
struct MonState {
    version: String,
    /// Son panik raporu ve zamanı: hemen ardından gelen döküm buna eklenir.
    panic: Option<(Instant, String)>,
    hang: Option<String>,
    last_hang: Option<Instant>,
}

struct Monitor {
    dir: PathBuf,
    logs: PathBuf,
    state: Mutex<MonState>,
    exe_stamp: Option<(u64, std::time::SystemTime)>,
    connected: Arc<AtomicBool>,
}

fn exe_stamp() -> Option<(u64, std::time::SystemTime)> {
    let m = fs::metadata(std::env::current_exe().ok()?).ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// `20261209-130706-cokme` gibi; aynı saniyede ikincisi `-2` alır.
fn new_id(dir: &Path, kind: &str) -> String {
    let base = format!(
        "{}-{kind}",
        jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S")
    );
    let mut id = base.clone();
    let mut n = 2;
    while dir.join(format!("{id}.txt")).exists() || dir.join(format!("{id}.dmp")).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn write_private(p: &Path, text: &str) -> std::io::Result<()> {
    let _ = fs::remove_file(p);
    let mut f = logs::open_private(p)?;
    f.write_all(text.as_bytes())
}

impl Monitor {
    fn header(&self, title: &str) -> String {
        let s = self.state.lock().unwrap();
        format!(
            "Akış sorun raporu: {title}\nZaman: {}\nSürüm: {}\nİşletim sistemi: {}\n",
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S %z"),
            if s.version.is_empty() {
                version_line()
            } else {
                s.version.clone()
            },
            os_line(),
        )
    }

    fn tail(&self) -> String {
        let t = logs::tail(&self.logs, 200);
        format!(
            "\nSon günlük satırları:\n{}\n",
            if t.is_empty() { "(boş)".into() } else { t }
        )
    }

    fn write_report(&self, id: &str, body: &str) {
        let _ = write_private(&self.dir.join(format!("{id}.txt")), body);
        prune(&self.dir);
    }

    fn on_panic(&self, text: &str) {
        let id = new_id(&self.dir, "panik");
        let body = format!(
            "{}\nİleti: {}\n{}",
            self.header("panik"),
            logs::redact(text),
            self.tail()
        );
        self.write_report(&id, &body);
        self.state.lock().unwrap().panic = Some((Instant::now(), id));
    }

    fn on_hang(&self, stack: &str) {
        {
            let mut s = self.state.lock().unwrap();
            // Aynı oturumda 10 dakikada en çok bir donma raporu.
            if s.last_hang
                .is_some_and(|t| t.elapsed() < Duration::from_secs(600))
            {
                return;
            }
            s.last_hang = Some(Instant::now());
        }
        let id = new_id(&self.dir, "donma");
        let body = format!(
            "{}\nAna iş parçacığı {} sn boyunca yanıt vermedi.\n\nAna iş parçacığının yığını:\n{}\n{}",
            self.header("donma"),
            HANG_AFTER.as_secs(),
            if stack.trim().is_empty() {
                "(bu sistemde alınamadı)".to_string()
            } else {
                logs::redact(stack)
            },
            self.tail()
        );
        self.write_report(&id, &body);
        self.state.lock().unwrap().hang = Some(id);
    }

    fn on_hang_end(&self, ms: &str) {
        let Some(id) = self.state.lock().unwrap().hang.take() else {
            return;
        };
        let p = self.dir.join(format!("{id}.txt"));
        if let Ok(text) = fs::read_to_string(&p) {
            let secs = ms.trim().parse::<u64>().unwrap_or(0) as f64 / 1000.0;
            let text = text.replacen(
                "boyunca yanıt vermedi.",
                &format!("boyunca yanıt vermedi; {secs:.1} sn sonra toparlandı."),
                1,
            );
            let _ = write_private(&p, &text);
        }
    }

    fn on_dump(&self, dump: &Path) {
        let analysis = analyze(dump, self.exe_stamp == exe_stamp());
        let size = fs::metadata(dump).map(|m| m.len()).unwrap_or(0);
        let note = format!(
            "\nBellek dökümü (minidump): {} KB. Yalnızca ayrıca seçerseniz gönderilir; bellekten parçalar içerebilir.\n",
            size.div_ceil(1024)
        );
        let recent_panic = {
            let s = self.state.lock().unwrap();
            s.panic
                .as_ref()
                .filter(|(t, _)| t.elapsed() < Duration::from_secs(10))
                .map(|(_, id)| id.clone())
        };
        let id = match &recent_panic {
            Some(id) => {
                let p = self.dir.join(format!("{id}.txt"));
                let old = fs::read_to_string(&p).unwrap_or_default();
                let (head, tail) = old
                    .split_once("\nSon günlük satırları:")
                    .unwrap_or((&old, ""));
                let body = format!(
                    "{head}\nArdından süreç kapandı.\n{}{note}\nSon günlük satırları:{tail}",
                    logs::redact(&analysis)
                );
                let _ = write_private(&p, &body);
                id.clone()
            }
            None => {
                let id = new_id(&self.dir, "cokme");
                let body = format!(
                    "{}\n{}{note}{}",
                    self.header("çökme"),
                    logs::redact(&analysis),
                    self.tail()
                );
                self.write_report(&id, &body);
                id
            }
        };
        let _ = fs::rename(dump, self.dir.join(format!("{id}.dmp")));
        prune(&self.dir);
    }
}

impl minidumper::ServerHandler for Monitor {
    fn create_minidump_file(&self) -> Result<(fs::File, PathBuf), std::io::Error> {
        let p = self
            .dir
            .join(format!("yazılıyor-{}.dmp", std::process::id()));
        let _ = fs::remove_file(&p);
        let mut o = fs::OpenOptions::new();
        o.create(true).write(true).truncate(true).read(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        Ok((o.open(&p)?, p))
    }

    fn on_minidump_created(
        &self,
        result: Result<minidumper::MinidumpBinary, minidumper::Error>,
    ) -> minidumper::LoopAction {
        match result {
            Ok(mut b) => {
                let _ = b.file.flush();
                drop(b.file);
                self.on_dump(&b.path);
            }
            Err(e) => {
                let id = new_id(&self.dir, "cokme");
                let body = format!(
                    "{}\nBellek dökümü yazılamadı: {e}\n{}",
                    self.header("çökme"),
                    self.tail()
                );
                self.write_report(&id, &body);
            }
        }
        minidumper::LoopAction::Exit
    }

    fn on_message(&self, kind: u32, buffer: Vec<u8>) {
        let text = String::from_utf8_lossy(&buffer).replace('\0', "");
        match kind {
            MSG_HELLO => {
                let mut s = self.state.lock().unwrap();
                let (_pid, ver) = text.split_once('\n').unwrap_or((&text, ""));
                s.version = ver.to_string();
            }
            MSG_PANIC => self.on_panic(&text),
            MSG_HANG => self.on_hang(&text),
            MSG_HANG_END => self.on_hang_end(&text),
            _ => {}
        }
    }

    fn on_client_connected(&self, _n: usize) -> minidumper::LoopAction {
        self.connected.store(true, Ordering::Relaxed);
        minidumper::LoopAction::Continue
    }

    fn on_client_disconnected(&self, n: usize) -> minidumper::LoopAction {
        if n == 0 {
            minidumper::LoopAction::Exit
        } else {
            minidumper::LoopAction::Continue
        }
    }
}

/// İzleyici sürecin girişi (`main`, Tauri'den önce).
pub fn monitor_main(args: &[String]) -> i32 {
    let [sock, data] = args else {
        return 2;
    };
    let dir = reports_dir(Path::new(data));
    if logs::create_private_dir(&dir).is_err() {
        return 1;
    }
    prune(&dir);
    let Ok(mut server) =
        minidumper::Server::with_name(minidumper::SocketName::Path(Path::new(sock)))
    else {
        return 1;
    };
    let shutdown = Arc::new(AtomicBool::new(false));
    let connected = Arc::new(AtomicBool::new(false));
    let monitor = Monitor {
        logs: logs::dir_for(&Path::new(data).join("akis.db")),
        dir,
        state: Mutex::default(),
        exe_stamp: exe_stamp(),
        connected: connected.clone(),
    };
    // Ana süreç bağlanmazsa izleyici kalmasın.
    {
        let shutdown = shutdown.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(15));
            if !connected.load(Ordering::Relaxed) {
                shutdown.store(true, Ordering::Relaxed);
            }
        });
    }
    let r = server.run(Box::new(monitor), &shutdown, None);
    let _ = fs::remove_file(sock);
    i32::from(r.is_err())
}

fn os_line() -> String {
    #[cfg(target_os = "macos")]
    {
        let v = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        format!("macOS {v}")
    }
    #[cfg(not(target_os = "macos"))]
    {
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    }
}

/// Dökümü çözer: çökme nedeni ve çöken iş parçacığının çerçeveleri.
fn analyze(dump: &Path, same_exe: bool) -> String {
    let rt = match tokio::runtime::Builder::new_current_thread().build() {
        Ok(rt) => rt,
        Err(e) => return format!("Döküm çözülemedi: {e}\n"),
    };
    rt.block_on(async {
        let md = match minidump::Minidump::read_path(dump) {
            Ok(m) => m,
            Err(e) => return format!("Döküm okunamadı: {e}\n"),
        };
        let provider =
            minidump_unwind::Symbolizer::new(minidump_unwind::simple_symbol_supplier(Vec::new()));
        let state = match minidump_processor::process_minidump(&md, &provider).await {
            Ok(s) => s,
            Err(e) => return format!("Döküm çözülemedi: {e}\n"),
        };
        let mut out = String::new();
        if let Some(e) = &state.exception_info {
            out.push_str(&format!("Neden: {} (adres {:#x})\n", e.reason, e.address.0));
        }
        let idx = state.requesting_thread.unwrap_or(0);
        let Some(thread) = state.threads.get(idx) else {
            return out;
        };
        out.push_str(&format!(
            "\nÇöken iş parçacığı #{idx}{}:\n",
            thread
                .thread_name
                .as_deref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default()
        ));
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        for (n, f) in thread.frames.iter().take(48).enumerate() {
            use minidump::Module;
            let line = match &f.module {
                Some(m) => {
                    let file = m.code_file();
                    let mut name = file.rsplit(['/', '\\']).next().unwrap_or(&file).to_string();
                    // macOS'ta ASCII dışı yoldaki ("Akış.app") ana programın adı dökümde boş kalır.
                    if name.is_empty()
                        && let Some(own) = &own
                    {
                        name = own.clone();
                    }
                    let off = f.instruction.saturating_sub(m.base_address());
                    let sym = (same_exe && own.as_deref() == Some(name.as_str()))
                        .then(|| resolve_own(off))
                        .flatten();
                    match sym {
                        Some(s) => format!("{name} {s}"),
                        None => format!("{name} + {off:#x}"),
                    }
                }
                None => format!("{:#x}", f.instruction),
            };
            out.push_str(&format!("  {n:>2} {line}\n"));
        }
        out
    })
}

/// Akış'ın kendi programındaki göreli adresi bu süreçteki aynı programın sembolleriyle adlandırır.
fn resolve_own(offset: u64) -> Option<String> {
    let base = own_base()?;
    let mut found = None;
    backtrace::resolve((base + offset as usize) as *mut std::ffi::c_void, |s| {
        if found.is_none()
            && let Some(name) = s.name()
        {
            let at = match (s.filename(), s.lineno()) {
                (Some(f), Some(l)) => format!(
                    " ({}:{l})",
                    f.file_name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default()
                ),
                _ => String::new(),
            };
            found = Some(format!("{name:#}{at}"));
        }
    });
    found
}

#[cfg(unix)]
fn own_base() -> Option<usize> {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    #[allow(unsafe_code)]
    let ok = unsafe { libc::dladdr(own_base as *const std::ffi::c_void, &mut info) };
    (ok != 0 && !info.dli_fbase.is_null()).then_some(info.dli_fbase as usize)
}

#[cfg(windows)]
fn own_base() -> Option<usize> {
    #[allow(unsafe_code)]
    let h =
        unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    (!h.is_null()).then_some(h as usize)
}

/// En yeni `KEEP` raporu tutar; yarım kalmış döküm ve örnek dosyalarını siler.
fn prune(dir: &Path) {
    let mut ids: Vec<String> = list_ids(dir);
    ids.sort_unstable_by(|a, b| b.cmp(a));
    for id in ids.iter().skip(KEEP) {
        let _ = fs::remove_file(dir.join(format!("{id}.txt")));
        let _ = fs::remove_file(dir.join(format!("{id}.dmp")));
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|a| a > Duration::from_secs(600));
            if old && (name.starts_with("yazılıyor-") || name.starts_with("örnek-")) {
                let _ = fs::remove_file(e.path());
            }
            // Raporu silinmiş döküm kalmasın.
            if let Some(id) = name.strip_suffix(".dmp")
                && valid_id(id)
                && !dir.join(format!("{id}.txt")).exists()
            {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

fn list_ids(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".txt")
                .filter(|id| valid_id(id))
                .map(str::to_string)
        })
        .collect()
}

/// `YYYYMMDD-HHMMSS-<tür>[-n]`; dosya adı dışarıdan gelmez, yine de yol parçası kabul edilmez.
fn valid_id(id: &str) -> bool {
    let mut parts = id.splitn(4, '-');
    let (Some(d), Some(t), Some(kind)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    digits(d, 8)
        && digits(t, 6)
        && matches!(kind, "cokme" | "donma" | "panik")
        && parts
            .next()
            .is_none_or(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

// ---------------------------------------------------------------- arayüz komutları

#[derive(Serialize)]
pub struct ReportInfo {
    id: String,
    kind: &'static str,
    /// `2026-12-09 13:07:06`
    time: String,
    dump_bytes: Option<u64>,
    new: bool,
}

#[derive(Serialize)]
pub struct Reports {
    reports: Vec<ReportInfo>,
    can_send: bool,
    logs: bool,
}

fn dirs() -> Result<(PathBuf, PathBuf), String> {
    let data = data_dir().ok_or("Veri klasörü bulunamadı.")?;
    Ok((reports_dir(&data), logs::dir_for(&data.join("akis.db"))))
}

const SEEN: &str = ".son-bakış";

#[tauri::command(async)]
pub fn crash_reports() -> Result<Reports, String> {
    let (dir, logs_dir) = dirs()?;
    let seen = fs::read_to_string(dir.join(SEEN)).unwrap_or_default();
    let mut ids = list_ids(&dir);
    ids.sort_unstable_by(|a, b| b.cmp(a));
    let reports = ids
        .into_iter()
        .map(|id| {
            let kind = match id.split('-').nth(2) {
                Some("cokme") => "crash",
                Some("donma") => "hang",
                _ => "panic",
            };
            let time = format!(
                "{}-{}-{} {}:{}:{}",
                &id[0..4],
                &id[4..6],
                &id[6..8],
                &id[9..11],
                &id[11..13],
                &id[13..15]
            );
            ReportInfo {
                dump_bytes: fs::metadata(dir.join(format!("{id}.dmp")))
                    .ok()
                    .map(|m| m.len()),
                new: id.as_str() > seen.trim(),
                kind,
                time,
                id,
            }
        })
        .collect();
    Ok(Reports {
        reports,
        can_send: REPORT_URL.is_some_and(|u| !u.is_empty()),
        logs: logs_dir.join("akis.log").is_file(),
    })
}

fn report_path(id: &str, ext: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("Geçersiz rapor.".into());
    }
    let p = dirs()?.0.join(format!("{id}.{ext}"));
    Ok(p)
}

#[tauri::command]
pub fn crash_report(id: String) -> Result<String, String> {
    fs::read_to_string(report_path(&id, "txt")?).map_err(|_| "Rapor bulunamadı.".into())
}

#[tauri::command]
pub fn mark_crash_reports_seen() -> Result<(), String> {
    let dir = dirs()?.0;
    if let Some(newest) = list_ids(&dir).into_iter().max() {
        write_private(&dir.join(SEEN), &newest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn delete_crash_report(id: String) -> Result<(), String> {
    let _ = fs::remove_file(report_path(&id, "dmp")?);
    fs::remove_file(report_path(&id, "txt")?).map_err(|_| "Rapor bulunamadı.".into())
}

#[tauri::command]
pub fn copy_crash_report(id: String) -> Result<(), String> {
    let text = crash_report(id)?;
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|_| "Pano kullanılamıyor.".into())
}

#[tauri::command]
pub fn reveal_crash_report(id: String) -> Result<(), String> {
    crate::reveal(&report_path(&id, "txt")?).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_logs() -> Result<(), String> {
    let p = dirs()?.1.join("akis.log");
    if !p.is_file() {
        return Err("Henüz günlük yok.".into());
    }
    crate::reveal(&p).map_err(|e| e.to_string())
}

/// "Sorun bildir" (P12): sistem bilgisi ve son günlük satırları, kullanıcı kopyalasın diye.
/// Günlük `logs::redact`'tan geçer; hiçbir yere gönderilmez.
#[tauri::command(async)]
pub fn problem_report() -> String {
    let tail = dirs()
        .map(|(_, logs)| logs::redact(&logs::tail(&logs, 200)))
        .unwrap_or_default();
    format!(
        "Akış sorun bildirimi\nZaman: {}\nSürüm: {}\nİşletim sistemi: {}\nMimari: {}\nTaşınabilir kip: {}\n\nSon günlük satırları:\n{}\n",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S %z"),
        version_line(),
        os_line(),
        std::env::consts::ARCH,
        if crate::portable::dir().is_some() {
            "açık"
        } else {
            "kapalı"
        },
        if tail.trim().is_empty() {
            "(boş)".to_string()
        } else {
            tail
        },
    )
}

/// Kullanıcının onayıyla raporu (ve istenirse dökümü) derlemedeki adrese yollar.
#[tauri::command]
pub async fn send_crash_report(app: AppHandle, id: String, dump: bool) -> Result<(), String> {
    let url = REPORT_URL
        .filter(|u| !u.is_empty())
        .ok_or("Bu derlemede rapor gönderim adresi yok.")?;
    let text = crash_report(id.clone())?;
    let dump = if dump {
        let p = report_path(&id, "dmp")?;
        Some(fs::read(p).map_err(|_| "Bellek dökümü bulunamadı.")?)
    } else {
        None
    };
    use base64::Engine;
    let body = serde_json::json!({
        "id": id,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "report": text,
        "minidump": dump.map(|d| base64::engine::general_purpose::STANDARD.encode(d)),
    });
    let mut b = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("Akis/", env!("CARGO_PKG_VERSION")));
    match crate::update::proxy(&app) {
        Some(Some(p)) => {
            if let Ok(p) = reqwest::Proxy::all(p.as_str()) {
                b = b.proxy(p);
            }
        }
        Some(None) => b = b.no_proxy(),
        None => {}
    }
    let r = b
        .build()
        .map_err(|e| e.to_string())?
        .post(url)
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&body).map_err(|e| e.to_string())?)
        .send()
        .await
        .map_err(|_| "Rapor gönderilemedi; bağlantıyı denetleyin.".to_string())?;
    if !r.status().is_success() {
        return Err(format!(
            "Rapor gönderilemedi (sunucu {}).",
            r.status().as_u16()
        ));
    }
    log::info!(target: "akis", "rapor {id} gönderildi");
    let sent = report_path(&id, "txt")?;
    if let Ok(t) = fs::read_to_string(&sent)
        && !t.starts_with("Gönderildi:")
    {
        let stamp = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M");
        let _ = write_private(&sent, &format!("Gönderildi: {stamp}\n{t}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_ids_are_checked() {
        assert!(valid_id("20261209-130706-cokme"));
        assert!(valid_id("20261209-130706-donma-2"));
        assert!(!valid_id("20261209-130706-cokme-"));
        assert!(!valid_id("../20261209-130706-cokme"));
        assert!(!valid_id("20261209-130706-başka"));
        assert!(!valid_id("2026120-130706-panik"));
    }

    #[test]
    fn panic_hook_frames_are_dropped() {
        let bt = "   0: std::backtrace::Backtrace::create\n             at x.rs:1\n   1: core::panicking::panic_fmt\n             at y.rs:2\n   2: akis_desktop::a\n             at z.rs:3\n   3: main";
        assert_eq!(
            panic_frames(bt),
            "   2: akis_desktop::a\n             at z.rs:3\n   3: main"
        );
        assert_eq!(panic_frames("   0: a\n   1: b"), "   0: a\n   1: b");
    }

    #[test]
    fn old_reports_are_pruned() {
        let dir = std::env::temp_dir().join(format!("akis-rapor-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..13 {
            let id = format!("20261209-1300{i:02}-cokme");
            fs::write(dir.join(format!("{id}.txt")), "x").unwrap();
            fs::write(dir.join(format!("{id}.dmp")), "x").unwrap();
        }
        fs::write(dir.join("20261209-120000-panik.dmp"), "yetim").unwrap();
        prune(&dir);
        let mut ids = list_ids(&dir);
        ids.sort();
        assert_eq!(ids.len(), KEEP);
        assert_eq!(ids[0], "20261209-130003-cokme");
        assert!(!dir.join("20261209-130000-cokme.dmp").exists());
        assert!(!dir.join("20261209-120000-panik.dmp").exists());
        assert!(dir.join("20261209-130012-cokme.dmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
