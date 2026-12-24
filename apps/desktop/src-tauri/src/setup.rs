//! İlk açılış penceresi (P10): dil, indirme klasörü, tarayıcı uzantısı.
//!
//! Tek pencere; ilk açılışta bir kez gösterilir, Genel ayarlardan yeniden açılır.
//! Sadeleştirme: video yardımcı araçları artık burada sorulmaz; video penceresi yt-dlp eksikse
//! Yardımcı Araçlar sekmesini önerir. Araç listesi `setup_info` ile yine döner (eski kayıtlar).
//! - Video yardımcı araçları (yt-dlp, ffmpeg, gallery-dl, JavaScript çalışma zamanı) bu
//!   bilgisayarda aranır: `PATH` ve paket yöneticilerinin bilinen klasörleri (masaüstü
//!   uygulamaları kabuğun `PATH`'ini almaz). Hiçbiri çalıştırılmaz ve indirilmez; kullanıcı her
//!   biri için ayrı izin verir. Video indirme gelince (M6) yalnızca izin verilenler kullanılır.
//! - Tarayıcılar bilinen kurulum yollarından bulunur. Uzantı henüz yok; kullanıcı her tarayıcı
//!   için "uzantı hazır olunca öner" der, seçim saklanır.
//!
//! Seçimler veri klasöründe `kurulum.json` dosyasındadır. Makineye özgü olduğu için (araç
//! yolları, kurulu tarayıcılar) ayar aktarımına girmez.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::lang;

const FILE: &str = "kurulum.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Pencere bir kez kapatıldı (seçimle ya da seçimsiz).
    done: bool,
    /// Kullanılmasına izin verilen araçlar (`TOOLS` kimlikleri).
    tools: Vec<String>,
    /// Uzantısı hazır olunca önerilecek tarayıcılar (`BROWSERS` kimlikleri).
    browsers: Vec<String>,
    /// Kullanıcının seçtiği genel indirme klasörü; yoksa sistemin İndirilenler klasörü.
    download_dir: Option<PathBuf>,
}

/// İlk açılışta (ya da sonradan) seçilen genel indirme klasörü; artık yoksa `None`.
pub(crate) fn saved_download_dir() -> Option<PathBuf> {
    load().download_dir.filter(|d| d.is_dir())
}

