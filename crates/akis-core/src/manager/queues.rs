//! Kuyruklar (MDM E01, E02, E06): sırayla ve aynı anda en çok N indirme.
//!
//! Başlatılan kuyruk "pompa" ile beslenir: her indirme bittiğinde, kuyruğa ekleme yapıldığında
//! veya sınır artırıldığında sıradaki kayıtlar başlatılır. Yapılacak iş kalmayınca kuyruk
//! kendiliğinden durur ve `QueueDone` yayımlanır. Durdurulan kuyruğun sürmekte olan indirmeleri
//! duraklatılır ve "sırada"ya döner; kuyruk yeniden başlatılınca kaldıkları yerden sürer.
//!
//! Zamanlama (E03–E05) `schedule.rs`'te; burada uygulanır: zamanlayıcı görevi, kuyrukta başarısız
//! olan dosyanın yeniden denenmesi ve kuyruk sürerken uyanık tutma.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use jiff::ZonedDateTime as Zoned;

use super::{Event, Manager, ManagerError};
use crate::download::{self, RemoteChange, SyncStamp};
use crate::power::KeepAwake;
use crate::schedule::{self, Schedule};
use crate::state::{DownloadId, Queue, QueueId, QueueKind, Record, Status};

/// Zamanlayıcı en çok bu aralıkla saate bakar.
const TICK: Duration = Duration::from_secs(15);

/// Kuyruk başına en çok aynı anda indirme.
pub const MAX_ACTIVE: usize = 32;

impl Manager {
    /// Kuyruklar; sonraki zamanlanmış başlatma ve durdurma hesaplanmış olarak.
    pub fn queues(&self) -> Result<Vec<Queue>, ManagerError> {
        let now = Zoned::now();
        Ok(self
            .store
            .queues()?
            .into_iter()
            .map(|q| with_next(q, &now))
            .collect())
    }

    pub fn queue(&self, id: QueueId) -> Result<Queue, ManagerError> {
        Ok(with_next(self.store.queue(id)?, &Zoned::now()))
    }

    fn emit_queues(&self) {
        if let Ok(queues) = self.queues() {
            self.emit(Event::Queues { queues });
        }
    }

    /// Zamanlamayı denetleyip kaydeder (E03–E05).
    pub fn set_queue_schedule(&self, id: QueueId, s: Schedule) -> Result<Queue, ManagerError> {
        let s = s.normalize()?;
        self.store.set_queue_schedule(id, &s)?;
        self.sync_keep_awake();
        self.emit_queues();
        self.queue(id)
    }

