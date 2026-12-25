//! Güç yönetimi: kuyruk sürerken bilgisayarı uyanık tutma (E04) ve kuyruk bitince yapılan
//! sistem işleri (E05).
//!
//! - macOS: `IOPMAssertionCreateWithName` ("PreventUserIdleSystemSleep"); ekran kapanabilir,
//!   sistem uyumaz. Kapak kapanınca veya kullanıcı uyutunca yine uyur.
//! - Windows: ayrı bir iş parçacığında `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)`.
//! - Linux: `systemd-inhibit --what=idle:sleep` alt süreci.

use std::io;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::schedule::AfterQueue;

/// Bu sistemde hazırda bekletme sunulur mu (macOS'ta kullanıcıya açık bir hazırda bekletme yok).
pub const CAN_HIBERNATE: bool = !cfg!(target_os = "macos");

/// Var olduğu sürece sistem kendiliğinden uyumaz.
pub struct KeepAwake {
    _guard: imp::Guard,
}

impl KeepAwake {
    /// `reason` sistemin güç ekranında görünür (ör. `pmset -g assertions`). ASCII olmalı:
    /// `pmset` ASCII dışı harfli adı boş gösterir.
    pub fn new(reason: &str) -> io::Result<Self> {
        imp::Guard::new(reason).map(|g| Self { _guard: g })
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CString, c_char, c_void};
    use std::io;

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100;
    const LEVEL_ON: u32 = 255;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(a: *const c_void, s: *const c_char, enc: u32) -> CFStringRef;
        fn CFRelease(p: *const c_void);
    }
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    fn cfstr(s: &str) -> io::Result<CFStringRef> {
        let c = CString::new(s).map_err(io::Error::other)?;
        // SAFETY: geçerli, NUL ile biten C dizgesi; dönen nesne çağıranca bırakılır.
        let r = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
        if r.is_null() {
            return Err(io::Error::other("CFString oluşturulamadı"));
        }
        Ok(r)
    }

    pub struct Guard(u32);

    impl Guard {
        pub fn new(reason: &str) -> io::Result<Self> {
            let kind = cfstr("PreventUserIdleSystemSleep")?;
            let name = match cfstr(reason) {
                Ok(n) => n,
                Err(e) => {
                    // SAFETY: yukarıda oluşturuldu.
                    unsafe { CFRelease(kind) };
                    return Err(e);
                }
            };
            let mut id = 0u32;
            // SAFETY: iki geçerli CFString ve yazılabilir kimlik; dizgeler sonra bırakılır.
            let rc = unsafe { IOPMAssertionCreateWithName(kind, LEVEL_ON, name, &mut id) };
            unsafe {
                CFRelease(kind);
                CFRelease(name);
            }
            if rc != 0 {
                return Err(io::Error::other(format!("IOPMAssertion hatası {rc:#x}")));
            }
            Ok(Self(id))
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: kimlik IOPMAssertionCreateWithName'den geldi, bir kez bırakılır.
            unsafe { IOPMAssertionRelease(self.0) };
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::sync::mpsc;

    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    /// Durum, onu koyan iş parçacığı yaşadıkça geçerlidir; bu yüzden ayrı bir iş parçacığı.
    pub struct Guard(Option<mpsc::Sender<()>>);

    impl Guard {
        pub fn new(_reason: &str) -> io::Result<Self> {
            let (tx, rx) = mpsc::channel::<()>();
            let (ok_tx, ok_rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("akis-uyanik".into())
                .spawn(move || {
                    // SAFETY: yalnızca bayrak alan sistem çağrısı.
                    let prev =
                        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                    let _ = ok_tx.send(prev != 0);
                    let _ = rx.recv();
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                })?;
            match ok_rx.recv() {
                Ok(true) => Ok(Self(Some(tx))),
                _ => Err(io::Error::other("SetThreadExecutionState başarısız")),
            }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.take();
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use std::io;
    use std::process::{Child, Command, Stdio};

    pub struct Guard(Child);

    impl Guard {
        pub fn new(reason: &str) -> io::Result<Self> {
            Command::new("systemd-inhibit")
                .args([
                    "--what=idle:sleep",
                    "--who=Akış",
                    &format!("--why={reason}"),
                    "--mode=block",
                    "sleep",
                    "infinity",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(Self)
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// Dosyayı veya klasörü varsayılan uygulamasıyla açar.
///
/// Kendini belge gibi gösteren programı açmaz ([`crate::safety`]).
pub fn open_path(path: &Path) -> io::Result<()> {
    if crate::safety::is_dangerous(path) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "dosya kendini belge gibi gösteren bir program",
        ));
    }
    let mut c = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("explorer");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    c.spawn().map(|_| ())
}

/// Kuyruk bitince yapılacak sistem işinin komutu (Quit ve Open uygulamaya kalır).
pub fn system_command(action: &AfterQueue) -> Option<(&'static str, Vec<&'static str>)> {
    let (prog, args): (&str, &[&str]) = match action {
        AfterQueue::Nothing | AfterQueue::Open { .. } | AfterQueue::Quit => return None,
        #[cfg(target_os = "macos")]
        AfterQueue::Sleep => ("pmset", &["sleepnow"]),
        #[cfg(target_os = "macos")]
        AfterQueue::Hibernate => return None,
        #[cfg(target_os = "macos")]
        AfterQueue::Shutdown => (
            "osascript",
            &["-e", "tell application \"System Events\" to shut down"],
        ),
        #[cfg(windows)]
        AfterQueue::Sleep => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        #[cfg(windows)]
        AfterQueue::Hibernate => ("shutdown", &["/h"]),
        #[cfg(windows)]
        AfterQueue::Shutdown => ("shutdown", &["/s", "/t", "0"]),
        #[cfg(all(unix, not(target_os = "macos")))]
        AfterQueue::Sleep => ("systemctl", &["suspend"]),
        #[cfg(all(unix, not(target_os = "macos")))]
        AfterQueue::Hibernate => ("systemctl", &["hibernate"]),
        #[cfg(all(unix, not(target_os = "macos")))]
        AfterQueue::Shutdown => ("systemctl", &["poweroff"]),
    };
    Some((prog, args.to_vec()))
}

/// Uyutma, hazırda bekletme veya kapatma. Geri sayım çağırana kalır.
pub fn run_system_action(action: &AfterQueue) -> io::Result<()> {
    match action {
        AfterQueue::Open { path } => open_path(path),
        _ => {
            let Some((prog, args)) = system_command(action) else {
                return Ok(());
            };
            let out = Command::new(prog).args(&args).output()?;
            if out.status.success() {
                Ok(())
            } else {
                Err(io::Error::other(
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                ))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// E04: Bilgisayarı uykudan uyandırma zamanlayıcısı (Windows / macOS / Linux)
// ---------------------------------------------------------------------------

/// Bir sonraki kuyruk başlangıcı için platforma özgü uyandırma planı (E04).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeSchedulePlan {
    pub at_unix_secs: i64,
    pub platform: String,
    pub command: String,
    pub args: Vec<String>,
    pub requires_elevation: bool,
    pub summary: String,
}

/// Unix zaman damgasını macOS `pmset schedule wakeorpoweron` biçimine (`MM/dd/yy HH:mm:ss`) çevirir.
pub fn format_macos_pmset_time(unix_secs: i64) -> Result<String, String> {
    let ts = jiff::Timestamp::from_second(unix_secs)
        .map_err(|e| format!("Geçersiz zaman damgası: {e}"))?;
    let local = ts.to_zoned_datetime(jiff::tz::TimeZone::system());
    let year_2 = local.year().rem_euclid(100);
    Ok(format!(
        "{:02}/{:02}/{:02} {:02}:{:02}:{:02}",
        local.month(),
        local.day(),
        year_2,
        local.hour(),
        local.minute(),
        local.second()
    ))
}

/// Verilen Unix zamanında sistemi uykudan uyandırma planı üretir (E04).
pub fn plan_wake_schedule(unix_secs: i64) -> Result<WakeSchedulePlan, String> {
    if unix_secs <= 0 {
        return Err("Uyandırma zamanı pozitif bir Unix zaman damgası olmalıdır.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let when = format_macos_pmset_time(unix_secs)?;
        Ok(WakeSchedulePlan {
            at_unix_secs: unix_secs,
            platform: "macos".into(),
            command: "pmset".into(),
            args: vec!["schedule".into(), "wakeorpoweron".into(), when.clone()],
            requires_elevation: true,
            summary: format!("sudo pmset schedule wakeorpoweron \"{when}\""),
        })
    }
    #[cfg(target_os = "linux")]
    {
        Ok(WakeSchedulePlan {
            at_unix_secs: unix_secs,
            platform: "linux".into(),
            command: "rtcwake".into(),
            args: vec![
                "--mode".into(),
                "no".into(),
                "--time".into(),
                unix_secs.to_string(),
            ],
            requires_elevation: true,
            summary: format!("sudo rtcwake --mode no --time {unix_secs}"),
        })
    }
    #[cfg(windows)]
    {
        Ok(WakeSchedulePlan {
            at_unix_secs: unix_secs,
            platform: "windows".into(),
            command: "SetWaitableTimer".into(),
            args: vec![unix_secs.to_string()],
            requires_elevation: false,
            summary: format!("Win32 SetWaitableTimer(fResume=TRUE, unix={unix_secs})"),
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        Err("Bu platformda uykudan uyandırma desteklenmiyor.".into())
    }
}

/// `pmset -g sched` çıktısındaki zamanlanmış uyandırma satırlarını ayrıştırır.
pub fn parse_macos_pmset_sched(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| {
            let low = l.to_ascii_lowercase();
            (low.contains("wake") || low.contains("poweron")) && !low.starts_with("scheduled")
        })
        .map(str::to_string)
        .collect()
}

/// İşletim sisteminde şu an kayıtlı uykudan uyandırma zamanlarını okur.
pub fn list_scheduled_wakes() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        Command::new("pmset")
            .args(["-g", "sched"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_macos_pmset_sched(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/sys/class/rtc/rtc0/wakealarm")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "0")
            .into_iter()
            .collect()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
    }
}

/// Unix saniyesini Windows FILETIME'a çevirir (1601-01-01 UTC'den 100 ns).
/// `SetWaitableTimer`'a pozitif verilince mutlak zaman olur.
pub fn unix_to_filetime(unix_secs: i64) -> i64 {
    (unix_secs + 11_644_473_600) * 10_000_000
}

/// Windows yerel uykudan uyandırma zamanlayıcısı (`CreateWaitableTimerW` + `SetWaitableTimer` `fResume=1`).
/// Yönetici izni gerektirmez; düşürülünce zamanlayıcı iptal edilir. Süreç kapanınca da biter:
/// uyandırma ancak Akış (tepside de olsa) açıkken çalışır.
#[cfg(windows)]
pub struct WakeTimerGuard {
    handle: *mut std::ffi::c_void,
}

#[cfg(windows)]
unsafe impl Send for WakeTimerGuard {}

#[cfg(windows)]
impl WakeTimerGuard {
    pub fn schedule_after_secs(secs: u64) -> io::Result<Self> {
        // Göreli süre: 100 nanosaniyelik negatif birim.
        Self::arm(-(secs.min(365 * 86_400) as i64) * 10_000_000)
    }

    /// Verilen Unix zamanında uyandırır. Mutlak zaman: göreli süre uykuda geçen zamanı
    /// saymayabilir, sistem saati değişince de kayar.
    pub fn schedule_at_unix(unix_secs: i64) -> io::Result<Self> {
        Self::arm(unix_to_filetime(unix_secs))
    }

    fn arm(due_100ns: i64) -> io::Result<Self> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateWaitableTimerW(
                attrs: *const std::ffi::c_void,
                manual_reset: i32,
                name: *const u16,
            ) -> *mut std::ffi::c_void;
            fn SetWaitableTimer(
                timer: *mut std::ffi::c_void,
                due_time: *const i64,
                period: i32,
                completion: *const std::ffi::c_void,
                arg: *const std::ffi::c_void,
                resume: i32,
            ) -> i32;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        // SAFETY: NULL ad/öznitelik ile standart anonim beklenebilir zamanlayıcı.
        let handle = unsafe { CreateWaitableTimerW(std::ptr::null(), 1, std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let ok = unsafe {
            SetWaitableTimer(
                handle,
                &due_100ns,
                0,
                std::ptr::null(),
                std::ptr::null(),
                1, // fResume = TRUE (uykudan uyandır)
            )
        };
        if ok == 0 {
            let e = io::Error::last_os_error();
            unsafe { CloseHandle(handle) };
            return Err(e);
        }
        Ok(Self { handle })
    }
}

#[cfg(windows)]
impl Drop for WakeTimerGuard {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CancelWaitableTimer(timer: *mut std::ffi::c_void) -> i32;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        unsafe {
            CancelWaitableTimer(self.handle);
            CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_counts_100ns_from_1601() {
        // Unix başlangıcı FILETIME'da 116444736000000000; 2026-12-17 03:00:00 UTC.
        assert_eq!(unix_to_filetime(0), 116_444_736_000_000_000);
        assert_eq!(
            unix_to_filetime(1_797_476_400),
            116_444_736_000_000_000 + 1_797_476_400 * 10_000_000
        );
        assert!(unix_to_filetime(1) > 0, "mutlak zaman pozitif olmalı");
    }

    #[test]
    fn commands_never_run_for_app_level_actions() {
        assert!(system_command(&AfterQueue::Nothing).is_none());
        assert!(system_command(&AfterQueue::Quit).is_none());
        assert!(system_command(&AfterQueue::Open { path: "/x".into() }).is_none());
        assert!(system_command(&AfterQueue::Shutdown).is_some());
        assert!(system_command(&AfterQueue::Sleep).is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keep_awake_shows_in_pmset_and_goes_away() {
        let reason = format!("Akis test {}", std::process::id());
        let listed = || {
            let out = Command::new("pmset")
                .args(["-g", "assertions"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).contains(&reason)
        };
        let g = KeepAwake::new(&reason).unwrap();
        assert!(listed());
        drop(g);
        assert!(!listed());
    }

    #[test]
    fn wake_schedule_plans_and_parses_pmset_output() {
        let ts = 1_800_000_000i64;
        let formatted = format_macos_pmset_time(ts).unwrap();
        // MM/dd/yy HH:mm:ss = 17 karakter
        assert_eq!(formatted.len(), 17, "{formatted}");
        assert_eq!(&formatted[2..3], "/");
        assert_eq!(&formatted[5..6], "/");
        assert_eq!(&formatted[8..9], " ");
        assert_eq!(&formatted[11..12], ":");
        assert_eq!(&formatted[14..15], ":");

        let plan = plan_wake_schedule(ts).unwrap();
        assert_eq!(plan.at_unix_secs, ts);
        assert!(!plan.command.is_empty());
        assert!(!plan.args.is_empty());
        assert!(plan_wake_schedule(0).is_err());

        let sample = "Scheduled power events:\n [0]  wakeorpoweron at 12/15/2026 03:00:00 by Akis\n [1]  sleep at 12/15/2026 05:00:00\n";
        let events = parse_macos_pmset_sched(sample);
        assert_eq!(events.len(), 1);
        assert!(events[0].contains("wakeorpoweron"));

        // Canlı okuma (hata fırlatmamalı).
        let _ = list_scheduled_wakes();
    }
}