/// Araç: kimlik, Türkçe ad, İngilizce ad, aranan program adları (öncelik sırasıyla).
const TOOLS: &[(&str, &str, &str, &[&str])] = &[
    ("yt-dlp", "yt-dlp", "yt-dlp", &["yt-dlp"]),
    ("ffmpeg", "FFmpeg", "FFmpeg", &["ffmpeg"]),
    ("gallery-dl", "gallery-dl", "gallery-dl", &["gallery-dl"]),
    (
        "js",
        "JavaScript çalışma zamanı",
        "JavaScript runtime",
        &["deno", "node", "bun", "qjs"],
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Os {
    Mac,
    Windows,
    Linux,
}

const OS: Os = if cfg!(target_os = "macos") {
    Os::Mac
} else if cfg!(windows) {
    Os::Windows
} else {
    Os::Linux
};

/// Tarayıcı: kimlik, ad, macOS uygulama adı, Windows göreli yolları, Linux program adları.
type BrowserSpec = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);
const BROWSERS: &[BrowserSpec] = &[
    ("safari", "Safari", "Safari", &[], &[]),
    (
        "chrome",
        "Google Chrome",
        "Google Chrome",
        &[r"Google\Chrome\Application\chrome.exe"],
        &["google-chrome", "google-chrome-stable"],
    ),
    (
        "edge",
        "Microsoft Edge",
        "Microsoft Edge",
        &[r"Microsoft\Edge\Application\msedge.exe"],
        &["microsoft-edge", "microsoft-edge-stable"],
    ),
    (
        "firefox",
        "Firefox",
        "Firefox",
        &[r"Mozilla Firefox\firefox.exe"],
        &["firefox"],
    ),
    (
        "brave",
        "Brave",
        "Brave Browser",
        &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
        &["brave-browser", "brave"],
    ),
    ("arc", "Arc", "Arc", &[], &[]),
    (
        "vivaldi",
        "Vivaldi",
        "Vivaldi",
        &[r"Vivaldi\Application\vivaldi.exe"],
        &["vivaldi", "vivaldi-stable"],
    ),
    (
        "opera",
        "Opera",
        "Opera",
        &[r"Programs\Opera\opera.exe", r"Opera\opera.exe"],
        &["opera"],
    ),
    (
        "chromium",
        "Chromium",
        "Chromium",
        &[r"Chromium\Application\chrome.exe"],
        &["chromium", "chromium-browser"],
    ),
];

/// Aranacak klasörler: `PATH` ve paket yöneticilerinin bilinen klasörleri (yinelenenler bir kez).
fn search_dirs(
    os: Os,
    path: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
    local: Option<&Path>,
) -> Vec<PathBuf> {
    // Göreli `PATH` girdileri çalışma klasörüne göre çözülür; aranmaz.
    let mut dirs: Vec<PathBuf> = path
        .map(|p| {
            std::env::split_paths(p)
                .filter(|d| d.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    let mut extra: Vec<PathBuf> = match os {
        Os::Mac => ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"]
            .map(PathBuf::from)
            .into(),
        Os::Linux => ["/usr/local/bin", "/usr/bin", "/snap/bin"]
            .map(PathBuf::from)
            .into(),
        Os::Windows => Vec::new(),
    };
    if let Some(h) = home {
        match os {
            Os::Windows => extra.push(h.join(r"scoop\shims")),
            _ => {
                extra.push(h.join(".local/bin"));
                extra.push(h.join(".deno/bin"));
                extra.push(h.join(".bun/bin"));
                extra.push(h.join(".volta/bin"));
            }
        }
    }
    if let (Os::Windows, Some(l)) = (os, local) {
        extra.push(l.join(r"Microsoft\WinGet\Links"));
    }
    for d in extra {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

/// nvm'nin kurduğu Node sürümlerinin `bin` klasörleri, yeniden eskiye. nvm kabuğa
/// yüklendiği için uygulamanın `PATH`'inde görünmez.
fn nvm_dirs(home: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(home.join(".nvm/versions/node")) else {
        return Vec::new();
    };
    let mut v: Vec<(Vec<u64>, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let ver = name
                .trim_start_matches('v')
                .split('.')
                .map(|p| p.parse().ok())
                .collect::<Option<Vec<u64>>>()?;
            Some((ver, e.path().join("bin")))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, p)| p).collect()
}

/// İlk bulunan programın yolu.
fn find(
    os: Os,
    names: &[&str],
    dirs: &[PathBuf],
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    names.iter().find_map(|n| {
        dirs.iter().find_map(|d| {
            let exts: &[&str] = if os == Os::Windows {
                &[".exe", ".cmd"]
            } else {
                &[""]
            };
            exts.iter()
                .map(|e| d.join(format!("{n}{e}")))
                .find(|p| is_file(p))
        })
    })
}

struct Env {
    home: Option<PathBuf>,
    /// Windows: `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%LOCALAPPDATA%`.
    program_dirs: Vec<PathBuf>,
}

fn found_browsers(
    os: Os,
    env: &Env,
    dirs: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<&'static str> {
    BROWSERS
        .iter()
        .filter(|(_, _, app, win, linux)| match os {
            Os::Mac => {
                let bundle = format!("{app}.app");
                let mut places = vec![PathBuf::from("/Applications").join(&bundle)];
                if let Some(h) = &env.home {
                    places.push(h.join("Applications").join(&bundle));
                }
                places.iter().any(|p| exists(p))
            }
            Os::Windows => win
                .iter()
                .any(|rel| env.program_dirs.iter().any(|d| exists(&d.join(rel)))),
            Os::Linux => !linux.is_empty() && find(os, linux, dirs, exists).is_some(),
        })
        .map(|b| b.0)
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Tool {
    id: &'static str,
    name: &'static str,
    /// Bulunan programın yolu.
    path: Option<String>,
    allowed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Browser {
    id: &'static str,
    name: &'static str,
    remind: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupInfo {
    /// Pencere henüz hiç kapatılmadı.
    first_run: bool,
    tools: Vec<Tool>,
    browsers: Vec<Browser>,
}

fn file() -> Option<PathBuf> {
    crate::crash::data_dir().map(|d| d.join(FILE))
}

fn load() -> Saved {
    file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn store(s: &Saved) -> Result<(), String> {
    let f = file().ok_or("Veri klasörü bulunamadı")?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = f.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

fn env() -> Env {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = var(if OS == Os::Windows {
        "USERPROFILE"
    } else {
        "HOME"
    });
    let program_dirs = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|k| var(k))
        .collect();
    Env { home, program_dirs }
}

fn info(saved: &Saved, en: bool) -> SetupInfo {
    let env = env();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let mut dirs = search_dirs(
        OS,
        std::env::var_os("PATH").as_deref(),
        env.home.as_deref(),
        local.as_deref(),
    );
    if let (false, Some(h)) = (OS == Os::Windows, &env.home) {
        for d in nvm_dirs(h) {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    let is_file = |p: &Path| p.is_file();
    let tools = TOOLS
        .iter()
        .map(|&(id, name_tr, name_en, names)| Tool {
            id,
            name: if en { name_en } else { name_tr },
            path: find(OS, names, &dirs, &is_file).map(|p| p.display().to_string()),
            allowed: saved.tools.iter().any(|t| t == id),
        })
        .collect();
    let exists = |p: &Path| p.exists();
    let browsers = found_browsers(OS, &env, &dirs, &exists)
        .into_iter()
        // Paketlenmemiş derlemede Safari uzantısı yok; seçilirse kurulamazdı.
        .filter(|id| *id != "safari" || crate::extension::safari_bundled())
        .filter_map(|id| BROWSERS.iter().find(|b| b.0 == id))
        .map(|b| Browser {
            id: b.0,
            name: b.1,
            remind: saved.browsers.iter().any(|x| x == b.0),
        })
        .collect();
    SetupInfo {
        first_run: !saved.done,
        tools,
        browsers,
    }
}

/// Bilinmeyen kimlikleri atar, yinelenenleri bir kez tutar.
fn known(ids: Vec<String>, valid: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if valid.contains(&id.as_str()) && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

#[tauri::command]
pub async fn setup_info(app: AppHandle) -> SetupInfo {
    let en = lang::is_en(&app);
    let mut out = tauri::async_runtime::spawn_blocking(move || info(&load(), en))
        .await
        .unwrap_or_else(|_| info(&Saved::default(), en));
    // Performans ölçümünde (docs/PERF.md) ilk kurulum penceresi kendiliğinden açılmasın
    // (progress.rs ile aynı kural); kullanıcı Genel ayarlardan yine açabilir.
    if std::env::var_os("AKIS_PERF").is_some() {
        out.first_run = false;
    }
    out
}

/// Seçimleri kaydeder ve pencereyi görülmüş sayar. `None`: seçim yapılmadan kapatıldı.
#[tauri::command]
pub fn setup_finish(
    tools: Option<Vec<String>>,
    browsers: Option<Vec<String>>,
) -> Result<(), String> {
    let mut s = load();
    s.done = true;
    if let Some(t) = tools {
        s.tools = known(t, &TOOLS.iter().map(|t| t.0).collect::<Vec<_>>());
    }
    if let Some(b) = browsers {
        s.browsers = known(b, &BROWSERS.iter().map(|b| b.0).collect::<Vec<_>>());
    }
    store(&s)
}

/// Genel indirme klasörünü değiştirir: kaydeder ve açık yöneticiye hemen uygular. Kategori
/// klasörü olanlar etkilenmez. Seçilen klasörün var olması gerekir.
#[tauri::command]
pub fn setup_set_download_dir(
    app: AppHandle,
    m: tauri::State<'_, crate::Mgr>,
    dir: PathBuf,
) -> Result<PathBuf, String> {
    let en = lang::is_en(&app);
    if !dir.is_dir() {
        return Err(lang::t(en, "Klasör bulunamadı.", "Folder not found.").to_string());
    }
    let mut s = load();
    s.download_dir = Some(dir.clone());
    store(&s)?;
    m.set_default_dir(dir.clone());
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn set(paths: &[&str]) -> HashSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn araclar_path_ve_bilinen_klasorlerde_aranir() {
        let dirs = search_dirs(
            Os::Mac,
            Some("/usr/bin:/opt/homebrew/bin:goreli".as_ref()),
            Some(Path::new("/Users/a")),
            None,
        );
        assert_eq!(dirs[0], PathBuf::from("/usr/bin"));
        assert_eq!(
            dirs.iter().filter(|d| d.ends_with("homebrew/bin")).count(),
            1
        );
        assert!(dirs.contains(&PathBuf::from("/Users/a/.deno/bin")));
        assert!(!dirs.iter().any(|d| d.ends_with("goreli")));

        let files = set(&[
            "/opt/homebrew/bin/ffmpeg",
            "/Users/a/.deno/bin/deno",
            "/usr/local/bin/node",
        ]);
        let is = |p: &Path| files.contains(p);
        assert_eq!(
            find(Os::Mac, &["ffmpeg"], &dirs, &is),
            Some(PathBuf::from("/opt/homebrew/bin/ffmpeg"))
        );
        assert_eq!(find(Os::Mac, &["yt-dlp"], &dirs, &is), None);
        // Öncelik ad sırasına göre: deno, node'dan önce gelir.
        assert_eq!(
            find(Os::Mac, &["deno", "node"], &dirs, &is),
            Some(PathBuf::from("/Users/a/.deno/bin/deno"))
        );
    }

    #[test]
    fn windows_exe_ve_winget_klasoru() {
        let dirs = search_dirs(
            Os::Windows,
            None,
            Some(Path::new(r"C:\Users\a")),
            Some(Path::new(r"C:\Users\a\AppData\Local")),
        );
        let link = PathBuf::from(r"C:\Users\a\AppData\Local").join(r"Microsoft\WinGet\Links");
        assert!(dirs.contains(&link));
        let exe = link.join("yt-dlp.exe");
        let is = |p: &Path| p == exe;
        assert_eq!(
            find(Os::Windows, &["yt-dlp"], &dirs, &is),
            Some(exe.clone())
        );
    }

    #[test]
    fn tarayicilar_kurulum_yolundan_bulunur() {
        let env = Env {
            home: Some(PathBuf::from("/Users/a")),
            program_dirs: vec![],
        };
        let there = set(&[
            "/Applications/Safari.app",
            "/Users/a/Applications/Arc.app",
            "/Applications/Firefox.app",
        ]);
        let ex = |p: &Path| there.contains(p);
        assert_eq!(
            found_browsers(Os::Mac, &env, &[], &ex),
            vec!["safari", "firefox", "arc"]
        );

        let env = Env {
            home: None,
            program_dirs: vec![
                PathBuf::from(r"C:\Program Files"),
                PathBuf::from(r"C:\Users\a\AppData\Local"),
            ],
        };
        let chrome = PathBuf::from(r"C:\Users\a\AppData\Local")
            .join(r"Google\Chrome\Application\chrome.exe");
        let ex = |p: &Path| p == chrome;
        assert_eq!(found_browsers(Os::Windows, &env, &[], &ex), vec!["chrome"]);

        let dirs = vec![PathBuf::from("/usr/bin")];
        let there = set(&["/usr/bin/firefox", "/usr/bin/chromium-browser"]);
        let ex = |p: &Path| there.contains(p);
        let env = Env {
            home: None,
            program_dirs: vec![],
        };
        assert_eq!(
            found_browsers(Os::Linux, &env, &dirs, &ex),
            vec!["firefox", "chromium"]
        );
    }

    #[test]
    fn nvm_surumleri_yeniden_eskiye() {
        let home = std::env::temp_dir().join(format!("akis-nvm-{}", std::process::id()));
        for v in ["v9.11.2", "v24.18.0", "v20.1.0", "bozuk"] {
            std::fs::create_dir_all(home.join(".nvm/versions/node").join(v).join("bin")).unwrap();
        }
        let got: Vec<String> = nvm_dirs(&home)
            .iter()
            .map(|p| {
                p.parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(got, ["v24.18.0", "v20.1.0", "v9.11.2"]);
    }

    #[test]
    fn bilinmeyen_kimlikler_atilir() {
        let ids = vec!["ffmpeg".into(), "kotu".into(), "ffmpeg".into(), "js".into()];
        assert_eq!(
            known(ids, &["ffmpeg", "js"]),
            vec!["ffmpeg".to_string(), "js".to_string()]
        );
    }
}
