//! Geçici `.akis.part` dosyası, konumlu yazma, özet ve atomik yayımlama.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub const PART_SUFFIX: &str = ".akis.part";

pub struct PartFile {
    file: File,
    path: PathBuf,
}

impl PartFile {
    /// Hedef klasörde `<ad>.akis.part` oluşturur veya açar; boyut biliniyorsa yer ayırır.
    pub fn open(dir: &Path, name: &str, size: Option<u64>) -> io::Result<Self> {
        let path = dir.join(format!("{name}{PART_SUFFIX}"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        if let Some(size) = size {
            preallocate(&file, size)?;
        }
        Ok(Self { file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        write_all_at(&self.file, buf, offset)
    }

    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_data()
    }

    pub fn set_len(&self, len: u64) -> io::Result<()> {
        self.file.set_len(len)
    }
}

#[cfg(unix)]
fn write_all_at(f: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.write_all_at(buf, offset)
}

#[cfg(windows)]
fn write_all_at(f: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    if f.metadata()?.len() >= size {
        return Ok(());
    }
    let mut store = libc::fstore_t {
        fst_flags: libc::F_ALLOCATECONTIG,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: size as libc::off_t,
        fst_bytesalloc: 0,
    };
    // Bitişik yer yoksa bitişik olmayan ayırmayı dene; ikisi de başarısızsa set_len yeterli.
    unsafe {
        if libc::fcntl(f.as_raw_fd(), libc::F_PREALLOCATE, &store) == -1 {
            store.fst_flags = libc::F_ALLOCATEALL;
            libc::fcntl(f.as_raw_fd(), libc::F_PREALLOCATE, &store);
        }
    }
    f.set_len(size)
}

#[cfg(target_os = "linux")]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let r = unsafe { libc::fallocate(f.as_raw_fd(), 0, 0, size as libc::off_t) };
    if r != 0 {
        f.set_len(size)?;
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    f.set_len(size)
}

/// Dosyanın SHA-256 özetini (küçük harf onaltılık) hesaplar.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Klasörün (yoksa var olan en yakın üst klasörün) bulunduğu diskteki boş alan.
/// İlk değer ölçülen klasör.
pub fn free_space(dir: &Path) -> io::Result<(PathBuf, u64)> {
    let mut p = dir;
    while !p.exists() {
        p = p
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "klasör yok"))?;
    }
    available(p).map(|n| (p.to_path_buf(), n))
}

#[cfg(unix)]
fn available(p: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: geçerli C yolu ve yazılabilir yapı.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs başarılı döndü, yapı dolu.
    let st = unsafe { st.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(windows)]
fn available(p: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            avail: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut avail = 0u64;
    // SAFETY: NUL ile biten geniş dizge; diğer çıkışlar isteğe bağlı.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(avail)
}

/// Yol ve ad uzunluğu sınırları (Windows klasik MAX_PATH, macOS/Linux ad 255 bayt).
pub const MAX_NAME_BYTES: usize = 255;
pub const MAX_PATH_CHARS: usize = if cfg!(windows) { 259 } else { 1023 };

/// Hedef yol çok uzunsa açıklaması.
pub fn path_problem(dir: &Path, name: &str) -> Option<String> {
    if name.len() > MAX_NAME_BYTES {
        return Some(format!(
            "Dosya adı çok uzun ({} bayt, en fazla {MAX_NAME_BYTES})",
            name.len()
        ));
    }
    let full = dir.join(name);
    let n = full.as_os_str().to_string_lossy().chars().count();
    (n > MAX_PATH_CHARS)
        .then(|| format!("Tam yol çok uzun ({n} karakter, en fazla {MAX_PATH_CHARS})"))
}

/// `dir/name` doluysa `name (1).ext`, `name (2).ext` … arasından boş olanı seçer.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("sonsuz aday")
}

/// Geçici dosyayı hedefe atomik taşır; aynı ad varsa numaralı ad seçer. Son yolu döndürür.
pub fn publish(
    part: &Path,
    dir: &Path,
    name: &str,
    source_url: Option<&str>,
) -> io::Result<PathBuf> {
    let target = free_name(dir, name);
    fs::rename(part, &target)?;
    mark_origin(&target, source_url);
    Ok(target)
}

/// İnternetten gelme işareti. Başarısızlık indirmeyi bozmaz.
#[cfg(target_os = "macos")]
pub fn mark_origin(path: &Path, source_url: Option<&str>) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Biçim: bayraklar;zaman(hex);ajan;UUID. 0081 = indirildi, kullanıcı onayı bekliyor.
    let value = format!("0081;{now:x};Akış;");
    let set = |attr: &str, val: &[u8]| {
        if let Ok(name) = CString::new(attr) {
            unsafe {
                libc::setxattr(
                    cpath.as_ptr(),
                    name.as_ptr(),
                    val.as_ptr().cast(),
                    val.len(),
                    0,
                    0,
                );
            }
        }
    };
    set("com.apple.quarantine", value.as_bytes());
    if let Some(url) = source_url {
        // Finder'ın "Nereden" satırı ve Spotlight; Safari ile aynı biçim (dize dizisi, ikili plist).
        set(
            "com.apple.metadata:kMDItemWhereFroms",
            &binary_plist_strings(&[url]),
        );
    }
}

