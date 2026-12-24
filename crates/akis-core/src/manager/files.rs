//! Sağ tık ve özellikler penceresinin motoru (B09, B10, B11, B14): taşıma, yeniden adlandırma,
//! güvenli yeniden indirme, özet doğrulama ve indirmenin geçmişi.
//!
//! - Bitmiş dosya taşınır veya yeniden adlandırılır; hedefte aynı adda dosya varsa üzerine
//!   yazılmaz, hata döner.
//! - Durmuş indirmenin yarım parçası ve devam bilgisi birlikte taşınır; kaldığı yerden sürer.
//! - Sürerken verilen ad bekletilir ve indirme bitince uygulanır (B14). Sürerken klasör
//!   değiştirilemez.
//! - Yeniden indirmede eski dosya yenisi tamamlanana kadar yerinde kalır; sonra çöpe gider ve
//!   yenisi onun adını alır. Yeni indirme başarısız olursa eskisine dokunulmaz.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::{Manager, ManagerError};
use crate::checksum::{self, Algo, Check, Source};
use crate::download::state_path;
use crate::state::{DownloadId, LogEntry, Record, Status};
use crate::storage::{self, PART_SUFFIX};

/// Dosyayı taşır; başka diske taşınırken kopyalayıp eskisini siler.
pub fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            if let Err(e) = std::fs::copy(from, to) {
                let _ = std::fs::remove_file(to);
                return Err(e);
            }
            std::fs::remove_file(from)
        }
        Err(e) => Err(e),
    }
}

/// Galeri klasörünü taşır; başka diske taşınırken önce hepsi kopyalanır, sonra eskisi silinir.
fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    fn copy(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let target = to.join(e.file_name());
            if e.file_type()?.is_dir() {
                copy(&e.path(), &target)?;
            } else {
                std::fs::copy(e.path(), &target)?;
            }
        }
        Ok(())
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            if let Err(e) = copy(from, to) {
                let _ = std::fs::remove_dir_all(to);
                return Err(e);
            }
            std::fs::remove_dir_all(from)
        }
        r => r,
    }
}

/// İki yol aynı dosyayı mı gösteriyor (büyük/küçük harf duyarsız disklerde yalnızca harf değişimi).
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (a.canonicalize(), b.canonicalize()) {
            (Ok(x), Ok(y)) => {
                x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()
            }
            _ => false,
        }
    }
}

fn part_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{PART_SUFFIX}"))
}

fn taken(path: &Path) -> ManagerError {
    ManagerError::Refused(format!(
        "Bu klasörde aynı adda bir dosya var: {}",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ))
}

fn io_refused(what: &str, e: io::Error) -> ManagerError {
    ManagerError::Refused(format!("{what}: {e}"))
}

impl Manager {
    /// Klasörü ve/veya adı değiştirir (`None` olan aynı kalır).
    pub fn relocate(
        &self,
        id: DownloadId,
        dir: Option<PathBuf>,
        name: Option<&str>,
    ) -> Result<Record, ManagerError> {
        let rec = self.store.get(id)?;
        let new_name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => Some(
                crate::name::sanitize(n)
                    .ok_or_else(|| ManagerError::Refused("Geçersiz dosya adı.".into()))?,
            ),
            None => None,
        };
        let new_dir = dir.unwrap_or_else(|| rec.dir.clone());

        if self.is_active(id) || rec.status == Status::Running {
            if new_dir != rec.dir {
                return Err(ManagerError::Refused(
                    "İndirme sürerken klasörü değiştirilemez; önce durdurun.".into(),
                ));
            }
            // B14: ad bitince uygulanır; eski adın aynısıysa bekleyen ad kalkar.
            let pending = new_name.filter(|n| rec.name.as_deref() != Some(n.as_str()));
            if pending != rec.pending_name {
                self.store.set_pending_name(id, pending.as_deref())?;
                self.emit_record(id);
            }
            return Ok(self.store.get(id)?);
        }

