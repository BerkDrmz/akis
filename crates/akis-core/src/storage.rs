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
        // kMDItemWhereFroms ikili plist bekler; şimdilik yalnızca karantina yazılır (M2'de plist kodlayıcı).
        let _ = url;
    }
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
