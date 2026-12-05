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
pub fn open_path(path: &Path) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
