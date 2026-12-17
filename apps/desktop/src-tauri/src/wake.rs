//! Kuyruk için bilgisayarı uykudan uyandırma: yönetici onayıyla kurma ve kaldırma (E04).
//!
//! - macOS: `pmset schedule wakeorpoweron` yönetici ister. Akış komutu kendisi çalıştırmaz;
//!   sistemin parola penceresini açar (`osascript … with administrator privileges`), parolayı
//!   kullanıcı girer, Akış görmez. Uyandırmalar "Akis" sahibiyle kurulur; yalnızca onlar
//!   listelenir ve yenisi kurulurken eskileri aynı onayda kaldırılır.
//! - Linux: aynı iş `pkexec rtcwake` ile (polkit penceresi). RTC'de tek alarm olduğundan yenisi
//!   eskisinin yerine geçer.
//! - Windows: `SetWaitableTimer` (`fResume`) yönetici istemez, ama süreçle yaşar: uyandırma
//!   ancak Akış (tepside de olsa) açıkken çalışır. Kurulan zaman ayarlara yazılır, Akış yeniden
//!   açılınca `restore` ile yeniden kurulur. Windows güç seçeneklerinde "uyandırma
//!   zamanlayıcılarına izin ver" kapalıysa sistem uyanmaz.
//! - Kuyruk başlamadan 1 dakika önce uyandırılır (ağın gelmesi için). Tek seferliktir; yinelenen
//!   zamanlamada her seferinde yeniden kurulur (macOS'un `pmset repeat`'i tek kayıtlık ve
//!   başka uygulamaların kaydını ezer).

use crate::{Mgr, err};
use tauri::State;

/// Windows'ta kurulan uyandırmanın zamanı (Unix saniyesi); yeniden açılışta kurulur.
#[cfg(windows)]
const WAKE_KEY: &str = "windows_wake_at";

/// Akış'ın uyandırmalarının sahibi (`pmset -g sched` çıktısında `by 'Akis'`).
#[cfg(any(target_os = "macos", test))]
const OWNER: &str = "Akis";
/// Kuyruk başlamadan bu kadar önce uyandırılır.
const LEAD_SECS: i64 = 60;

/// `pmset -g sched` satırından Akış'ın uyandırmasını çıkarır: (tür, `MM/dd/yy HH:mm:ss`).
#[cfg(any(target_os = "macos", test))]
fn parse_own(line: &str) -> Option<(String, String)> {
    if !line.contains(&format!("by '{OWNER}'")) {
        return None;
    }
    // " [0]  wakepoweron at 12/15/2026 03:00:00 by 'Akis'"
    let rest = line.split_once(']')?.1.trim();
    let (kind, rest) = rest.split_once(' ')?;
    let rest = rest.trim().strip_prefix("at ")?;
    let mut parts = rest.split_whitespace();
    let (date, time) = (parts.next()?, parts.next()?);
    let d: Vec<&str> = date.split('/').collect();
    if d.len() != 3 || time.split(':').count() != 3 {
        return None;
    }
    let year = if d[2].len() == 4 { &d[2][2..] } else { d[2] };
    let when = format!("{}/{}/{} {time}", d[0], d[1], year);
    if !safe_when(&when) || !kind.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // `pmset -g sched` "wakeorpoweron"ı "wakepoweron" diye yazar; iptalde kurulan ad gerekir.
    let kind = if kind == "wakepoweron" {
        "wakeorpoweron"
    } else {
        kind
    };
    Some((kind.to_string(), when))
}

/// Komuta yalnızca rakam, `/`, `:` ve boşluk girer.
#[cfg(any(target_os = "macos", test))]
fn safe_when(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_digit() || c == '/' || c == ':' || c == ' ')
}

