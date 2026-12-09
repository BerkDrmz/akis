//! Dönen günlük dosyaları (P07).
//!
//! - Veri klasöründe `günlük/akis.log`; 1 MB'ı geçince `akis.log.1` … `akis.log.4`'e kayar, en
//!   eskisi silinir. Klasör `0700`, dosyalar `0600` (Unix).
//! - Gizli bilgi yazılmaz: her satır `redact`'tan geçer. Adreslerden yalnızca şema ve sunucu
//!   kalır (kullanıcı adı, parola, yol, sorgu atılır), `Bearer` / `Basic` değerleri ve ev
//!   klasörü gizlenir. Çağıranlar dosya adı, başlık ve parola yazmaz; indirmeleri numarayla anar.
//! - `log` cephesi: Akış'ın kendi hedefleri (`akis…`) bilgi düzeyinden, diğer kitaplıklar
//!   uyarıdan itibaren yazılır.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const LOG_DIR: &str = "günlük";
const FILE: &str = "akis.log";
const MAX_BYTES: u64 = 1 << 20;
const KEEP: usize = 4;

/// Veritabanının yanındaki günlük klasörü.
pub fn dir_for(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new(".")).join(LOG_DIR)
}

/// Gizli bilgi içerebilecek parçaları ayıklar.
pub fn redact(s: &str) -> String {
    let home = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|h| h.len() > 1);
    let mut out = String::with_capacity(s.len());
    let mut hide_next = false;
    for (i, part) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let lower = part.to_ascii_lowercase();
        let scheme = lower == "bearer" || lower == "basic";
        if hide_next && !part.is_empty() && !scheme {
            out.push_str("***");
            hide_next = false;
            continue;
        }
        if scheme || lower.ends_with("authorization:") {
            hide_next = true;
        }
        out.push_str(&redact_word(part, home.as_deref()));
    }
    out
}

fn redact_word(w: &str, home: Option<&str>) -> String {
    if let Some(at) = w.find("://") {
        // Adresin önündeki ve arkasındaki noktalama korunur: "(https://a/b?c)," → "(https://a/…),"
        let start = w[..at]
            .char_indices()
            .rev()
            .find(|&(_, c)| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
            .map_or(0, |(p, c)| p + c.len_utf8());
        let end = w[at + 3..]
            .char_indices()
            .find(|&(_, c)| {
                matches!(c, '"' | '\'' | ')' | ']' | '>' | ',' | ';') || c.is_whitespace()
            })
            .map_or(w.len(), |(p, _)| at + 3 + p);
        let url = &w[start..end];
        let shown = match url::Url::parse(url) {
            Ok(u) => match u.host_str() {
                Some(h) => {
                    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
                    let rest = if u.path().len() > 1 || u.query().is_some() {
                        "/…"
                    } else {
                        ""
                    };
                    format!("{}://{h}{port}{rest}", u.scheme())
                }
                None => format!("{}://…", u.scheme()),
            },
            Err(_) => "[adres]".into(),
        };
        return format!("{}{shown}{}", &w[..start], &w[end..]);
    }
    match home {
        Some(h) if w.contains(h) => w.replace(h, "~"),
        _ => w.to_string(),
    }
}

struct Sink {
    file: File,
    size: u64,
}

pub struct Logger {
    dir: PathBuf,
    sink: Mutex<Option<Sink>>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

#[cfg(unix)]
fn private_dir(d: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(d)?;
    std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(d: &Path) -> io::Result<()> {
    std::fs::create_dir_all(d)
}

/// Yalnızca sahibinin okuyabildiği dosyayı ekleme kipinde açar.
pub fn open_private(p: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        o.mode(0o600);
        let f = o.open(p)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(f)
    }
    #[cfg(not(unix))]
    o.open(p)
}

/// Gizli bir klasör oluşturur (Unix'te `0700`).
pub fn create_private_dir(d: &Path) -> io::Result<()> {
    private_dir(d)
}

impl Logger {
    fn new(dir: &Path) -> io::Result<Self> {
        private_dir(dir)?;
        let file = open_private(&dir.join(FILE))?;
        let size = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            sink: Mutex::new(Some(Sink { file, size })),
        })
    }

    fn rotate(&self, sink: &mut Option<Sink>) {
        *sink = None;
        let path = |n: usize| match n {
            0 => self.dir.join(FILE),
            n => self.dir.join(format!("{FILE}.{n}")),
        };
        let _ = std::fs::remove_file(path(KEEP));
        for n in (0..KEEP).rev() {
            let _ = std::fs::rename(path(n), path(n + 1));
        }
        if let Ok(file) = open_private(&path(0)) {
            *sink = Some(Sink { file, size: 0 });
        }
    }

    /// Bir satır yazar (zaman damgası ve ayıklama burada).
    pub fn write(&self, level: &str, target: &str, msg: &str) {
        let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f");
        let mut line = format!("{now} {level:<5} {target}: {}", redact(msg));
        line.retain(|c| c != '\r');
        let line = line.replace('\n', "\n    ") + "\n";
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
        let mut g = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref()
            .is_some_and(|s| s.size + line.len() as u64 > MAX_BYTES)
        {
            self.rotate(&mut g);
        }
        if let Some(s) = g.as_mut()
            && s.file.write_all(line.as_bytes()).is_ok()
        {
            s.size += line.len() as u64;
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        if m.target().starts_with("akis") {
            m.level() <= log::Level::Info
        } else {
            m.level() <= log::Level::Warn
        }
    }

    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            self.write(r.level().as_str(), r.target(), &r.args().to_string());
        }
    }

    fn flush(&self) {
        if let Some(s) = self.sink.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = s.file.flush();
        }
    }
}