/// Yalnızca dize dizisi içeren ikili plist (`bplist00`). `kMDItemWhereFroms` için yeterli;
/// ASCII dışı dizeler UTF-16BE yazılır.
pub fn binary_plist_strings(items: &[&str]) -> Vec<u8> {
    fn len_marker(out: &mut Vec<u8>, kind: u8, n: usize) {
        if n < 15 {
            out.push(kind | n as u8);
        } else {
            out.push(kind | 0x0f);
            match n {
                0..=0xff => out.extend([0x10, n as u8]),
                0x100..=0xffff => {
                    out.push(0x11);
                    out.extend((n as u16).to_be_bytes());
                }
                _ => {
                    out.push(0x12);
                    out.extend((n as u32).to_be_bytes());
                }
            }
        }
    }
    let count = items.len() + 1;
    // Nesne başvuruları tek baytta: en çok 255 nesne (fazlası kesilir).
    let items = &items[..items.len().min(254)];
    let mut out = b"bplist00".to_vec();
    let mut offsets = Vec::with_capacity(count);
    offsets.push(out.len());
    len_marker(&mut out, 0xa0, items.len());
    out.extend((1..=items.len()).map(|i| i as u8));
    for s in items {
        offsets.push(out.len());
        if s.is_ascii() {
            len_marker(&mut out, 0x50, s.len());
            out.extend(s.as_bytes());
        } else {
            let units: Vec<u16> = s.encode_utf16().collect();
            len_marker(&mut out, 0x60, units.len());
            for u in units {
                out.extend(u.to_be_bytes());
            }
        }
    }
    let table = out.len();
    let size: u8 = match table {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 4,
    };
    for o in &offsets {
        out.extend(&(*o as u32).to_be_bytes()[4 - size as usize..]);
    }
    out.extend([0u8; 6]);
    out.push(size);
    out.push(1);
    out.extend((offsets.len() as u64).to_be_bytes());
    out.extend(0u64.to_be_bytes());
    out.extend((table as u64).to_be_bytes());
    out
}

#[cfg(target_os = "linux")]
pub fn mark_origin(path: &Path, source_url: Option<&str>) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let (Some(url), Ok(cpath)) = (source_url, CString::new(path.as_os_str().as_bytes())) else {
        return;
    };
    let name = c"user.xdg.origin.url";
    unsafe {
        libc::setxattr(
            cpath.as_ptr(),
            name.as_ptr(),
            url.as_ptr().cast(),
            url.len(),
            0,
        );
    }
}

#[cfg(windows)]
pub fn mark_origin(path: &Path, source_url: Option<&str>) {
    let mut ads = path.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    let mut body = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(url) = source_url {
        body.push_str(&format!("HostUrl={url}\r\n"));
    }
    let _ = fs::write(PathBuf::from(ads), body);
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn mark_origin(_path: &Path, _source_url: Option<&str>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_plist_has_header_and_trailer() {
        let b = binary_plist_strings(&["https://a/x"]);
        assert!(b.starts_with(b"bplist00"));
        // Son 8 bayt ofset tablosunun konumu, ondan önceki 8 bayt kök (0).
        let table = u64::from_be_bytes(b[b.len() - 8..].try_into().unwrap()) as usize;
        assert_eq!(b[table], 8, "kök nesne başlıktan hemen sonra");
        assert_eq!(b[8], 0xa1, "tek elemanlı dizi");
    }

    /// macOS'un kendi okuyucusuyla doğrulama (uzun, ASCII dışı ve çok elemanlı).
    #[cfg(target_os = "macos")]
    #[test]
    fn plutil_reads_where_froms() {
        let long = format!("https://ornek.com/{}", "a".repeat(300));
        let items = [
            "https://ornek.com/dosya.zip",
            "https://ornek.com/İndirme sayfası",
            long.as_str(),
        ];
        let path = std::env::temp_dir().join(format!("akis-plist-{}.plist", std::process::id()));
        fs::write(&path, binary_plist_strings(&items)).unwrap();
        let out = std::process::Command::new("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&path)
            .output()
            .unwrap();
        let _ = fs::remove_file(&path);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(got, items);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn published_file_carries_quarantine_and_where_froms() {
        let dir = std::env::temp_dir().join(format!("akis-origin-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let part = dir.join("x.bin.akis.part");
        fs::write(&part, b"veri").unwrap();
        let path = publish(&part, &dir, "x.bin", Some("https://ornek.com/x.bin")).unwrap();
        let read = |attr: &str| {
            std::process::Command::new("xattr")
                .args(["-px", attr])
                .arg(&path)
                .output()
                .unwrap()
        };
        assert!(read("com.apple.quarantine").status.success());
        let wf = read("com.apple.metadata:kMDItemWhereFroms");
        assert!(wf.status.success());
        let hex: String = String::from_utf8_lossy(&wf.stdout)
            .split_whitespace()
            .collect::<String>()
            .to_ascii_lowercase();
        assert_eq!(
            hex,
            hex::encode(binary_plist_strings(&["https://ornek.com/x.bin"]))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn free_name_numbers_duplicates() {
        let dir = std::env::temp_dir().join(format!("akis-name-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.zip"), b"x").unwrap();
        fs::write(dir.join("a (1).zip"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.zip"), dir.join("a (2).zip"));
        assert_eq!(free_name(&dir, "b"), dir.join("b"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
