//! Tarayıcı Native Messaging köprüsü (`--native-host`, M3: L11, §10).
//!
//! - Tarayıcı bu ikiliyi doğrudan başlatır; WebView/Tauri hiç kurulmaz (düşük bellek, hızlı açılış).
//! - Güvenlik (§10): çağıran uzantının kökenini (`chrome-extension://…` ya da Gecko kimliği)
//!   `BrowserConfig`'deki izinli listeyle doğrular.
//! - L11: Akış kapalıysa ve istek indirme / başlatma gerektiriyorsa Akış'ı `/startup` ile
//!   başlatıp en çok 20 sn boyunca IPC soketini bekler; hâlâ ulaşılamazsa `fallback: true`
//!   döner ki indirme tarayıcıda kalsın.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::browsers::{BrowserConfig, GECKO_ID};
use crate::ipc::{IpcResponse, MAX_FRAME};

pub const SWITCH: &str = "--native-host";
/// Uygulama kapalıyken başlatma bekleme üst sınırı (L11: ≈ 20 sn).
const LAUNCH_WAIT: Duration = Duration::from_secs(20);
/// Yerel sokete bağlanmayı denemek ucuzdur; uzun aralık her devre gecikme eklerdi.
const POLL_INTERVAL: Duration = Duration::from_millis(40);
/// Tarayıcı bu kadar süre önce açıldıysa Akış kendiliğinden başlatılmaz: oturum açılışında kendini geri
/// yükleyen Chrome'un ilettiği indirme Akış'ı bilgisayar açılır açılmaz başlatıyordu (31 Aralık 2026; açılıştan
/// 7 sn sonra). İndirme tarayıcıda kalır; Akış zaten açıksa istek her zamanki gibi iletilir.
const BROWSER_STARTUP_QUIET: Duration = Duration::from_secs(45);

/// Çağıran uzantı kökeni izinli mi? (§10: native host manifest kökenini ayrıca denetler.)
pub fn caller_allowed(args: &[String], cfg: &BrowserConfig) -> bool {
    // Akış'ın kendi teşhis çağrısı (L12).
    if args.iter().any(|a| a == "--self-test") {
        return true;
    }
    let allowed_origins = cfg.allowed_chromium_origins();
    for arg in args {
        let a = arg.trim();
        if a == GECKO_ID {
            return true;
        }
        if allowed_origins.iter().any(|o| o.eq_ignore_ascii_case(a)) {
            return true;
        }
    }
    false
}

/// Bu istek Akış kapalıysa kendiliğinden başlatmalı mı? (L11)
fn should_auto_launch(raw_json: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw_json) else {
        return false;
    };
    // Tıklama anındaki deneme uygulamayı açmaz; tarayıcı onaylayınca olağan istek açar.
    if val.get("hold").and_then(|v| v.as_bool()) == Some(true) {
        return false;
    }
    matches!(
        val.get("op").and_then(|v| v.as_str()),
        Some("add_download" | "add_batch" | "add_video" | "open_video" | "launch")
    ) || (val.get("op").and_then(|v| v.as_str()) == Some("action")
        && val.get("kind").and_then(|v| v.as_str()) == Some("open_main"))
}

fn read_stdio_frame<R: Read>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "geçersiz çerçeve boyutu",
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