        match rec.status {
            Status::Done => {
                let old = rec.path.clone().filter(|p| p.exists()).ok_or_else(|| {
                    ManagerError::Refused(
                        "Dosya diskte yok; taşınmış veya silinmiş olabilir.".into(),
                    )
                })?;
                let file_name = new_name.unwrap_or_else(|| {
                    old.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                if let Some(p) = storage::path_problem(&new_dir, &file_name) {
                    return Err(ManagerError::Refused(p));
                }
                let target = new_dir.join(&file_name);
                if target == old {
                    return Ok(rec);
                }
                if target.exists() && !same_file(&target, &old) {
                    return Err(taken(&target));
                }
                let mover = if old.is_dir() { move_dir } else { move_file };
                mover(&old, &target).map_err(|e| io_refused("Dosya taşınamadı", e))?;
                self.store
                    .set_location(id, &new_dir, Some(&file_name), Some(&target))?;
            }
            _ => {
                let target_name = new_name.or_else(|| rec.name.clone());
                if let Some(n) = &target_name
                    && let Some(p) = storage::path_problem(&new_dir, &format!("{n}{PART_SUFFIX}"))
                {
                    return Err(ManagerError::Refused(p));
                }
                // Yarım galerinin inen resimleri klasörüyle birlikte taşınır.
                if rec.settings.gallery.is_some()
                    && let (Some(cur), Some(next)) = (&rec.name, &target_name)
                {
                    let (from, to) = (rec.dir.join(cur), new_dir.join(next));
                    if from.is_dir() && from != to {
                        if to.exists() && !same_file(&to, &from) {
                            return Err(taken(&to));
                        }
                        move_dir(&from, &to).map_err(|e| io_refused("Klasör taşınamadı", e))?;
                    }
                }
                // Yarım parça ve devam bilgisi birlikte taşınır.
                if let (Some(cur), Some(next)) = (&rec.name, &target_name) {
                    let (part, tpart) = (part_of(&rec.dir, cur), part_of(&new_dir, next));
                    if part.exists() && tpart != part {
                        if tpart.exists() && !same_file(&tpart, &part) {
                            return Err(taken(&tpart));
                        }
                        move_file(&part, &tpart)
                            .map_err(|e| io_refused("Yarım dosya taşınamadı", e))?;
                        let (state, tstate) =
                            (state_path(&rec.dir, cur), state_path(&new_dir, next));
                        if state.exists()
                            && let Err(e) = move_file(&state, &tstate)
                        {
                            // Devam bilgisi olmadan parça işe yaramaz: geri al.
                            let _ = move_file(&tpart, &part);
                            return Err(io_refused("Devam bilgisi taşınamadı", e));
                        }
                    }
                }
                self.store
                    .set_location(id, &new_dir, target_name.as_deref(), None)?;
            }
        }
        self.emit_record(id);
        Ok(self.store.get(id)?)
    }

    /// Güvenli yeniden indirme. Bitmiş dosya yenisi gelene kadar yerinde kalır; yarım kalmış
    /// indirmede eldeki kısım silinip baştan başlanır.
    pub fn redownload(self: &Arc<Self>, id: DownloadId) -> Result<Record, ManagerError> {
        let rec = self.stopped(id)?;
        if rec.status != Status::Done {
            return self.restart(id);
        }
        let old = rec.path.as_deref().filter(|p| p.is_file());
        self.store.prepare_redownload(id, old)?;
        self.resume(id)
    }

    /// İndirme bitince: yeniden indirmede eskisinin yerine geçer, bekleyen ad uygulanır.
    pub(super) fn after_finish(&self, id: DownloadId) {
        let Ok(rec) = self.store.get(id) else { return };
        let Some(path) = rec.path.clone() else { return };
        let mut path = path;
        if let Some(old) = rec.replaces.as_deref() {
            if old != path && old.is_file() {
                let trash = self.trash_fn.read().unwrap().clone();
                match trash(old) {
                    Ok(()) if !old.exists() => {
                        // Biçim değiştiyse (MKV yerine MP4) eski ad yeni uzantıyla kullanılır.
                        let mut new = old.to_path_buf();
                        if let Some(ext) = path.extension()
                            && old.extension() != Some(ext)
                        {
                            new.set_extension(ext);
                            if new != path
                                && new.exists()
                                && let (Some(d), Some(n)) = (new.parent(), new.file_name())
                            {
                                new = storage::free_name(d, &n.to_string_lossy());
                            }
                        }
                        if new == path || std::fs::rename(&path, &new).is_ok() {
                            path = new;
                            let dir = path
                                .parent()
                                .map(Path::to_path_buf)
                                .unwrap_or(rec.dir.clone());
                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                            let _ = self
                                .store
                                .set_location(id, &dir, name.as_deref(), Some(&path));
                        }
                    }
                    Ok(()) => {}
                    Err(e) => {
                        let _ = self.store.log(
                            id,
                            "replace_failed",
                            Some(&format!("eski dosya çöpe atılamadı: {e}")),
                        );
                    }
                }
            }
            let _ = self.store.clear_replaces(id);
        }
        if let Some(n) = rec.pending_name.as_deref() {
            let dir = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(rec.dir.clone());
            let mut target = dir.join(n);
            if target != path && target.exists() && !same_file(&target, &path) {
                target = storage::free_name(&dir, n);
            }
            match std::fs::rename(&path, &target) {
                Ok(()) => {
                    let name = target.file_name().map(|n| n.to_string_lossy().into_owned());
                    let _ = self
                        .store
                        .set_location(id, &dir, name.as_deref(), Some(&target));
                }
                Err(e) => {
                    let _ = self.store.set_pending_name(id, None);
                    let _ = self.store.log(
                        id,
                        "rename_failed",
                        Some(&format!("yeni ad uygulanamadı: {e}")),
                    );
                }
            }
        }
    }

    fn done_file(&self, id: DownloadId) -> Result<PathBuf, ManagerError> {
        let rec = self.store.get(id)?;
        if rec.status != Status::Done {
            return Err(ManagerError::Refused(
                "Özet yalnızca tamamlanmış dosyada hesaplanır.".into(),
            ));
        }
        rec.path.filter(|p| p.is_file()).ok_or_else(|| {
            ManagerError::Refused("Dosya diskte yok; taşınmış veya silinmiş olabilir.".into())
        })
    }

    /// Bitmiş dosyanın özetleri (tek okumada). Uzun sürebilir: tokio dışında çağırın.
    pub fn checksums(
        &self,
        id: DownloadId,
        algos: &[Algo],
        stop: Option<&AtomicBool>,
    ) -> Result<Vec<(Algo, String)>, ManagerError> {
        let path = self.done_file(id)?;
        checksum::hash_file(&path, algos, stop).map_err(|e| io_refused("Dosya okunamadı", e))
    }

    /// Yapıştırılan özeti (onaltılık; algoritma uzunluktan anlaşılır) dosyayla karşılaştırır ve
    /// sonucu kayda yazar.
    pub fn verify(
        &self,
        id: DownloadId,
        value: &str,
        stop: Option<&AtomicBool>,
    ) -> Result<Check, ManagerError> {
        let (algo, expected) = checksum::parse_user(value).ok_or_else(|| {
            ManagerError::Refused(
                "Özet tanınmadı. MD5, SHA-1, SHA-256, SHA-512 veya CRC32 değerini onaltılık olarak yapıştırın."
                    .into(),
            )
        })?;
        let actual = self
            .checksums(id, &[algo], stop)?
            .pop()
            .map(|(_, v)| v)
            .unwrap_or_default();
        let check = Check {
            algo,
            ok: actual == expected,
            expected,
            source: Source::User,
        };
        self.store.add_check(id, &check)?;
        self.emit_record(id);
        Ok(check)
    }

    /// İndirmenin olay günlüğü, eskiden yeniye.
    pub fn history(&self, id: DownloadId) -> Result<Vec<LogEntry>, ManagerError> {
        Ok(self.store.history(id)?)
    }
}
