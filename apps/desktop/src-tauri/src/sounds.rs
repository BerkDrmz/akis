//! Sesler (O07).
//!
//! - Olaylar: indirme bitti, indirme başarısız, kuyruk başladı, kuyruk durdu ya da bitti.
//! - Varsayılan kapalı; açılınca her olay ayrı açılıp kapatılır ve kendi ses dosyasını alabilir
//!   (seçilmezse sistemin sesi). Ayar veri klasöründe `sesler.json`.
//! - Aynı olay art arda gelirse (birlikte biten indirmeler) bir kez çalar.
//! - Çalma işletim sistemine bırakılır, Akış'ı bekletmez:
//!   macOS `afplay`; Windows `PlaySoundW` (yalnızca .wav); Linux `canberra-gtk-play`, yoksa
//!   `paplay`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use akis_core::{Queue, QueueId};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::err;
use crate::lang::{self, t};

const FILE: &str = "sesler.json";
/// Aynı ses bu aralıktan sık çalmaz.
const GAP: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cue {
    Done,
    Failed,
    QueueStarted,
    QueueStopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CueSetting {
    pub on: bool,
    /// Seçilen ses dosyası; yoksa sistemin sesi.
    pub file: Option<PathBuf>,
}

impl Default for CueSetting {
    fn default() -> Self {
        Self {
            on: true,
            file: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sounds {
    pub enabled: bool,
    pub done: CueSetting,
    pub failed: CueSetting,
    pub queue_started: CueSetting,
    pub queue_stopped: CueSetting,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            enabled: false,
            done: CueSetting::default(),
            failed: CueSetting::default(),
            queue_started: CueSetting {
                on: false,
                file: None,
            },
            queue_stopped: CueSetting::default(),
        }
    }
}

impl Sounds {
    fn cue(&self, c: Cue) -> &CueSetting {
        match c {
            Cue::Done => &self.done,
            Cue::Failed => &self.failed,
            Cue::QueueStarted => &self.queue_started,
            Cue::QueueStopped => &self.queue_stopped,
        }
    }
}

#[derive(Default)]
pub struct SoundState {
    saved: Mutex<Sounds>,
    last: Mutex<HashMap<Cue, Instant>>,
    /// Son görülen kuyruk durumları (ilk olayda yalnızca kaydedilir, ses çalmaz).
    queues: Mutex<Option<HashMap<QueueId, bool>>>,
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

pub fn restore(app: &AppHandle, initial_queues: &[Queue]) {
    let saved = file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Sounds>(&b).ok())
        .unwrap_or_default();
    let initial: HashMap<QueueId, bool> = initial_queues
        .iter()
        .map(|q| (q.id, q.running))
        .collect();
    app.manage(SoundState {
        saved: Mutex::new(saved),
        queues: Mutex::new(Some(initial)),
        ..Default::default()
    });
}

/// Olayın sesi (açıksa) çalınır.
pub fn cue(app: &AppHandle, c: Cue) {
    let Some(st) = app.try_state::<SoundState>() else {
        return;
    };
    let setting = {
        let s = st.saved.lock().unwrap();
        if !s.enabled || !s.cue(c).on {
            return;
        }
        s.cue(c).clone()
    };
    {
        let mut last = st.last.lock().unwrap();
        let now = Instant::now();
        if last.get(&c).is_some_and(|t| now.duration_since(*t) < GAP) {
            return;
        }
        last.insert(c, now);
    }
    if let Some(f) = setting.file.as_deref()
        && !f.is_file()
    {
        log::warn!(target: "akis", "seçili ses dosyası bulunamadı, çalınmadı");
        return;
    }
    if let Err(e) = play(c, setting.file.as_deref()) {
        log::warn!(target: "akis", "ses çalınamadı: {e}");
    }
}

/// Kuyruk listesi her değiştiğinde: başlayan ve duran (ya da biten) kuyruklar.
pub fn queues(app: &AppHandle, queues: &[Queue]) {
    let Some(st) = app.try_state::<SoundState>() else {
        return;
    };
    let now: HashMap<QueueId, bool> = queues.iter().map(|q| (q.id, q.running)).collect();
    let (started, stopped) = {
        let mut prev = st.queues.lock().unwrap();
        let t = prev
            .as_ref()
            .map(|p| transitions(p, &now))
            .unwrap_or_default();
        *prev = Some(now);
        t
    };
    if started {
        cue(app, Cue::QueueStarted);
    }
    if stopped {
        cue(app, Cue::QueueStopped);
    }
}

/// Bir kuyruk başladı mı, bir kuyruk durdu mu. Yeni görülen kuyruk geçiş sayılmaz.
fn transitions(prev: &HashMap<QueueId, bool>, now: &HashMap<QueueId, bool>) -> (bool, bool) {
    let mut started = false;
    let mut stopped = false;
    for (id, running) in now {
        match (prev.get(id), running) {
            (Some(false), true) => started = true,
            (Some(true), false) => stopped = true,
            _ => {}
        }
    }
    (started, stopped)
}

/// Bu sistemde çalınabilen ses dosyası uzantıları.
fn extensions() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["aiff", "aif", "aifc", "wav", "mp3", "m4a", "caf", "aac"]
    } else if cfg!(windows) {
        &["wav"]
    } else {
        &["wav", "oga", "ogg", "flac"]
    }
}

