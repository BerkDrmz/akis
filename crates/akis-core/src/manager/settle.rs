//! Biten dosyanın ve kaydının elektrik kesintisine karşı son güvencesi (Windows).
//!
//! Dosya, içeriği diske inmeden yayımlanmaz (`PartFile::finish`). "Bitti" kaydı ise veritabanının
//! günlüğünde bekleyebilir: arkadan hemen kalıcılaştırılır. O ana dek kayıtta bir işaret durur;
//! sonraki açılışta işaret varsa ve bilgisayar o arada yeniden başladıysa dosya, indirirken
//! alınan SHA-256 özetiyle denetlenir. Tutmayan "doğrulanamadı" olur; dosya silinmez.
//!
//! Akış'ın kendisi kapanırsa ya da çökerse sorun yoktur: yazılanı işletim sistemi tamamlar.
//! macOS'ta gerekmez; orada sıra güvencesi beklemeden alınır (`PartFile::sync`).

use super::*;
use crate::{checksum, storage};
use std::path::Path;

const KEY: &str = "unsettled:";
/// Dosyanın tarihi işaretten bu kadar sonraysa (ms) kullanıcı değiştirmiştir.
const EDITED_AFTER: u64 = 10_000;

#[derive(Serialize, serde::Deserialize)]
struct Unsettled {
    id: DownloadId,
    path: PathBuf,
    /// İşaretin konduğu an (Unix, ms).
    at: u64,
}

fn now_ms() -> u64 {
    ms(std::time::SystemTime::now())
}

fn ms(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Bilgisayarın açıldığı an (Unix, ms).
#[cfg(windows)]
fn boot_ms() -> u64 {
    // SAFETY: parametresiz, yan etkisiz çağrı.
    let up = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    now_ms().saturating_sub(up)
}

#[cfg(not(windows))]
fn boot_ms() -> u64 {
    0
}

/// "Bitti" kaydından önce çağrılır: işareti koyar. Yazdırmayı [`settle`] yapar.
pub(super) fn mark(store: &Store, id: DownloadId, path: &Path) {
    if cfg!(windows) && path.is_file() {
        put(store, id, path, now_ms());
    }
}

fn put(store: &Store, id: DownloadId, path: &Path, at: u64) {
    let mark = Unsettled {
        id,
        path: path.to_path_buf(),
        at,
    };
    let _ = store.set_setting(&format!("{KEY}{id}"), &mark);
}

/// Dosyayı arkadan diske yazdırır, sonra işareti kaldırır.
pub(super) fn settle(store: &Arc<Store>, id: DownloadId, path: &Path) {
    if !cfg!(windows) {
        return;
    }
    let (store, path) = (store.clone(), path.to_path_buf());
    std::thread::spawn(move || {
        if storage::flush(&path).is_ok() {
            let _ = store.remove_setting(&format!("{KEY}{id}"));
        }
        #[cfg(fjall)]
        let _ = store.confirm();
        #[cfg(not(fjall))]
        store.settle();
    });
}

/// Açılışta: işareti kalmış dosyaları arkadan denetler.
pub(super) fn check(store: &Arc<Store>) {
    if !cfg!(windows) {
        return;
    }
    let store = store.clone();
    std::thread::spawn(move || check_all(&store, boot_ms()));
}

fn check_all(store: &Store, boot: u64) {
    let marks: Vec<Unsettled> = store.settings_with_prefix(KEY).unwrap_or_default();
    for m in marks {
        if m.at < boot && broken(store, &m) {
            let _ = store.set_failure(
                m.id,
                Status::Failed,
                Some("Bilgisayar beklenmedik biçimde kapandığında dosya diske tam yazılmamış; baştan indirin."),
                Some(crate::explain::Code::Checksum),
            );
        } else if storage::flush(&m.path).is_err() && m.path.exists() {
            continue;
        }
        let _ = store.remove_setting(&format!("{KEY}{}", m.id));
    }
}

/// Dosya hâlâ kayıttaki dosya ama içi indirirken alınan özeti tutmuyor. Sonradan değiştirilen,
/// taşınan ya da silinen dosya bozuk sayılmaz.
fn broken(store: &Store, m: &Unsettled) -> bool {
    let Ok(rec) = store.get(m.id) else {
        return false;
    };
    let Some(expected) = rec.sha256 else {
        return false;
    };
    if rec.status != Status::Done || rec.path.as_deref() != Some(m.path.as_path()) {
        return false;
    }
    let edited = std::fs::metadata(&m.path)
        .and_then(|f| f.modified())
        // İndirmenin son dokunuşları (tarih, internet işareti) işaretten hemen sonra gelir.
        .map_or(true, |t| ms(t) > m.at + EDITED_AFTER);
    !edited
        && checksum::hash_file(&m.path, &[checksum::Algo::Sha256], None)
            .is_ok_and(|s| s.iter().all(|(_, v)| !v.eq_ignore_ascii_case(&expected)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Biten bir kayıt; dosyanın içi `disk`, indirirken alınan özet `good` içindir.
    fn done(store: &Store, dir: &Path, name: &str, good: &[u8], disk: &[u8]) -> DownloadId {
        let path = dir.join(name);
        std::fs::write(&path, good).unwrap();
        let sha = checksum::hash_file(&path, &[checksum::Algo::Sha256], None).unwrap()[0]
            .1
            .clone();
        std::fs::write(&path, disk).unwrap();
        let new = NewDownload {
            url: "https://ornek.test/a".into(),
            dir: dir.into(),
            ..Default::default()
        };
        let id = store.insert(&new, Status::Running).unwrap().id;
        store
            .finish(id, &path, good.len() as u64, &sha, &[])
            .unwrap();
        put(store, id, &path, now_ms() + 1000);
        id
    }

    #[test]
    fn a_file_lost_in_a_power_cut_is_reported_and_an_intact_one_is_not() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::in_memory().unwrap();
        let ok = done(&store, d.path(), "saglam.bin", b"icerik", b"icerik");
        let bad = done(&store, d.path(), "bozuk.bin", b"icerik", &[0; 6]);

        // Bilgisayar işaretten sonra yeniden başlamış.
        check_all(&store, now_ms() + 60_000);
        assert_eq!(store.get(ok).unwrap().status, Status::Done);
        let rec = store.get(bad).unwrap();
        assert_eq!(rec.status, Status::Failed);
        assert!(d.path().join("bozuk.bin").exists(), "dosya silinmez");
        let left: Vec<Unsettled> = store.settings_with_prefix(KEY).unwrap();
        assert!(left.is_empty());
    }

    #[test]
    fn without_a_restart_or_after_an_edit_nothing_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::in_memory().unwrap();
        let id = done(&store, d.path(), "a.bin", b"icerik", b"baska!");
        // Yalnızca Akış kapanıp açılmış: yazılanı işletim sistemi tamamlar.
        check_all(&store, 0);
        assert_eq!(store.get(id).unwrap().status, Status::Done);

        // Kullanıcı dosyayı sonradan değiştirmiş.
        put(&store, id, &d.path().join("a.bin"), now_ms() - 60_000);
        check_all(&store, now_ms());
        assert_eq!(store.get(id).unwrap().status, Status::Done);
    }
}