    /// Zamanlayıcıyı başlatır (yalnızca veritabanının sahibi süreçte, bir kez): "açılışta
    /// başlat" kuyrukları hemen başlar, sonra saat düzenli denetlenir. Tokio içinden çağrılmalı.
    pub fn run_scheduler(self: &Arc<Self>) {
        if !self.is_owner() || self.scheduler.swap(true, Ordering::SeqCst) {
            return;
        }
        for q in self.store.queues().unwrap_or_default() {
            if q.schedule.on_launch && !q.running {
                let _ = self.start_queue(q.id);
            }
        }
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last = Zoned::now();
            loop {
                tokio::time::sleep(TICK).await;
                let Some(me) = me.upgrade() else { return };
                let now = Zoned::now();
                me.scheduler_tick(&last, &now);
                last = now;
            }
        });
    }

    /// `(after, until]` aralığına düşen zamanlanmış başlatma ve durdurmaları uygular.
    /// Zamanlayıcı görevi bunu çağırır; testler saati beklemeden doğrudan çağırır.
    pub fn scheduler_tick(self: &Arc<Self>, after: &Zoned, until: &Zoned) {
        let mut changed = false;
        for q in self.store.queues().unwrap_or_default() {
            match q.schedule.due(after, until) {
                Some(true) if !q.running => {
                    let _ = self.start_queue(q.id);
                }
                Some(false) if q.running => {
                    let _ = self.stop_queue(q.id);
                }
                _ => continue,
            }
            changed = true;
        }
        // Gün değişince "sonraki" saatler de değişir.
        if !changed && after.date() != until.date() {
            self.emit_queues();
        }
    }

    /// Kuyrukta başarısız olan indirme yeniden denenecekse (kuyruk, deneme no, en çok).
    pub(super) fn retry_slot(&self, id: DownloadId) -> Option<(QueueId, u32, u32)> {
        let q = self.store.get(id).ok()?.queue_id?;
        let queue = self.store.queue(q).ok()?;
        let max = queue.schedule.retries;
        if !queue.running || max == 0 {
            return None;
        }
        let mut tried = self.retried.lock().unwrap();
        let n = tried.entry(id).or_insert(0);
        if *n >= max {
            return None;
        }
        *n += 1;
        Some((q, *n, max))
    }

    /// Uyanık tutmak isteyen bir kuyruk sürüyorsa sistem uykusunu engeller, yoksa bırakır.
    fn sync_keep_awake(&self) {
        let need = self
            .store
            .queues()
            .unwrap_or_default()
            .iter()
            .any(|q| q.running && q.schedule.keep_awake);
        let mut awake = self.awake.lock().unwrap();
        if need && awake.is_none() {
            *awake = KeepAwake::new("Akis: indirme kuyrugu suruyor").ok();
        } else if !need {
            awake.take();
        }
    }

    /// Bu süreç şu an sistem uykusunu engelliyor mu.
    pub fn keeping_awake(&self) -> bool {
        self.awake.lock().unwrap().is_some()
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

    /// Kuyruğu başlatır: içindeki duraklatılmış indirmeler de sıraya girer. Senkronizasyon
    /// kuyruğunda tamamlanmış dosyalar da sunucuda değişmiş mi diye hafif bir istekle yeniden
    /// denetlenir (E01). Bekleyen / denetlenecek kayıt sayısı döner.
    pub fn start_queue(self: &Arc<Self>, id: QueueId) -> Result<usize, ManagerError> {
        let q = self.store.queue(id)?;
        let mut waiting = 0;
        let mut sync_done: Vec<Record> = Vec::new();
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
                Status::Done if q.kind == QueueKind::Sync => {
                    sync_done.push(r);
                }
                _ => {}
            }
        }
        self.store.set_queue_running(id, true)?;
        self.launched.lock().unwrap().insert(id, 0);
        {
            let mut tried = self.retried.lock().unwrap();
            for r in self.store.queue_waiting(id)? {
                tried.remove(&r.id);
            }
        }
        let checking = !sync_done.is_empty();
        if checking {
            self.sync_checking.lock().unwrap().insert(id);
        }
        self.sync_keep_awake();
        self.emit_queues();
        self.pump(id);
        if checking {
            let me = self.clone();
            tokio::spawn(async move {
                me.check_sync_queue(id, sync_done).await;
            });
        }
        Ok(waiting)
    }

    /// Senkronizasyon kuyruğundaki bitmiş dosyaları sunucuya karşı denetler; değişen ya da
    /// diskte olmayanları güvenli yeniden indirme için sıraya alır (E01).
    async fn check_sync_queue(self: &Arc<Self>, id: QueueId, done: Vec<Record>) {
        for rec in done {
            if !self.store.queue(id).is_ok_and(|q| q.running) {
                break;
            }
            let old = rec.path.as_deref().filter(|p| p.is_file());
            let changed = if old.is_none() {
                true
            } else {
                let prev = self.sync_stamp(rec.id).unwrap_or(SyncStamp {
                    etag: None,
                    last_modified: None,
                    size: rec.size,
                });
                match download::check_remote_change(&self.options(&rec), &prev).await {
                    Ok(RemoteChange::Changed) => true,
                    Ok(RemoteChange::Unchanged) => {
                        let _ = self
                            .store
                            .log(rec.id, "sync", Some("sunucuda değişiklik yok"));
                        false
                    }
                    Err(e) => {
                        let _ =
                            self.store
                                .log(rec.id, "sync", Some(&format!("denetlenemedi: {e}")));
                        false
                    }
                }
            };
            if changed
                && self.store.queue(id).is_ok_and(|q| q.running)
                && self.store.prepare_redownload(rec.id, old).is_ok()
                && self.store.set_status(rec.id, Status::Queued, None).is_ok()
            {
                let _ = self.store.log(
                    rec.id,
                    "sync",
                    Some("sunucuda değişti; yeniden indiriliyor"),
                );
                self.emit_record(rec.id);
                self.pump(id);
            }
        }
        self.sync_checking.lock().unwrap().remove(&id);
        self.pump(id);
    }

    /// Kuyruğu durdurur; sürenler duraklatılıp "sırada"ya döner. Durdurulan indirme sayısı.
    pub fn stop_queue(&self, id: QueueId) -> Result<usize, ManagerError> {
        self.store.queue(id)?;
        self.store.set_queue_running(id, false)?;
        self.sync_checking.lock().unwrap().remove(&id);
        let mut stopped = 0;
        for r in self.store.list()? {
            if r.queue_id == Some(id) && self.is_active(r.id) {
                self.requeue.lock().unwrap().insert(r.id);
                self.pause(r.id);
                stopped += 1;
            }
        }
        self.launched.lock().unwrap().remove(&id);
        self.sync_keep_awake();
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
            if self.sync_checking.lock().unwrap().contains(&id) {
                return;
            }
            let _ = self.store.set_queue_running(id, false);
            let launched = self.launched.lock().unwrap().remove(&id).unwrap_or(0);
            self.sync_keep_awake();
            self.emit_queues();
            self.emit(Event::QueueDone {
                id,
                name: q.name,
                launched,
                when_done: q.schedule.when_done,
            });
            return;
        }
        for w in waiting {
            if running >= q.max_active {
                break;
            }
            if self.resume(w).is_ok() {
                running += 1;
                *self.launched.lock().unwrap().entry(id).or_insert(0) += 1;
            }
        }
    }
}

fn with_next(mut q: Queue, now: &Zoned) -> Queue {
    let next = |t: &Option<schedule::Trigger>| {
        t.as_ref()
            .and_then(|t| t.next_after(now))
            .map(|z| schedule::millis(&z))
    };
    q.next_start = next(&q.schedule.start);
    q.next_stop = next(&q.schedule.stop);
    q
}