fn check_file(p: &Path, en: bool) -> Result<(), String> {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !extensions().contains(&ext.as_str()) {
        return Err(if en {
            format!(
                "This sound file type cannot be played; it must be one of: {}",
                extensions().join(", ")
            )
        } else {
            format!(
                "Bu ses dosyası türü çalınamaz; şunlardan biri olmalı: {}",
                extensions().join(", ")
            )
        });
    }
    if !p.is_file() {
        return Err(if en {
            format!("Sound file not found: {}", p.display())
        } else {
            format!("Ses dosyası bulunamadı: {}", p.display())
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn play(c: Cue, file: Option<&Path>) -> Result<(), String> {
    let default = match c {
        Cue::Done => "Glass",
        Cue::Failed => "Basso",
        Cue::QueueStarted => "Pop",
        Cue::QueueStopped => "Hero",
    };
    let path = match file {
        Some(f) => f.to_path_buf(),
        None => PathBuf::from(format!("/System/Library/Sounds/{default}.aiff")),
    };
    spawn(std::process::Command::new("/usr/bin/afplay").arg(path))
}

#[cfg(target_os = "linux")]
fn play(c: Cue, file: Option<&Path>) -> Result<(), String> {
    use std::process::Command;
    if let Some(f) = file {
        return spawn(Command::new("paplay").arg(f));
    }
    let (id, fallback) = match c {
        Cue::Done => ("complete", "complete"),
        Cue::Failed => ("dialog-error", "dialog-error"),
        Cue::QueueStarted => ("message", "message"),
        Cue::QueueStopped => ("bell", "bell"),
    };
    spawn(Command::new("canberra-gtk-play").args(["-i", id])).or_else(|_| {
        spawn(Command::new("paplay").arg(format!(
            "/usr/share/sounds/freedesktop/stereo/{fallback}.oga"
        )))
    })
}

/// Süreç arka planda çalar; bitince bir iş parçacığı onu toplar (zombi kalmaz).
#[cfg(unix)]
fn spawn(cmd: &mut std::process::Command) -> Result<(), String> {
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(err)?;
    std::thread::Builder::new()
        .name("akis-ses".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(err)?;
    Ok(())
}

#[cfg(windows)]
fn play(c: Cue, file: Option<&Path>) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Media::Audio::{
        PlaySoundW, SND_ALIAS, SND_ASYNC, SND_FILENAME, SND_NODEFAULT,
    };
    let (name, kind): (std::ffi::OsString, u32) = match file {
        Some(f) => (f.as_os_str().to_owned(), SND_FILENAME),
        None => {
            let alias = match c {
                Cue::Done => "SystemAsterisk",
                Cue::Failed => "SystemHand",
                Cue::QueueStarted => "SystemNotification",
                Cue::QueueStopped => "SystemExclamation",
            };
            (alias.into(), SND_ALIAS)
        }
    };
    let wide: Vec<u16> = name.encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` NUL ile biten geçerli bir UTF-16 dizgesi ve çağrı boyunca yaşıyor;
    // SND_ASYNC ile işlev dizgeyi kopyalayıp hemen döner.
    let ok = unsafe {
        PlaySoundW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            kind | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        return Err("Windows sesi çalamadı".into());
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn play(_c: Cue, _file: Option<&Path>) -> Result<(), String> {
    Ok(())
}

fn save(st: &SoundState, s: Sounds) -> Result<(), String> {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(err)?;
        }
        let tmp = f.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&s).map_err(err)?;
        write_private(&tmp, &bytes).map_err(err)?;
        std::fs::rename(&tmp, &f).map_err(err)?;
    }
    *st.saved.lock().unwrap() = s;
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn validate_update(prev: &Sounds, next: &Sounds, en: bool) -> Result<(), String> {
    for c in [Cue::Done, Cue::Failed, Cue::QueueStarted, Cue::QueueStopped] {
        if let Some(f) = &next.cue(c).file {
            // Yalnızca yeni verilen ya da değişen dosya yolunu doğrula; dışarıdan silinmiş
            // eski bir dosya kullanıcıyı sesleri kapatmaktan alıkoymasın.
            if prev.cue(c).file.as_ref() != Some(f) {
                check_file(f, en)?;
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub fn sounds_get(st: State<'_, SoundState>) -> Sounds {
    st.saved.lock().unwrap().clone()
}

#[tauri::command]
pub fn sounds_set(
    app: AppHandle,
    st: State<'_, SoundState>,
    sounds: Sounds,
) -> Result<Sounds, String> {
    let prev = st.saved.lock().unwrap().clone();
    validate_update(&prev, &sounds, lang::is_en(&app))?;
    save(&st, sounds.clone())?;
    Ok(sounds)
}

/// Ses dosyası seçtirir; vazgeçilirse `None`.
#[tauri::command]
pub async fn sounds_pick(app: AppHandle) -> Result<Option<String>, String> {
    let en = lang::is_en(&app);
    let mut d = app
        .dialog()
        .file()
        .set_title(t(en, "Ses dosyası seçin", "Choose a sound file"))
        .add_filter(t(en, "Ses", "Audio"), extensions());
    if cfg!(target_os = "macos") {
        d = d.set_directory("/System/Library/Sounds");
    }
    let Some(choice) = d.blocking_pick_file() else {
        return Ok(None);
    };
    let p = choice.into_path().map_err(err)?;
    check_file(&p, en)?;
    Ok(Some(p.to_string_lossy().into_owned()))
}

/// Ayarlardaki "Dinle": ayar kapalı olsa da çalar.
#[tauri::command]
pub fn sounds_preview(app: AppHandle, cue: Cue, file: Option<String>) -> Result<(), String> {
    let en = lang::is_en(&app);
    let file = file.map(PathBuf::from);
    if let Some(f) = &file {
        check_file(f, en)?;
    }
    play(cue, file.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_off_and_old_files_load() {
        let s = Sounds::default();
        assert!(!s.enabled);
        assert!(s.done.on && s.failed.on && s.queue_stopped.on);
        assert!(!s.queue_started.on);
        let old: Sounds = serde_json::from_str(r#"{"enabled":true,"done":{"on":false}}"#).unwrap();
        assert!(old.enabled);
        assert!(!old.done.on);
        assert!(old.failed.on);
        assert_eq!(old.done.file, None);
    }

    #[test]
    fn only_state_changes_of_known_queues_count() {
        let prev = HashMap::from([(1, false), (2, true)]);
        assert_eq!(transitions(&prev, &prev), (false, false));
        let now = HashMap::from([(1, true), (2, true)]);
        assert_eq!(transitions(&prev, &now), (true, false));
        let now = HashMap::from([(1, false), (2, false)]);
        assert_eq!(transitions(&prev, &now), (false, true));
        // Yeni eklenen ve hemen çalışan kuyruk geçiş sayılmaz.
        let now = HashMap::from([(1, false), (2, true), (3, true)]);
        assert_eq!(transitions(&prev, &now), (false, false));
    }

    #[test]
    fn unknown_sound_types_are_refused() {
        let e = check_file(Path::new("/yok/ses.exe"), false).unwrap_err();
        assert!(e.contains("türü"));
        let e = check_file(Path::new("/yok/ses.exe"), true).unwrap_err();
        assert!(e.contains("type"));
        let e = check_file(Path::new("/yok/ses.wav"), false).unwrap_err();
        assert!(e.contains("bulunamadı"));
        let e = check_file(Path::new("/yok/ses.wav"), true).unwrap_err();
        assert!(e.contains("not found"));
    }

    #[test]
    fn unchanged_missing_file_does_not_block_disabling_sounds() {
        let mut prev = Sounds {
            enabled: true,
            ..Default::default()
        };
        prev.done.file = Some(PathBuf::from("/yok/silinmis.wav"));
        let mut next = prev.clone();
        next.enabled = false;
        assert!(validate_update(&prev, &next, false).is_ok());

        let mut bad = prev.clone();
        bad.failed.file = Some(PathBuf::from("/yok/yeni-yok.wav"));
        assert!(validate_update(&prev, &bad, true).is_err());
    }
}