/// Günlüğü başlatır; ikinci çağrı ilkini döndürür.
pub fn init(dir: &Path) -> io::Result<&'static Logger> {
    if let Some(l) = LOGGER.get() {
        return Ok(l);
    }
    let l = LOGGER.get_or_init(|| {
        Logger::new(dir).unwrap_or_else(|_| Logger {
            dir: dir.to_path_buf(),
            sink: Mutex::new(None),
        })
    });
    if l.sink.lock().unwrap().is_none() {
        return Err(io::Error::other("günlük dosyası açılamadı"));
    }
    if log::set_logger(l).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    Ok(l)
}

/// Başlatılmış günlük (yoksa `None`).
pub fn logger() -> Option<&'static Logger> {
    LOGGER.get()
}

/// Son `n` satır (gerekirse bir önceki dosyadan da).
pub fn tail(dir: &Path, n: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for name in [FILE.to_string(), format!("{FILE}.1")] {
        let Ok(mut f) = File::open(dir.join(&name)) else {
            continue;
        };
        // Son 256 KB yeter; bütün dosya okunmaz.
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let from = len.saturating_sub(256 * 1024);
        let _ = f.seek(SeekFrom::Start(from));
        let mut buf = Vec::new();
        let _ = f.read_to_end(&mut buf);
        let text = String::from_utf8_lossy(&buf);
        let mut older: Vec<String> = text.lines().map(str::to_string).collect();
        if from > 0 && !older.is_empty() {
            older.remove(0); // yarım satır
        }
        older.append(&mut lines);
        lines = older;
        // Güncel dosya baştan okunmadıysa öncekine geçilmez; aradaki satırlar atlanırdı.
        if lines.len() >= n || from > 0 {
            break;
        }
    }
    let skip = lines.len().saturating_sub(n);
    lines[skip..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_paths_are_redacted() {
        let r =
            redact("indirme https://kullanici:parola@ornek.com:8443/dosya.zip?imza=gizli başladı");
        assert_eq!(r, "indirme https://ornek.com:8443/… başladı");
        assert_eq!(redact("(https://ornek.com)"), "(https://ornek.com)");
        assert_eq!(redact("adres: \"ftp://a.b/c\","), "adres: \"ftp://a.b/…\",");
        assert_eq!(
            redact("Authorization: Bearer abc.def"),
            "Authorization: Bearer ***"
        );
        assert_eq!(
            redact("başlık basic dXNlcjpwYXNz son"),
            "başlık basic *** son"
        );
        assert_eq!(redact("bozuk http://[::"), "bozuk [adres]");
        assert_eq!(
            redact("çık→https://ö.com/ğ?x=1;"),
            "çık→https://xn--nda.com/…;"
        );
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/kisi".into());
        assert_eq!(
            redact(&format!("{home}/Belgeler/a.txt yok")),
            "~/Belgeler/a.txt yok"
        );
    }

    #[test]
    fn log_rotates_and_tail_reads_across_files() {
        let dir = std::env::temp_dir().join(format!("akis-gunluk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let l = Logger::new(&dir).unwrap();
        let big = "x".repeat(200 * 1024);
        for i in 0..12 {
            l.write("INFO", "akis", &format!("satır {i} {big}"));
        }
        l.write("INFO", "akis", "son satır");
        assert!(dir.join("akis.log.1").is_file());
        assert!(!dir.join(format!("akis.log.{}", KEEP + 1)).exists());
        for n in 0..=KEEP {
            let p = if n == 0 {
                dir.join(FILE)
            } else {
                dir.join(format!("{FILE}.{n}"))
            };
            if let Ok(m) = std::fs::metadata(&p) {
                assert!(m.len() <= MAX_BYTES, "{p:?}");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(m.permissions().mode() & 0o777, 0o600);
                }
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(&dir).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o700);
        }
        // Son 256 KB'a iki uzun satır sığar; güncel dosya baştan okunmadığı için öncekine geçilmez.
        let t = tail(&dir, 3);
        assert_eq!(t.lines().count(), 2);
        assert!(t.lines().last().unwrap().ends_with("akis: son satır"));
        assert!(t.contains("satır 11"));
        // Kısa dosyada önceki dosyadan sırayla tamamlanır.
        let small = std::env::temp_dir().join(format!("akis-gunluk-k-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&small);
        std::fs::create_dir_all(&small).unwrap();
        std::fs::write(small.join("akis.log.1"), "a\nb\nc\n").unwrap();
        std::fs::write(small.join("akis.log"), "d\ne\n").unwrap();
        assert_eq!(tail(&small, 4), "b\nc\nd\ne");
        let _ = std::fs::remove_dir_all(&small);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
