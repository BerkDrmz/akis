//! Kuyruklar (MDM E01, E02, E06): sırayla ve aynı anda en çok N indirme.
//!
//! Başlatılan kuyruk "pompa" ile beslenir: her indirme bittiğinde, kuyruğa ekleme yapıldığında
//! veya sınır artırıldığında sıradaki kayıtlar başlatılır. Yapılacak iş kalmayınca kuyruk
//! kendiliğinden durur ve `QueueDone` yayımlanır. Durdurulan kuyruğun sürmekte olan indirmeleri
//! duraklatılır ve "sırada"ya döner; kuyruk yeniden başlatılınca kaldıkları yerden sürer.

use std::sync::Arc;

use super::{Event, Manager, ManagerError};
use crate::state::{DownloadId, Queue, QueueId, QueueKind, Status};

/// Kuyruk başına en çok aynı anda indirme.
pub const MAX_ACTIVE: usize = 32;

impl Manager {
    pub fn queues(&self) -> Result<Vec<Queue>, ManagerError> {
        Ok(self.store.queues()?)
    }

    fn emit_queues(&self) {
        if let Ok(queues) = self.store.queues() {
            self.emit(Event::Queues { queues });
        }
    }

    fn clean_name(name: &str) -> Result<String, ManagerError> {
        let n = name.trim();
        if n.is_empty() {
            return Err(ManagerError::Refused("Kuyruk adı boş olamaz.".into()));
        }
        Ok(n.to_string())
    }

    pub fn create_queue(&self, name: &str, max_active: usize) -> Result<Queue, ManagerError> {
        let q = self
            .store
            .create_queue(&Self::clean_name(name)?, max_active.clamp(1, MAX_ACTIVE))?;
        self.emit_queues();
        Ok(q)
    }

    /// Ad ve aynı anda indirme sayısı. Sınır artarsa başlatılmış kuyruk hemen beslenir.
    pub fn update_queue(
        self: &Arc<Self>,
        id: QueueId,
        name: &str,
        max_active: usize,
    ) -> Result<Queue, ManagerError> {
        self.store.update_queue(
            id,
            &Self::clean_name(name)?,
            max_active.clamp(1, MAX_ACTIVE),
        )?;
        self.emit_queues();
        self.pump(id);
        Ok(self.store.queue(id)?)
    }

    /// Yalnızca kullanıcı kuyrukları silinir; içindekiler ana kuyruğa geçer.
    pub fn delete_queue(&self, id: QueueId) -> Result<(), ManagerError> {
        let q = self.store.queue(id)?;
        if q.kind != QueueKind::User {
            return Err(ManagerError::Refused(
                "Yerleşik kuyruklar silinemez.".into(),
            ));
        }
        let members: Vec<DownloadId> = self
            .store
            .list()?
            .into_iter()
            .filter(|r| r.queue_id == Some(id))
            .map(|r| r.id)
            .collect();
        self.store.delete_queue(id)?;
        for m in members {
            self.emit_record(m);
        }
        self.emit_queues();
        Ok(())
    }

    /// Kuyruğu başlatır: içindeki duraklatılmış indirmeler de sıraya girer. Bekleyen kayıt sayısı.
    pub fn start_queue(self: &Arc<Self>, id: QueueId) -> Result<usize, ManagerError> {
        self.store.queue(id)?;
        let mut waiting = 0;
        for r in self.store.list()? {
            if r.queue_id != Some(id) || self.is_active(r.id) || r.needs_link {
                continue;
            }
            match r.status {
                Status::Queued => waiting += 1,
                Status::Paused => {
                    self.store.set_status(r.id, Status::Queued, None)?;
                    self.emit_record(r.id);
                    waiting += 1;
                }
                _ => {}
            }
        }
        self.store.set_queue_running(id, true)?;
        self.emit_queues();
        self.pump(id);
        Ok(waiting)
    }

    /// Kuyruğu durdurur; sürenler duraklatılıp "sırada"ya döner. Durdurulan indirme sayısı.
    pub fn stop_queue(&self, id: QueueId) -> Result<usize, ManagerError> {
        self.store.queue(id)?;
        self.store.set_queue_running(id, false)?;
        let mut stopped = 0;
        for r in self.store.list()? {
            if r.queue_id == Some(id) && self.is_active(r.id) {
                self.requeue.lock().unwrap().insert(r.id);
                self.pause(r.id);
                stopped += 1;
            }
        }
        self.emit_queues();
        Ok(stopped)
    }

    /// İndirmeleri kuyruğun sonuna taşır (`None`: kuyruktan çıkar).
    pub fn move_to_queue(
        self: &Arc<Self>,
        ids: &[DownloadId],
        queue: Option<QueueId>,
    ) -> Result<(), ManagerError> {
        if let Some(q) = queue {
            self.store.queue(q)?;
        }
        self.store.assign_queue(ids, queue)?;
        for &id in ids {
            self.emit_record(id);
        }
        if let Some(q) = queue {
            self.pump(q);
        }
        Ok(())
    }

    /// Kuyruk sırası (E06): `ids` bu sırayla başa gelir.
    pub fn reorder_queue(&self, queue: QueueId, ids: &[DownloadId]) -> Result<(), ManagerError> {
        self.store.queue(queue)?;
        self.store.reorder_queue(queue, ids)?;
        for r in self.store.list()? {
            if r.queue_id == Some(queue) {
                self.emit(Event::Updated { record: r });
            }
        }
        Ok(())
    }

    /// Başlatılmış kuyruğu sınırına kadar doldurur; iş kalmadıysa kuyruğu bitirir.
    pub(super) fn pump(self: &Arc<Self>, id: QueueId) {
        let _guard = self.pump_lock.lock().unwrap();
        let Ok(q) = self.store.queue(id) else { return };
        if !q.running {
            return;
        }
        let active: Vec<DownloadId> = self.active.lock().unwrap().keys().copied().collect();
        let mut running = active
            .iter()
            .filter(|&&a| self.store.get(a).is_ok_and(|r| r.queue_id == Some(id)))
            .count();
        let waiting: Vec<DownloadId> = match self.store.queue_waiting(id) {
            Ok(l) => l
                .into_iter()
                .filter(|r| r.status == Status::Queued && !self.is_active(r.id))
                .map(|r| r.id)
                .collect(),
            Err(_) => return,
        };
        if running == 0 && waiting.is_empty() {
            let _ = self.store.set_queue_running(id, false);
            self.emit_queues();
            self.emit(Event::QueueDone { id, name: q.name });
            return;
        }
        for w in waiting {
            if running >= q.max_active {
                break;
            }
            if self.resume(w).is_ok() {
                running += 1;
            }
        }
    }
}
