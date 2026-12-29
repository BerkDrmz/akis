//! Tarayıcının indirip bitirdiği dosyayı listeye alma.
//!
//! Küçük dosyada tarayıcı, Akış devralana kadar işi bitirir; baştan indirmek yalnız zaman ve veri
//! kaybıdır. Uzantı böyle bir dosyayı tarayıcıda bırakır, biten dosyanın yolunu verir. Akış dosyanın
//! özetini alır, onu kendi klasörüne taşır ve kaydını olağan bir indirme gibi bitirir.

use crate::checksum::{self, Algo};
use crate::download::{DownloadError, Outcome};
use crate::storage;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Yalnız az önce biten dosya alınır: yanlış ya da eski bir yol kullanıcının başka dosyasını
/// yerinden oynatamaz.
const FRESH: Duration = Duration::from_secs(120);

/// Tarayıcının bitirdiği dosya ve bildirdiği boy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adopt {
    pub path: PathBuf,
    pub size: u64,
}

/// Olağan bir dosya mı, boyu tutuyor mu, az önce mi yazıldı?
pub fn check(a: &Adopt) -> io::Result<()> {
    let refuse = |m: &str| Err(io::Error::new(io::ErrorKind::InvalidInput, m.to_string()));
    let meta = std::fs::symlink_metadata(&a.path)?;
    if !a.path.is_absolute() || !meta.is_file() {
        return refuse("tarayıcının dosyası bulunamadı");
    }
    if a.size == 0 || meta.len() != a.size {
        return refuse("tarayıcının dosyası eksik");
    }
    if !changed(&meta).is_some_and(|t| t < FRESH) {
        return refuse("dosya az önce inmemiş");
    }
    Ok(())
}

/// Dosyanın adı ya da içi ne kadar önce değişti? Tarayıcı bitince dosyayı yeniden adlandırır.
#[cfg(unix)]
fn changed(meta: &std::fs::Metadata) -> Option<Duration> {
    use std::os::unix::fs::MetadataExt;
    let at = Duration::new(meta.ctime().try_into().ok()?, meta.ctime_nsec() as u32);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(now.saturating_sub(at))
}

#[cfg(not(unix))]
fn changed(meta: &std::fs::Metadata) -> Option<Duration> {
    let at = meta.created().ok()?.max(meta.modified().ok()?);
    Some(at.elapsed().unwrap_or_default())
}

/// Dosyayı diske yazdırır, özetini alır ve `dir` klasörüne taşır. Zaten oradaysa yerinde kalır.
pub(super) fn take(a: &Adopt, dir: &Path) -> Result<Outcome, DownloadError> {
    check(a)?;
    std::fs::File::open(&a.path)?.sync_all()?;
    let sha256 = checksum::hash_file(&a.path, &[Algo::Sha256], None)?
        .pop()
        .map(|(_, v)| v)
        .unwrap_or_default();
    std::fs::create_dir_all(dir)?;
    let home = a.path.parent().and_then(|p| p.canonicalize().ok());
    let path = if home.is_some() && home == dir.canonicalize().ok() {
        a.path.clone()
    } else {
        let name = a.path.file_name().and_then(|n| n.to_str());
        let name = name
            .and_then(crate::name::sanitize)
            .unwrap_or_else(|| "indirme".into());
        let to = storage::free_name(dir, &name);
        super::files::move_file(&a.path, &to)?;
        to
    };
    Ok(Outcome {
        path,
        size: a.size,
        sha256,
        checks: Vec::new(),
        received: 0,
        etag: None,
        last_modified: None,
    })
}