/// Yönetici onayıyla çalışacak kabuk betiği: eski Akış uyandırmaları kaldırılır, istenirse yenisi
/// kurulur.
#[cfg(any(target_os = "macos", test))]
fn pmset_script(old: &[(String, String)], new: Option<&str>) -> String {
    let mut cmds: Vec<String> = old
        .iter()
        .map(|(kind, when)| {
            format!("/usr/bin/pmset schedule cancel {kind} '{when}' {OWNER} >/dev/null 2>&1")
        })
        .collect();
    if let Some(when) = new {
        cmds.push(format!(
            "/usr/bin/pmset schedule wakeorpoweron '{when}' {OWNER}"
        ));
    } else {
        cmds.push("true".into());
    }
    cmds.join("; ")
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::process::Command;

    pub fn own() -> Vec<(String, String)> {
        Command::new("/usr/bin/pmset")
            .args(["-g", "sched"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter_map(parse_own)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn listed() -> Vec<String> {
        own().into_iter().map(|(_, when)| when).collect()
    }

    pub fn apply(at_secs: Option<i64>) -> Result<(), String> {
        let new = match at_secs {
            Some(s) => {
                let w = akis_core::power::format_macos_pmset_time(s)?;
                if !safe_when(&w) {
                    return Err(format!("Beklenmeyen zaman biçimi: {w}"));
                }
                Some(w)
            }
            None => None,
        };
        let script = pmset_script(&own(), new.as_deref());
        let prompt = if new.is_some() {
            "Akış, kuyruğu başlatmak için bilgisayarı uykudan uyandırmayı ayarlamak istiyor."
        } else {
            "Akış, kurduğu uykudan uyandırmayı kaldırmak istiyor."
        };
        // Betikte yalnızca sabit metin ve denetlenmiş zaman var; AppleScript dizgesine çift
        // tırnak ya da ters bölü girmez.
        let apple = format!(
            "do shell script \"{script}\" with prompt \"{prompt}\" with administrator privileges"
        );
        let out = Command::new("/usr/bin/osascript")
            .args(["-e", &apple])
            .output()
            .map_err(err)?;
        if out.status.success() {
            return Ok(());
        }
        let msg = String::from_utf8_lossy(&out.stderr);
        if msg.contains("-128") {
            return Err("Yönetici onayı verilmedi.".into());
        }
        Err(format!("Uyandırma ayarlanamadı: {}", msg.trim()))
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::process::Command;

    pub fn listed() -> Vec<String> {
        akis_core::power::list_scheduled_wakes()
    }

    fn rtcwake() -> Result<&'static str, String> {
        ["/usr/sbin/rtcwake", "/sbin/rtcwake", "/usr/bin/rtcwake"]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists())
            .ok_or_else(|| "rtcwake bulunamadı (util-linux paketi).".to_string())
    }

    pub fn apply(at_secs: Option<i64>) -> Result<(), String> {
        let bin = rtcwake()?;
        let args: Vec<String> = match at_secs {
            Some(s) => vec!["--mode".into(), "no".into(), "--time".into(), s.to_string()],
            None => vec!["--mode".into(), "disable".into()],
        };
        let out = Command::new("pkexec")
            .arg(bin)
            .args(&args)
            .output()
            .map_err(|e| format!("pkexec çalıştırılamadı: {e}"))?;
        match out.status.code() {
            Some(0) => Ok(()),
            // pkexec: 126 = kullanıcı vazgeçti, 127 = yetki verilmedi.
            Some(126) | Some(127) => Err("Yönetici onayı verilmedi.".into()),
            _ => Err(format!(
                "Uyandırma ayarlanamadı: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
        }
    }
}

#[cfg(windows)]
mod imp {
    use akis_core::power::WakeTimerGuard;
    use std::sync::Mutex;

    /// Kurulu zamanlayıcı ve zamanı; düşürülünce iptal olur.
    static ARMED: Mutex<Option<(i64, WakeTimerGuard)>> = Mutex::new(None);

    pub fn listed() -> Vec<String> {
        let now = super::now_secs();
        ARMED
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(at, _)| *at > now)
            .map(|(at, _)| vec![at.to_string()])
            .unwrap_or_default()
    }

    pub fn apply(at_secs: Option<i64>) -> Result<(), String> {
        let mut armed = ARMED.lock().unwrap();
        // Önce eskisi iptal edilir: Akış'ın tek uyandırması olur.
        *armed = None;
        if let Some(at) = at_secs {
            let timer = WakeTimerGuard::schedule_at_unix(at)
                .map_err(|e| format!("Uyandırma ayarlanamadı: {e}"))?;
            *armed = Some((at, timer));
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod imp {
    pub fn listed() -> Vec<String> {
        Vec::new()
    }

    pub fn apply(_at_secs: Option<i64>) -> Result<(), String> {
        Err("Bu sistemde uyandırma yönetici izni istemez.".into())
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Windows: kurulan zamanı yazar (`None` = kaldırıldı).
#[cfg(windows)]
fn remember(m: &Mgr, at: Option<i64>) {
    if let Err(e) = m.store().set_setting(WAKE_KEY, &at) {
        log::warn!(target: "akis", "uyandırma zamanı kaydedilemedi: {e}");
    }
}

/// Windows: zamanlayıcı süreçle bitti; kayıtlı uyandırma ileride ise yeniden kurulur, geçmişse
/// silinir. Açılışta çağrılır.
#[cfg(windows)]
pub fn restore(m: &Mgr) {
    let at: Option<i64> = m
        .store()
        .setting::<Option<i64>>(WAKE_KEY)
        .ok()
        .flatten()
        .flatten();
    match at {
        Some(at) if at > now_secs() + 30 => match imp::apply(Some(at)) {
            Ok(()) => log::info!(target: "akis", "uykudan uyandırma yeniden kuruldu"),
            Err(e) => log::warn!(target: "akis", "{e}"),
        },
        Some(_) => remember(m, None),
        None => {}
    }
}

/// Akış'ın kurduğu uyandırmalar (macOS'ta `MM/dd/yy HH:mm:ss`, Linux ve Windows'ta Unix saniyesi).
#[tauri::command]
pub fn power_own_wakes() -> Vec<String> {
    imp::listed()
}

/// Kuyruğun başlangıcından (Unix ms) 1 dakika önce uyandırmayı kurar; macOS ve Linux'ta
/// yönetici onayı istenir.
#[tauri::command]
pub async fn power_schedule_wake(m: State<'_, Mgr>, start_ms: i64) -> Result<Vec<String>, String> {
    let at = start_ms / 1000 - LEAD_SECS;
    if at <= now_secs() + 30 {
        return Err("Uyandırma zamanı çok yakın ya da geçmiş.".into());
    }
    tauri::async_runtime::spawn_blocking(move || imp::apply(Some(at)))
        .await
        .map_err(err)??;
    #[cfg(windows)]
    remember(&m, Some(at));
    #[cfg(not(windows))]
    let _ = m;
    Ok(imp::listed())
}

/// Akış'ın kurduğu uyandırmaları kaldırır; macOS ve Linux'ta yönetici onayı istenir.
#[tauri::command]
pub async fn power_cancel_wakes(m: State<'_, Mgr>) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| imp::apply(None))
        .await
        .map_err(err)??;
    #[cfg(windows)]
    remember(&m, None);
    #[cfg(not(windows))]
    let _ = m;
    Ok(imp::listed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_own_wakes_are_read() {
        let out = "Scheduled power events:\n [0]  wake at 12/11/2026 20:46:25 by 'com.apple.alarm.x'\n [1]  wakepoweron at 12/15/2026 03:00:00 by 'Akis'\n [2]  sleep at 12/15/2026 05:00:00 by 'Akis'\n";
        let own: Vec<_> = out.lines().filter_map(parse_own).collect();
        assert_eq!(
            own,
            vec![
                ("wakeorpoweron".to_string(), "12/15/26 03:00:00".to_string()),
                ("sleep".to_string(), "12/15/26 05:00:00".to_string()),
            ]
        );
        assert_eq!(
            parse_own(" [0]  wake at 12/15/2026 03:00:00 by 'Başka'"),
            None
        );
        assert_eq!(
            parse_own(" [0]  wake at 12/15/2026 03:00:00\" by 'Akis'"),
            None
        );
    }

    #[test]
    fn script_cancels_old_and_sets_new() {
        let old = vec![("wakeorpoweron".to_string(), "12/15/26 03:00:00".to_string())];
        let s = pmset_script(&old, Some("12/16/26 02:59:00"));
        assert_eq!(
            s,
            "/usr/bin/pmset schedule cancel wakeorpoweron '12/15/26 03:00:00' Akis >/dev/null 2>&1; /usr/bin/pmset schedule wakeorpoweron '12/16/26 02:59:00' Akis"
        );
        assert!(!s.contains('"') && !s.contains('\\'));
        assert!(pmset_script(&[], None).ends_with("true"));
        assert!(!safe_when("12/15/26 03:00:00'; rm"));
    }
}
