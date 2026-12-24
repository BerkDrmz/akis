//! Güvenli silme ve geri alma (yeni özellik 4, MDM B13 farkı).
//!
//! `delete` kaydı hemen listeden gizler ama hiçbir şeyi silmez; `UNDO_WINDOW` boyunca
//! `undo_delete` ile geri gelir. Süre dolunca (veya bir sonraki açılışta) silme tamamlanır:
//! istenmişse bitmiş dosya **sistem çöpüne** gider (oradan geri alınabilir); yarım dosya ve
//! yan dosyası, kayıt olmadan sürdürülemeyeceği için kalıcı silinir.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::{Event, Manager, ManagerError, delete_partial};
use crate::state::{DownloadId, Record, Status, now_ms};

/// "Geri al" düğmesinin görünür kaldığı süre.
pub const UNDO_WINDOW: Duration = Duration::from_secs(10);

pub type TrashFn = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

/// Sistem çöpü. macOS'ta Finder'a betik göndermek yerine `NSFileManager` kullanılır
/// (otomasyon izni istemez).
pub fn system_trash() -> TrashFn {
    Arc::new(|p: &Path| {
        #[allow(unused_mut)]
        let mut ctx = trash::TrashContext::default();
        #[cfg(target_os = "macos")]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            ctx.set_delete_method(DeleteMethod::NsFileManager);
        }
        ctx.delete(p).map_err(std::io::Error::other)
    })
}

impl Manager {
    /// Testler ve gömülü kullanım için: çöp işlevi ve geri alma süresi.
    pub fn set_trash(&self, f: TrashFn, undo_window: Duration) {
        *self.trash_fn.write().unwrap() = f;
        *self.undo_window.lock().unwrap() = undo_window;
    }

    pub fn undo_window(&self) -> Duration {
        *self.undo_window.lock().unwrap()
    }

    /// Geri alınabilir silme. Sürenler önce durdurulur. `with_file`: bitmiş dosya da çöpe.
    /// Silinmeye işaretlenen kayıt sayısı.
    pub fn delete(
        self: &Arc<Self>,
        ids: &[DownloadId],
        with_file: bool,
    ) -> Result<usize, ManagerError> {
        let mut n = 0;
        for &id in ids {
            let rec = self.store.get(id)?;
            if !self.is_active(id) && rec.status == Status::Running {
                return Err(ManagerError::ElsewhereRunning);
            }
            self.pause(id);
            self.store.mark_deleting(id, with_file)?;
            self.emit(Event::Removed { id });
            n += 1;
        }
        let window = self.undo_window();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let me = self.clone();
            rt.spawn(async move {
                tokio::time::sleep(window).await;
                me.purge_deleted(now_ms() - window.as_millis() as i64);
            });
        }
        Ok(n)
    }

    /// Süresi dolmadıysa silmeyi geri alır. Geri gelen kayıtlar.
    pub fn undo_delete(&self, ids: &[DownloadId]) -> Result<Vec<Record>, ManagerError> {
        let mut back = Vec::new();
        for &id in ids {
            if self.store.undo_deleting(id)? {
                let rec = self.store.get(id)?;
                self.emit(Event::Updated {
                    record: rec.clone(),
                });
                back.push(rec);
            }
        }
        Ok(back)
    }

    /// Diskte artık olmayan tamamlanmış indirmeleri listeden kaldırır (geri alınabilir).
    pub fn delete_missing(self: &Arc<Self>) -> Result<Vec<DownloadId>, ManagerError> {
        let ids: Vec<DownloadId> = self
            .list()?
            .into_iter()
            .filter(|r| r.missing)
            .map(|r| r.id)
            .collect();
        self.delete(&ids, false)?;
        Ok(ids)
    }

    /// `before` zamanından önce silinmeye işaretlenenleri kalıcılaştırır.
    pub(super) fn purge_deleted(&self, before: i64) {
        let Ok(list) = self.store.deleting_before(before) else {
            return;
        };
        for (rec, with_file) in list {
            // Durdurulan indirme henüz kapanmadıysa sonraki turda.
            if self.is_active(rec.id) {
                continue;
            }
            self.finish_delete(&rec, with_file);
        }
    }

    /// Dosyayı (istenmişse çöpe) ve kaydı siler. Çöpe atılamayan bitmiş dosyaya dokunulmaz.
    pub(super) fn finish_delete(&self, rec: &Record, with_file: bool) {
        self.private_headers.lock().unwrap().remove(&rec.id);
        self.remove_sync_stamp(rec.id);
        // Yarım galerinin inen resimleri kalır; dosyalarıyla silinmesi istenmişse klasör çöpe.
        // Hiç inmemişse aynı adlı klasör başkasınındır, dokunulmaz.
        let half_gallery =
            (rec.status != Status::Done && rec.settings.gallery.is_some() && rec.downloaded > 0)
                .then(|| rec.name.as_ref().map(|n| rec.dir.join(n)))
                .flatten();
        if rec.status != Status::Done && half_gallery.is_none() {
            delete_partial(rec);
        } else if with_file
            && let Some(p) = rec.path.as_ref().or(half_gallery.as_ref())
            && p.exists()
        {
            let trash = self.trash_fn.read().unwrap().clone();
            if let Err(e) = trash(p) {
                let _ = self.store.log(
                    rec.id,
                    "trash_failed",
                    Some(&format!("{}: {e}", p.display())),
                );
            }
        }
        let _ = self.store.remove(rec.id);
    }
}