fn write_stdio_frame<W: Write>(w: &mut W, payload: &[u8]) -> std::io::Result<()> {
    w.write_all(&(payload.len() as u32).to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

fn launch_akis_background() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = Command::new(exe)
        .arg("/startup")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Native messaging ana döngüsü (`main.rs` içinden Tauri kurulmadan çağrılır).
pub fn main(args: &[String]) -> i32 {
    let cfg = crate::browsers::load_config();
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return 1,
    };

    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();

    if !caller_allowed(args, &cfg) {
        let denied = IpcResponse::err("izin verilmeyen uzantı kökeni", true);
        if let Ok(bytes) = serde_json::to_vec(&denied) {
            let _ = write_stdio_frame(&mut stdout, &bytes);
        }
        return 3;
    }

    while let Ok(Some(req_bytes)) = read_stdio_frame(&mut stdin) {
        let resp_bytes = rt.block_on(forward_with_launch(&req_bytes));
        if write_stdio_frame(&mut stdout, &resp_bytes).is_err() {
            break;
        }
    }
    0
}

async fn forward_with_launch(req_bytes: &[u8]) -> Vec<u8> {
    if let Ok(resp) = crate::ipc::send_once(req_bytes).await {
        return resp;
    }
    if !should_auto_launch(req_bytes) {
        return serde_json::to_vec(&IpcResponse::err("Akış çalışmıyor", false)).unwrap_or_default();
    }
    if browser_age().is_some_and(|age| age < BROWSER_STARTUP_QUIET) {
        return serde_json::to_vec(&IpcResponse::err(
            "Tarayıcı yeni açıldı; Akış kendiliğinden başlatılmadı, indirme tarayıcıda bırakıldı.",
            true,
        ))
        .unwrap_or_default();
    }
    launch_akis_background();
    let deadline = Instant::now() + LAUNCH_WAIT;
    while Instant::now() < deadline {
        tokio::time::sleep(POLL_INTERVAL).await;
        if let Ok(resp) = crate::ipc::send_once(req_bytes).await {
            return resp;
        }
    }
    serde_json::to_vec(&IpcResponse::err(
        "Akış 20 saniye içinde yanıt vermedi; indirme tarayıcıda bırakıldı.",
        true,
    ))
    .unwrap_or_default()
}

/// Native host'u başlatan tarayıcı sürecinin yaşı (başlatıcı betik `exec` ettiği için üst süreç tarayıcıdır).
#[cfg(target_os = "macos")]
fn browser_age() -> Option<Duration> {
    let parent = unsafe { libc::getppid() };
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            parent,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    let started = std::time::UNIX_EPOCH
        + Duration::from_secs(info.pbi_start_tvsec)
        + Duration::from_micros(info.pbi_start_tvusec);
    std::time::SystemTime::now().duration_since(started).ok()
}

#[cfg(not(target_os = "macos"))]
fn browser_age() -> Option<Duration> {
    None
}

/// L12 teşhis: gerçek native host başlatıcısını alt süreç olarak çalıştırıp `ping` sınar.
pub fn self_test_host(launcher: &Path, _cfg: &BrowserConfig) -> Result<String, String> {
    let mut child = Command::new(launcher)
        .arg("--self-test")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Native host başlatılamadı: {e}"))?;

    {
        let mut sin = child.stdin.take().ok_or("stdin açılamadı")?;
        let ping = br#"{"op":"ping"}"#;
        write_stdio_frame(&mut sin, ping).map_err(|e| e.to_string())?;
    }
    let mut sout = child.stdout.take().ok_or("stdout açılamadı")?;
    let resp = read_stdio_frame(&mut sout)
        .map_err(|e| e.to_string())?
        .ok_or("Native host yanıt vermedi")?;
    let _ = child.wait();
    let parsed: IpcResponse = serde_json::from_slice(&resp).map_err(|e| e.to_string())?;
    if !parsed.ok {
        return Err(parsed.error.unwrap_or_else(|| "ping reddedildi".into()));
    }
    Ok(parsed
        .data
        .and_then(|d| d.get("version")?.as_str().map(String::from))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn browser_age_reads_the_parent_process() {
        let age = browser_age().expect("üst sürecin başlangıcı okunamadı");
        assert!(age < Duration::from_secs(7 * 24 * 3600));
    }

    #[test]
    fn caller_validation_accepts_allowlisted_and_rejects_unknown() {
        let cfg = BrowserConfig {
            extra_chromium_ids: vec!["abcdefghijklmnopabcdefghijklmnop".into()],
            ..Default::default()
        }
        .normalize();
        assert!(caller_allowed(&[GECKO_ID.into()], &cfg));
        assert!(caller_allowed(
            &["chrome-extension://abcdefghijklmnopabcdefghijklmnop/".into()],
            &cfg
        ));
        assert!(caller_allowed(&["--self-test".into()], &cfg));
        assert!(!caller_allowed(
            &["chrome-extension://evilunknownextensionid0000000000/".into()],
            &cfg
        ));
        assert!(!caller_allowed(&[], &cfg));
    }

    #[test]
    fn auto_launch_policy_skips_background_polls() {
        assert!(should_auto_launch(
            br#"{"op":"add_download","url":"https://a/b"}"#
        ));
        assert!(should_auto_launch(br#"{"op":"add_batch","items":[]}"#));
        assert!(should_auto_launch(br#"{"op":"action","kind":"open_main"}"#));
        assert!(should_auto_launch(
            br#"{"op":"add_video","url":"https://a/b"}"#
        ));
        assert!(!should_auto_launch(
            br#"{"op":"video_info","url":"https://a/b"}"#
        ));
        assert!(!should_auto_launch(br#"{"op":"ping"}"#));
        assert!(!should_auto_launch(br#"{"op":"get_config"}"#));
        assert!(!should_auto_launch(br#"{"op":"list_recent"}"#));
    }
}
