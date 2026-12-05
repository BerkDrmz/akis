//! IDM uyumlu uygulama anahtarları (MDM M01):
//!
//! ```text
//! akis-desktop /d URL [/p KLASÖR] [/f AD] [/a] [/n] [/s]
//! akis-desktop /exit | /startup | --self-check
//! ```
//!
//! Anahtarlar `/` veya `-` ile başlar; büyük/küçük harf fark etmez. Akış çalışıyorsa komut ona
//! gider (tek örnek); çalışmıyorsa Akış başlar ve komutu yürütür.

use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Command {
    /// `/d URL`
    pub url: Option<String>,
    /// `/p KLASÖR`
    pub dir: Option<PathBuf>,
    /// `/f AD`
    pub name: Option<String>,
    /// `/a`: başlatmadan sıraya ekle.
    pub queue: bool,
    /// `/n`: sessiz; onay sormadan hemen ekle.
    pub silent: bool,
    /// `/s`: sırayı başlat.
    pub start_queue: bool,
    /// `/exit`: indirmeleri duraklatıp kapan.
    pub exit: bool,
    /// `/startup`: pencere gizli (simge durumunda) başla.
    pub startup: bool,
    /// `--self-check`: çalışabilirlik denetimi, pencere açmadan.
    pub self_check: bool,
}

impl Command {
    /// Hiçbir şey istenmedi mi (ör. yalnızca uygulamayı açmak)?
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// `args` program adı olmadan. Tanınmayan anahtar hata; `.torrent`/`magnet:` henüz yok (M5).
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut c = Command::default();
    let mut it = args.into_iter();
    while let Some(raw) = it.next() {
        // macOS Finder'ın eklediği `-psn_…` gibi süreç argümanları yok sayılır.
        if raw.starts_with("-psn_") {
            continue;
        }
        let key = raw
            .strip_prefix("--")
            .or_else(|| raw.strip_prefix('/'))
            .or_else(|| raw.strip_prefix('-'))
            .map(str::to_ascii_lowercase);
        let Some(key) = key else {
            // IDM gibi: çıplak bir adres `/d` sayılır.
            if raw.contains("://") && c.url.is_none() {
                c.url = Some(raw);
                continue;
            }
            return Err(format!("beklenmeyen argüman: {raw}"));
        };
        let mut value = |name: &str| {
            it.next()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("/{name} bir değer ister"))
        };
        match key.as_str() {
            "d" => c.url = Some(value("d")?),
            "p" => c.dir = Some(PathBuf::from(value("p")?)),
            "f" => c.name = Some(value("f")?),
            "a" => c.queue = true,
            "n" => c.silent = true,
            "s" => c.start_queue = true,
            "exit" => c.exit = true,
            "startup" => c.startup = true,
            "self-check" => c.self_check = true,
            other => return Err(format!("bilinmeyen anahtar: {raw} ({other})")),
        }
    }
    if c.url.is_none() && (c.dir.is_some() || c.name.is_some()) {
        return Err("/p ve /f için /d URL gerekli".into());
    }
    Ok(c)
}

/// `--self-check` sonucu. Kodlar MDM ile aynı: 0 tamam, 10 çalışma zamanı, 11 kütüphane,
/// 12 çizici eksik, 20 denetim bitmedi.
pub struct SelfCheck {
    pub code: i32,
    pub line: String,
}

pub fn self_check() -> SelfCheck {
    // Her denetim: ok, missing, unknown veya skipped.
    let runtime = "skipped"; // Visual C++ çalışma zamanı yalnızca Windows'ta; Tauri onu statik bağlar.
    let libraries = if cfg!(target_os = "linux") {
        // WebKitGTK yoksa program buraya hiç gelemez (dinamik bağlayıcı durdurur).
        "ok"
    } else {
        "skipped"
    };
    let renderer = renderer_status();
    let mut missing = Vec::new();
    let mut code = 0;
    for (name, status, c) in [
        ("runtime", runtime, 10),
        ("libraries", libraries, 11),
        ("renderer", renderer, 12),
    ] {
        if status == "missing" {
            missing.push(name);
            if code == 0 {
                code = c;
            }
        }
    }
    if code == 0 && [runtime, libraries, renderer].contains(&"unknown") {
        code = 20;
    }
    SelfCheck {
        code,
        line: format!(
            "akis-self-check/1 code={code} missing={} runtime={runtime} libraries={libraries} renderer={renderer}",
            missing.join(",")
        ),
    }
}

fn renderer_status() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        // WKWebView macOS 10.10'dan beri sistemin parçası; WebKit çerçevesi yerinde mi?
        if std::path::Path::new("/System/Library/Frameworks/WebKit.framework").exists() {
            "ok"
        } else {
            "missing"
        }
    }
    #[cfg(target_os = "linux")]
    {
        "ok"
    }
    #[cfg(windows)]
    {
        // WebView2 çalışma zamanı kayıt defterinde; Tauri yoksa kendisi kurar.
        "unknown"
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        "unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn idm_style_switches() {
        let c = p(&[
            "/d",
            "https://example.com/r.pdf",
            "/P",
            "/tmp/rapor",
            "-f",
            "a.pdf",
            "/n",
        ])
        .unwrap();
        assert_eq!(c.url.as_deref(), Some("https://example.com/r.pdf"));
        assert_eq!(c.dir, Some(PathBuf::from("/tmp/rapor")));
        assert_eq!(c.name.as_deref(), Some("a.pdf"));
        assert!(c.silent && !c.queue && !c.start_queue);

        let c = p(&["-D", "https://e/x.iso", "/A"]).unwrap();
        assert!(c.queue);
        assert!(p(&["/s"]).unwrap().start_queue);
        assert!(p(&["/EXIT"]).unwrap().exit);
        assert!(p(&["/startup"]).unwrap().startup);
        assert!(p(&["--self-check"]).unwrap().self_check);
        assert!(p(&[]).unwrap().is_empty());
        assert!(p(&["-psn_0_12345"]).unwrap().is_empty());
        assert_eq!(
            p(&["https://e/y.zip"]).unwrap().url.as_deref(),
            Some("https://e/y.zip")
        );
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(p(&["/d"]).is_err());
        assert!(p(&["/x"]).is_err());
        assert!(p(&["/p", "/tmp"]).is_err());
        assert!(p(&["dosya.txt"]).is_err());
    }

    #[test]
    fn self_check_line_has_the_documented_shape() {
        let r = self_check();
        assert!(r.line.starts_with("akis-self-check/1 code="));
        assert!(r.line.contains(" runtime=") && r.line.contains(" renderer="));
        #[cfg(target_os = "macos")]
        assert_eq!(r.code, 0, "{}", r.line);
    }
}
