//! The journal and keyspace are the sole persistent source of truth. The owner
//! rebuilds the in-process lookup tables from Fjall on open. Publish the changes
//! to readers only after the complete write batch has succeeded.
use super::*;
use fjall::config::CompressionPolicy;
use fjall::{CompressionType, Database, Keyspace, KeyspaceCreateOptions, PersistMode};
use std::collections::{BTreeMap, BTreeSet};
type Res<T> = Result<T, StoreError>;
const META: &[u8] = b"#version";
/// Profil klasöründe Fjall'ın dosyaları.
pub(super) const DATA: &str = "fjall-store";
/// Günlük bundan büyükse kayıtlar arkada sıkıştırılmış tabloya aktarılır; yoksa her açılış
/// bütün günlüğü baştan okur. `vendor/fjall` içindeki `ROTATE_AT_BYTES`'tan büyük olmalı.
const JOURNAL: u64 = 1 << 20;
/// Tek tek değişikliklerin kalıcılığı. Windows'ta diski bekletmez, uygulamanın çökmesine
/// dayanır; biten indirme arkadan kalıcılaştırılır (`manager/settle.rs`).
const EACH: PersistMode = if cfg!(windows) {
    PersistMode::Buffer
} else {
    PersistMode::SyncAll
};
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Job {
    pub(super) record: Record,
    pub(super) deleted: Option<(i64, bool)>,
}
#[derive(Serialize, Deserialize)]
enum Value {
    Job(Box<Job>),
    Event(i64, u64, LogEntry),
    Queue(Queue),
    Host(HostProfile),
    Setting(String, String),
}
fn number(prefix: u8, id: i64) -> Vec<u8> {
    let mut key = Vec::with_capacity(9);
    key.push(prefix);
    key.extend(id.to_be_bytes());
    key
}
/// Boş (`null`) alanlar yazılmaz; okurken yokluğu da boş sayılır.
fn compact(v: &Value) -> Res<Vec<u8>> {
    fn strip(v: &mut serde_json::Value) {
        if let serde_json::Value::Object(m) = v {
            m.retain(|_, v| !v.is_null());
            m.values_mut().for_each(strip);
        }
    }
    let mut json = serde_json::to_value(v)?;
    // Ayarın değeri kullanıcının metnidir; olduğu gibi kalır.
    if !matches!(v, Value::Setting(..)) {
        strip(&mut json);
    }
    Ok(serde_json::to_vec(&json)?)
}
fn event_key(id: i64, n: u64) -> Vec<u8> {
    let mut key = number(b'e', id);
    key.extend(n.to_be_bytes());
    key
}
/// Depodaki satırları okur; geçmiş uzunsa işi çekirdeklere böler. Sıra korunur.
fn parse(raw: &[(fjall::Slice, fjall::Slice)]) -> Res<Vec<Value>> {
    fn part(raw: &[(fjall::Slice, fjall::Slice)]) -> Res<Vec<Value>> {
        raw.iter()
            .map(|(k, v)| {
                let value: Value = serde_json::from_slice(v)?;
                if value.key() != k[..] {
                    return Err(io::Error::other("key mismatch").into());
                }
                Ok(value)
            })
            .collect()
    }
    if raw.len() < 500 {
        return part(raw);
    }
    std::thread::scope(|s| {
        let parts: Vec<_> = raw
            .chunks(raw.len().div_ceil(4))
            .map(|c| s.spawn(move || part(c)))
            .collect();
        let mut all = Vec::with_capacity(raw.len());
        for p in parts {
            all.extend(p.join().map_err(|_| io::Error::other("read failed"))??);
        }
        Ok(all)
    })
}
impl Value {
    fn key(&self) -> Vec<u8> {
        match self {
            Self::Job(j) => number(b'd', j.record.id),
            Self::Event(id, n, _) => event_key(*id, *n),
            Self::Queue(q) => number(b'q', q.id),
            Self::Host(h) => format!("h{}", h.host).into_bytes(),
            Self::Setting(k, _) => format!("s{k}").into_bytes(),
        }
    }
}
enum Change {
    Put(Value),
    Remove(i64),
    DropQueue(i64),
    Unset(String),
    Forget(String),
}
use Change::Put;
struct Disk {
    db: Database,
    rows: Keyspace,
    /// Son aktarmadan beri günlüğe yazılan bayt.
    written: u64,
    _lock: std::fs::File,
}
impl Disk {
    fn rotate(&self) {
        if let Err(e) = self.rows.rotate_memtable() {
            log::warn!("kayıtlar tabloya aktarılamadı: {e}");
        }
    }
}
#[derive(Default)]
pub(super) struct Engine {
    disk: Option<Disk>,
    failed: bool,
    jobs: BTreeMap<i64, Job>,
    ordered: BTreeSet<(i64, i64)>,
    // Historical records stay on disk. Only sequence numbers are needed to
    // append an event atomically with a state transition.
    event_count: BTreeMap<i64, usize>,
    events: BTreeMap<i64, Vec<LogEntry>>,
    queues: BTreeMap<i64, Queue>,
    hosts: BTreeMap<String, HostProfile>,
    settings: BTreeMap<String, String>,
}
impl Engine {
    pub(super) fn memory() -> Res<Self> {
        let mut e = Self::default();
        e.bootstrap()?;
        Ok(e)
    }
    fn bootstrap(&mut self) -> Res<()> {
        self.commit(vec![
            Put(Value::Queue(Queue {
                id: MAIN_QUEUE,
                name: "Ana kuyruk".into(),
                kind: QueueKind::Main,
                max_active: 3,
                running: false,
                schedule: Schedule::default(),
                next_start: None,
                next_stop: None,
            })),
            Put(Value::Queue(Queue {
                id: SYNC_QUEUE,
                name: "Senkronizasyon".into(),
                kind: QueueKind::Sync,
                max_active: 3,
                running: false,
                schedule: Schedule::default(),
                next_start: None,
                next_stop: None,
            })),
        ])
    }
    pub(super) fn open(dir: &Path, lock: std::fs::File) -> Res<Self> {
        let path = dir.join(DATA);
        let fresh = !path.try_exists()?;
        if !fresh && !path.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("invalid data directory").into());
        }
        let db = Database::builder(&path).open()?;
        if !fresh && !db.keyspace_exists("records") {
            return Err(io::Error::other("profile incomplete").into());
        }
        let rows = db.keyspace("records", || {
            let lz4 = CompressionPolicy::all(CompressionType::Lz4);
            KeyspaceCreateOptions::default().data_block_compression_policy(lz4)
        })?;
        let mut e = Self::default();
        if !fresh {
            let raw = rows
                .get(META)?
                .ok_or_else(|| io::Error::other("missing native format marker"))?;
            let found: i64 = serde_json::from_slice(&raw)?;
            if found != SCHEMA_VERSION {
                return Err(StoreError::TooNew {
                    found,
                    supported: SCHEMA_VERSION,
                });
            }
            let mut raw = Vec::new();
            for item in rows.iter() {
                let (k, v) = item.into_inner()?;
                if &k[..] == META {
                    continue;
                }
                if k.first() == Some(&b'e') && k.len() == 17 {
                    let id = i64::from_be_bytes(k[1..9].try_into().unwrap());
                    let n = u64::from_be_bytes(k[9..].try_into().unwrap());
                    let count = e.event_count.entry(id).or_default();
                    if n != *count as u64 {
                        return Err(io::Error::other("event sequence gap").into());
                    }
                    *count += 1;
                    continue;
                }
                raw.push((k, v));
            }
            for value in parse(&raw)? {
                e.apply(Put(value));
            }
            if !e.queues.contains_key(&MAIN_QUEUE)
                || !e.queues.contains_key(&SYNC_QUEUE)
                || e.jobs.values().any(|j| {
                    j.record
                        .queue_id
                        .is_some_and(|q| !e.queues.contains_key(&q))
                })
                || e.event_count.keys().any(|id| !e.jobs.contains_key(id))
            {
                return Err(io::Error::other("inconsistent native profile").into());
            }
        }
        e.disk = Some(Disk {
            db,
            rows,
            written: 0,
            _lock: lock,
        });
        if fresh {
            e.bootstrap()?;
            // Windows'ta klasör kaydını NTFS günlüğü taşır; ayrıca eşitlenemez.
            #[cfg(unix)]
            for d in [&path, dir] {
                std::fs::File::open(d)?.sync_all()?;
            }
        }
        Ok(e)
    }
    #[cfg(any(windows, all(test, target_os = "macos")))]
    /// Taşınan kayıtlar yeni açılmış boş depoya tek parça, kalıcı yazılır.
    pub(super) fn fill(&mut self, data: &super::import::Profile) -> Res<()> {
        let mut all = Vec::new();
        let mut counts = BTreeMap::<i64, u64>::new();
        all.extend(data.queues.iter().cloned().map(|q| Put(Value::Queue(q))));
        all.extend((data.jobs.iter().cloned()).map(|j| Put(Value::Job(Box::new(j)))));
        for (id, event) in &data.events {
            let n = counts.entry(*id).or_default();
            all.push(Put(Value::Event(*id, *n, event.clone())));
            *n += 1;
        }
        all.extend(data.hosts.iter().cloned().map(|h| Put(Value::Host(h))));
        all.extend((data.settings.iter()).map(|(k, v)| Put(Value::Setting(k.clone(), v.clone()))));
        self.commit_as(all, PersistMode::SyncAll)
    }
    #[cfg(any(windows, all(test, target_os = "macos")))]
    /// Depodakiler taşınanlarla birebir aynı mı.
    pub(super) fn holds(&self, data: &super::import::Profile) -> Res<bool> {
        let mut events = BTreeMap::<i64, Vec<LogEntry>>::new();
        for (id, event) in &data.events {
            events.entry(*id).or_default().push(event.clone());
        }
        for j in &data.jobs {
            let id = j.record.id;
            let same = (self.jobs.get(&id))
                .is_some_and(|had| had.record == j.record && had.deleted == j.deleted);
            if !same || self.history(id)? != events.remove(&id).unwrap_or_default() {
                return Ok(false);
            }
        }
        Ok(events.is_empty()
            && self.jobs.len() == data.jobs.len()
            && data
                .queues
                .iter()
                .all(|q| self.queues.get(&q.id) == Some(q))
            && self.hosts.len() == data.hosts.len()
            && (data.hosts.iter()).all(|h| self.hosts.get(&h.host) == Some(h))
            && self.settings == data.settings)
    }
    /// Günlük büyüdüyse kayıtları arkada tabloya aktarmaya başlar. Günlük ancak tablo diske
    /// indikten sonra silinir; yarıda kalırsa kayıtlar günlükte durur, sonraki açılışta yine denenir.
    pub(super) fn tidy(&self) {
        let Some(d) = &self.disk else { return };
        if d.db.journal_disk_space().is_ok_and(|n| n >= JOURNAL) {
            d.rotate();
        }
    }
    /// [`Self::insert_soon`] sonrasında kilidin dışında diske indirmek için.
    pub(super) fn database(&self) -> Option<Database> {
        self.disk.as_ref().map(|d| d.db.clone())
    }
    pub(super) fn fail(&mut self) {
        self.failed = true;
    }
    pub(super) fn ready(&self) -> Res<()> {
        if self.failed {
            Err(io::Error::other("storage failure, restart needed").into())
        } else {
            Ok(())
        }
    }
    fn commit(&mut self, changes: Vec<Change>) -> Res<()> {
        self.commit_as(changes, EACH)
    }
    fn commit_as(&mut self, changes: Vec<Change>, mode: PersistMode) -> Res<()> {
        if changes.is_empty() {
            return Ok(());
        }
        if let Some(d) = &mut self.disk {
            let mut written = 0;
            let mut b = d.db.batch().durability(Some(mode));
            if self.queues.is_empty() {
                b.insert(&d.rows, META, serde_json::to_vec(&SCHEMA_VERSION)?)
            }
            for change in &changes {
                match change {
                    Put(v) => {
                        let raw = compact(v)?;
                        written += raw.len() as u64;
                        b.insert(&d.rows, v.key(), raw)
                    }
                    Change::Remove(id) => {
                        b.remove(&d.rows, number(b'd', *id));
                        for n in 0..self.event_count.get(id).copied().unwrap_or_default() {
                            b.remove(&d.rows, event_key(*id, n as u64))
                        }
                    }
                    Change::DropQueue(id) => b.remove(&d.rows, number(b'q', *id)),
                    Change::Unset(k) => b.remove(&d.rows, format!("s{k}").into_bytes()),
                    Change::Forget(k) => b.remove(&d.rows, format!("h{k}").into_bytes()),
                }
            }
            if let Err(e) = b.commit() {
                self.failed = true;
                return Err(e.into());
            }
            d.written += written;
            if d.written >= JOURNAL {
                d.written = 0;
                d.rotate();
            }
        }
        for c in changes {
            self.apply(c)
        }
        Ok(())
    }
    fn apply(&mut self, c: Change) {
        match c {
            Put(Value::Job(job)) => {
                let id = job.record.id;
                let key = (job.record.created_at, id);
                if self.jobs.get(&id).is_none_or(|old| {
                    old.deleted.is_some() != job.deleted.is_some() || old.record.created_at != key.0
                }) {
                    if let Some(old) = self.jobs.get(&id) {
                        self.ordered.remove(&(old.record.created_at, id));
                    }
                    if job.deleted.is_none() {
                        self.ordered.insert(key);
                    }
                }
                self.jobs.insert(id, *job);
            }
            Put(Value::Event(id, _, ev)) => {
                *self.event_count.entry(id).or_default() += 1;
                if self.disk.is_none() {
                    self.events.entry(id).or_default().push(ev);
                }
            }
            Put(Value::Queue(q)) => {
                self.queues.insert(q.id, q);
            }
            Put(Value::Host(p)) => {
                self.hosts.insert(p.host.clone(), p);
            }
            Put(Value::Setting(k, v)) => {
                self.settings.insert(k, v);
            }
            Change::Remove(id) => {
                if let Some(j) = self.jobs.remove(&id) {
                    self.ordered.remove(&(j.record.created_at, id));
                }
                self.events.remove(&id);
                self.event_count.remove(&id);
            }
            Change::DropQueue(q) => {
                self.queues.remove(&q);
            }
            Change::Unset(k) => {
                self.settings.remove(&k);
            }
            Change::Forget(k) => {
                self.hosts.remove(&k);
            }
        }
    }
    fn job(&self, id: i64) -> Res<Job> {
        self.jobs.get(&id).cloned().ok_or(StoreError::NotFound(id))
    }
    fn save(&mut self, j: Job) -> Res<()> {
        self.commit(vec![Put(Value::Job(Box::new(j)))])
    }
    fn event(&self, id: i64, offset: usize, kind: &str, detail: Option<&str>) -> Change {
        let n = self.event_count.get(&id).copied().unwrap_or_default() + offset;
        Put(Value::Event(
            id,
            n as u64,
            LogEntry {
                kind: kind.into(),
                detail: detail.map(str::to_owned),
                at: now_ms(),
            },
        ))
    }
    fn logged(&mut self, j: Job, kind: &str, detail: Option<&str>) -> Res<()> {
        let ev = self.event(j.record.id, 0, kind, detail);
        self.commit(vec![Put(Value::Job(Box::new(j))), ev])
    }
    fn transition(r: &mut Record, status: Status) {
        let t = now_ms();
        if status != r.status {
            if r.status == Status::Running
                && let Some(start) = r.started_at
            {
                r.active_ms = r.active_ms.saturating_add(t.saturating_sub(start).max(0));
            }
            if status == Status::Running {
                r.started_at = Some(t);
            }
            r.status = status;
        }
        r.updated_at = t;
    }
    fn max_pos(&self, q: i64) -> i64 {
        self.jobs
            .values()
            .filter(|j| j.record.queue_id == Some(q))
            .filter_map(|j| j.record.queue_pos)
            .max()
            .unwrap_or(0)
    }
    pub(super) fn schema_version(&self) -> Res<i64> {
        Ok(SCHEMA_VERSION)
    }
    pub(super) fn insert(&mut self, d: &NewDownload, status: Status) -> Res<Record> {
        self.insert_as(d, status, EACH)
    }
    /// Kayıt işletim sistemine verilir, diske inmesi beklenmez.
    pub(super) fn insert_soon(&mut self, d: &NewDownload, status: Status) -> Res<Record> {
        self.insert_as(d, status, PersistMode::Buffer)
    }
    fn insert_as(&mut self, d: &NewDownload, status: Status, mode: PersistMode) -> Res<Record> {
        if let Some(q) = d.queue_id {
            self.queue(q)?;
        }
        let id = self.jobs.last_key_value().map_or(1, |(k, _)| k + 1);
        let t = now_ms();
        let record = Record {
            id,
            url: d.url.clone(),
            dir: d.dir.clone(),
            name: d.name.clone(),
            status,
            size: None,
            downloaded: 0,
            connections: d.connections,
            expected_sha256: d.expected_sha256.clone(),
            sha256: None,
            path: None,
            error: None,
            error_code: None,
            created_at: t,
            updated_at: t,
            finished_at: None,
            settings: d.settings.clone(),
            needs_link: false,
            queue_id: d.queue_id,
            queue_pos: d.queue_id.map(|q| self.max_pos(q) + 1),
            category: d.category.clone(),
            note: d.note.clone(),
            missing: false,
            checks: vec![],
            pending_name: None,
            replaces: None,
            started_at: (status == Status::Running).then_some(t),
            active_ms: 0,
        };
        let job = Put(Value::Job(Box::new(Job {
            record: record.clone(),
            deleted: None,
        })));
        let added = self.event(id, 0, "added", Some(&d.url));
        self.commit_as(vec![job, added], mode)?;
        Ok(record)
    }
    pub(super) fn get(&self, id: i64) -> Res<Record> {
        Ok(self.job(id)?.record)
    }
    pub(super) fn list(&self) -> Res<Vec<Record>> {
        Ok(self
            .ordered
            .iter()
            .rev()
            .map(|(_, id)| self.jobs[id].record.clone())
            .collect())
    }
    pub(super) fn list_page(&self, after: Option<(i64, i64)>, limit: usize) -> Res<Vec<Record>> {
        use std::ops::Bound::*;
        Ok(self
            .ordered
            .range((Unbounded, after.map_or(Unbounded, Excluded)))
            .rev()
            .take(limit.clamp(1, 10000))
            .map(|(_, id)| self.jobs[id].record.clone())
            .collect())
    }
    fn visible(&self) -> impl DoubleEndedIterator<Item = &Record> {
        self.jobs
            .values()
            .filter(|j| j.deleted.is_none())
            .map(|j| &j.record)
    }
    pub(super) fn active(&self, limit: usize) -> Res<(Vec<Record>, usize)> {
        let mut v: Vec<_> = self
            .visible()
            .filter(|r| matches!(r.status, Status::Running | Status::Queued))
            .collect();
        v.sort_by_key(|r| {
            (
                r.status != Status::Running,
                r.queue_pos.is_none(),
                r.queue_pos,
                r.id,
            )
        });
        let n = v.len();
        Ok((
            v.into_iter().take(limit.clamp(1, 200)).cloned().collect(),
            n,
        ))
    }
    pub(super) fn settled(&self, limit: usize) -> Res<Vec<Record>> {
        let mut v: Vec<_> = self
            .visible()
            .filter(|r| matches!(r.status, Status::Paused | Status::Done | Status::Failed))
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse((r.updated_at, r.id)));
        Ok(v.into_iter().take(limit.clamp(1, 200)).cloned().collect())
    }
    pub(super) fn find_by_url(&self, url: &str) -> Res<Vec<Record>> {
        Ok(self
            .visible()
            .rev()
            .filter(|r| r.url == url)
            .cloned()
            .collect())
    }
    pub(super) fn queue_waiting(&self, q: i64) -> Res<Vec<Record>> {
        let mut v: Vec<_> = self
            .visible()
            .filter(|r| {
                r.queue_id == Some(q)
                    && !r.needs_link
                    && matches!(r.status, Status::Paused | Status::Queued)
            })
            .cloned()
            .collect();
        v.sort_by_key(|r| (r.queue_pos, r.id));
        Ok(v)
    }
    pub(super) fn queues(&self) -> Res<Vec<Queue>> {
        Ok(self.queues.values().cloned().collect())
    }
    pub(super) fn queue(&self, id: i64) -> Res<Queue> {
        self.queues.get(&id).cloned().ok_or(StoreError::NoQueue(id))
    }
    pub(super) fn create_queue(&mut self, name: &str, max_active: usize) -> Res<Queue> {
        let id = self.queues.last_key_value().map_or(3, |(k, _)| k + 1);
        let q = Queue {
            id,
            name: name.into(),
            kind: QueueKind::User,
            max_active: max_active.max(1),
            running: false,
            schedule: Schedule::default(),
            next_start: None,
            next_stop: None,
        };
        self.commit(vec![Put(Value::Queue(q.clone()))])?;
        Ok(q)
    }
    pub(super) fn update_queue(&mut self, id: i64, name: &str, max_active: usize) -> Res<()> {
        let mut q = self.queue(id)?;
        q.name = name.into();
        q.max_active = max_active.max(1);
        self.commit(vec![Put(Value::Queue(q))])
    }
    pub(super) fn set_queue_schedule(&mut self, id: i64, s: &Schedule) -> Res<()> {
        let mut q = self.queue(id)?;
        q.schedule = s.clone();
        self.commit(vec![Put(Value::Queue(q))])
    }
    pub(super) fn set_queue_running(&mut self, id: i64, running: bool) -> Res<()> {
        let mut q = self.queue(id)?;
        q.running = running;
        self.commit(vec![Put(Value::Queue(q))])
    }
    fn members(&self, q: i64) -> Vec<i64> {
        let mut rows: Vec<_> = self
            .jobs
            .values()
            .filter(|j| j.record.queue_id == Some(q))
            .map(|j| (j.record.queue_pos, j.record.id))
            .collect();
        rows.sort_unstable();
        rows.into_iter().map(|(_, id)| id).collect()
    }
    pub(super) fn delete_queue(&mut self, id: i64) -> Res<()> {
        if !self
            .queues
            .get(&id)
            .is_some_and(|q| q.kind == QueueKind::User)
        {
            return Ok(());
        }
        let mut changes = vec![Change::DropQueue(id)];
        let tail = self.max_pos(MAIN_QUEUE);
        for (i, job) in self.members(id).into_iter().enumerate() {
            let mut j = self.job(job)?;
            j.record.queue_id = Some(MAIN_QUEUE);
            j.record.queue_pos = Some(tail + i as i64 + 1);
            changes.push(Put(Value::Job(Box::new(j))));
        }
        self.commit(changes)
    }
    pub(super) fn assign_queue(&mut self, ids: &[i64], q: Option<i64>) -> Res<()> {
        if let Some(id) = q {
            self.queue(id)?;
        }
        let mut pos = q.map_or(0, |n| self.max_pos(n));
        let mut changes = vec![];
        for &id in ids {
            let mut j = self.job(id)?;
            pos += 1;
            j.record.queue_id = q;
            j.record.queue_pos = q.map(|_| pos);
            j.record.updated_at = now_ms();
            changes.push(Put(Value::Job(Box::new(j))));
        }
        self.commit(changes)
    }
    pub(super) fn reorder_queue(&mut self, q: i64, ids: &[i64]) -> Res<()> {
        self.queue(q)?;
        let mut changes = vec![];
        let mut seen = BTreeSet::new();
        for id in ids.iter().copied().chain(self.members(q)) {
            if !seen.insert(id) {
                continue;
            }
            let mut j = self.job(id)?;
            if j.record.queue_id == Some(q) {
                j.record.queue_pos = Some(changes.len() as i64 + 1);
                changes.push(Put(Value::Job(Box::new(j))));
            }
        }
        self.commit(changes)
    }
    pub(super) fn set_category(&mut self, id: i64, v: Option<&str>) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.category = v.map(str::to_owned);
        j.record.updated_at = now_ms();
        self.save(j)
    }
    pub(super) fn set_note(&mut self, id: i64, v: Option<&str>) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.note = v.map(str::to_owned);
        j.record.updated_at = now_ms();
        self.save(j)
    }
    pub(super) fn mark_deleting(&mut self, id: i64, with_file: bool) -> Res<()> {
        let mut j = self.job(id)?;
        j.deleted = Some((now_ms(), with_file));
        self.save(j)
    }
    pub(super) fn undo_deleting(&mut self, id: i64) -> Res<bool> {
        if !self.is_deleting(id)? {
            return Ok(false);
        }
        let mut j = self.job(id)?;
        j.deleted = None;
        self.save(j)?;
        Ok(true)
    }
    pub(super) fn deleting_before(&self, before: i64) -> Res<Vec<(Record, bool)>> {
        Ok(self
            .jobs
            .values()
            .filter_map(|j| {
                let (t, delete) = j.deleted?;
                (t <= before).then(|| (j.record.clone(), delete))
            })
            .collect())
    }
    pub(super) fn is_deleting(&self, id: i64) -> Res<bool> {
        Ok(self.jobs.get(&id).is_some_and(|j| j.deleted.is_some()))
    }
    pub(super) fn set_status(&mut self, id: i64, status: Status, error: Option<&str>) -> Res<()> {
        self.set_failure(id, status, error, None)
    }
    pub(super) fn set_failure(
        &mut self,
        id: i64,
        status: Status,
        error: Option<&str>,
        code: Option<Code>,
    ) -> Res<()> {
        let mut j = self.job(id)?;
        Self::transition(&mut j.record, status);
        j.record.error = error.map(str::to_owned);
        j.record.error_code = code;
        self.logged(j, status.as_str(), error)
    }
    pub(super) fn mark_needs_link(&mut self, id: i64, why: &str) -> Res<()> {
        let mut j = self.job(id)?;
        Self::transition(&mut j.record, Status::Paused);
        j.record.needs_link = true;
        j.record.error = Some(why.into());
        j.record.error_code = Some(Code::parse("link_expired"));
        self.logged(j, "needs_link", Some(why))
    }
    pub(super) fn set_url(&mut self, id: i64, url: &str) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.url = url.into();
        j.record.needs_link = false;
        j.record.updated_at = now_ms();
        self.logged(j, "link", Some(url))
    }
    pub(super) fn set_settings(
        &mut self,
        id: i64,
        settings: &DownloadSettings,
        connections: usize,
    ) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.settings = settings.clone();
        j.record.connections = connections;
        j.record.updated_at = now_ms();
        self.logged(j, "settings", None)
    }
    pub(super) fn host(&self, host: &str) -> Res<Option<HostProfile>> {
        Ok(self.hosts.get(&host.to_ascii_lowercase()).cloned())
    }
    pub(super) fn hosts(&self) -> Res<Vec<HostProfile>> {
        Ok(self.hosts.values().cloned().collect())
    }
    pub(super) fn put_host(&mut self, p: &HostProfile) -> Res<()> {
        let mut p = p.clone();
        p.host.make_ascii_lowercase();
        p.updated_at = now_ms();
        self.commit(vec![Put(Value::Host(p))])
    }
    pub(super) fn forget_host(&mut self, host: &str) -> Res<bool> {
        let key = host.to_ascii_lowercase();
        if !self.hosts.contains_key(&key) {
            return Ok(false);
        }
        self.commit(vec![Change::Forget(key)])?;
        Ok(true)
    }
    pub(super) fn update_progress(
        &mut self,
        id: i64,
        downloaded: u64,
        size: Option<u64>,
        name: Option<&str>,
    ) -> Res<()> {
        let mut j = self.job(id)?;
        let r = &mut j.record;
        r.downloaded = downloaded;
        if size.is_some() {
            r.size = size
        }
        if let Some(n) = name
            && r.name.as_deref() != Some(n)
        {
            r.name = Some(n.into());
        }
        r.updated_at = now_ms();
        self.save(j)
    }
    pub(super) fn forget_size(&mut self, id: i64) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.size = None;
        self.save(j)
    }
    pub(super) fn finish(
        &mut self,
        id: i64,
        path: &Path,
        size: u64,
        sha256: &str,
        checks: &[Check],
    ) -> Res<()> {
        self.complete(id, path, size, sha256, checks, None)
    }
    fn map_entry(&self, key: &str, entry: String, value: &impl Serialize) -> Res<Change> {
        let mut map = match self.settings.get(key) {
            Some(raw) => serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw)?,
            None => serde_json::Map::new(),
        };
        map.insert(entry, serde_json::to_value(value)?);
        Ok(Put(Value::Setting(
            key.into(),
            serde_json::to_string(&map)?,
        )))
    }
    pub(super) fn complete(
        &mut self,
        id: i64,
        path: &Path,
        size: u64,
        sha256: &str,
        checks: &[Check],
        metadata: Option<FinishMetadata>,
    ) -> Res<()> {
        let mut j = self.job(id)?;
        let r = &mut j.record;
        Self::transition(r, Status::Done);
        r.path = Some(path.into());
        r.size = Some(size);
        r.downloaded = size;
        r.sha256 = (!sha256.is_empty()).then(|| sha256.into());
        if let Some(n) = path.file_name() {
            r.name = Some(n.to_string_lossy().into_owned())
        }
        r.error = None;
        r.error_code = None;
        r.finished_at = Some(r.updated_at);
        r.checks = checks.to_owned();
        let mut changes = Vec::with_capacity(6 + checks.len());
        if let Some(meta) = metadata {
            use crate::manager::{
                SYNC_STAMPS_KEY, protocol_cache::HOST_PROTOCOLS_KEY, throttle::QUOTA_LEDGER_KEY,
            };
            if let Some(category) = meta.category
                && r.category
                    .as_deref()
                    .is_none_or(|v| v == crate::categories::GENERAL)
            {
                r.category = Some(category);
            }
            changes.push(self.map_entry(SYNC_STAMPS_KEY, id.to_string(), &meta.stamp)?);
            if let Some(mut host) = meta.host {
                host.host.make_ascii_lowercase();
                host.updated_at = r.updated_at;
                changes.push(Put(Value::Host(host)));
            }
            if let Some(protocol) = meta.protocol {
                changes.push(self.map_entry(
                    HOST_PROTOCOLS_KEY,
                    protocol.host.clone(),
                    &protocol,
                )?);
            }
            if let Some(ledger) = meta.ledger {
                let _: Vec<serde_json::Value> = serde_json::from_str(&ledger)?;
                changes.push(Put(Value::Setting(QUOTA_LEDGER_KEY.into(), ledger)));
            }
        }
        changes.push(Put(Value::Job(Box::new(j))));
        changes.push(self.event(id, 0, "done", Some(&path.to_string_lossy())));
        for (i, c) in checks.iter().enumerate() {
            let text = format!(
                "{} {}",
                c.algo.label(),
                if c.ok {
                    "sunucunun bildirdiğiyle aynı"
                } else {
                    "sunucunun bildirdiğiyle uyuşmuyor"
                }
            );
            changes.push(self.event(
                id,
                i + 1,
                if c.ok {
                    "checksum"
                } else {
                    "checksum_mismatch"
                },
                Some(&text),
            ));
        }
        self.commit(changes)
    }
    pub(super) fn set_location(
        &mut self,
        id: i64,
        dir: &Path,
        name: Option<&str>,
        path: Option<&Path>,
    ) -> Res<()> {
        let mut j = self.job(id)?;
        let r = &mut j.record;
        r.dir = dir.into();
        r.name = name.map(str::to_owned);
        r.path = path.map(Path::to_owned);
        r.pending_name = None;
        r.updated_at = now_ms();
        let target = path
            .map(Path::to_owned)
            .unwrap_or_else(|| dir.join(name.unwrap_or_default()));
        self.logged(j, "moved", Some(&target.to_string_lossy()))
    }
    pub(super) fn set_pending_name(&mut self, id: i64, name: Option<&str>) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.pending_name = name.map(str::to_owned);
        j.record.updated_at = now_ms();
        self.logged(j, "rename_pending", name)
    }
    pub(super) fn add_check(&mut self, id: i64, c: &Check) -> Res<()> {
        let mut j = self.job(id)?;
        j.record
            .checks
            .retain(|old| old.algo != c.algo || old.source != c.source);
        j.record.checks.push(c.clone());
        let text = format!(
            "{} {}",
            c.algo.label(),
            if c.ok {
                "verilen değerle aynı"
            } else {
                "verilen değerle uyuşmuyor"
            }
        );
        self.logged(
            j,
            if c.ok {
                "checksum"
            } else {
                "checksum_mismatch"
            },
            Some(&text),
        )
    }
    pub(super) fn prepare_redownload(&mut self, id: i64, old: Option<&Path>) -> Res<()> {
        let mut j = self.job(id)?;
        let r = &mut j.record;
        Self::transition(r, Status::Paused);
        r.downloaded = 0;
        r.sha256 = None;
        r.path = None;
        r.checks.clear();
        r.finished_at = None;
        r.active_ms = 0;
        r.error = None;
        r.error_code = None;
        r.needs_link = false;
        r.replaces = old.map(Path::to_owned);
        self.logged(j, "redownload", old.map(Path::to_string_lossy).as_deref())
    }
    pub(super) fn clear_replaces(&mut self, id: i64) -> Res<()> {
        let mut j = self.job(id)?;
        j.record.replaces = None;
        self.save(j)
    }
    pub(super) fn remove(&mut self, id: i64) -> Res<()> {
        self.commit(vec![Change::Remove(id)])
    }
    pub(super) fn recover(&mut self) -> Res<usize> {
        let mut changes = Vec::new();
        let detail = "Akış kapandığında sürüyordu; kaldığı yerden sürdürülebilir.";
        for j in self
            .jobs
            .values()
            .filter(|j| j.record.status == Status::Running)
        {
            let mut j = j.clone();
            Self::transition(&mut j.record, Status::Paused);
            j.record.error = Some(detail.into());
            j.record.error_code = None;
            changes.push(self.event(j.record.id, 0, "paused", Some(detail)));
            changes.push(Put(Value::Job(Box::new(j))));
        }
        let n = changes.len() / 2;
        self.commit(changes)?;
        Ok(n)
    }
    pub(super) fn log(&mut self, id: i64, kind: &str, detail: Option<&str>) -> Res<()> {
        if !self.jobs.contains_key(&id) {
            return Err(StoreError::NotFound(id));
        }
        self.commit(vec![self.event(id, 0, kind, detail)])
    }
    pub(super) fn history(&self, id: i64) -> Res<Vec<LogEntry>> {
        let mut events = self.events.get(&id).cloned().unwrap_or_default();
        if let Some(d) = &self.disk {
            for item in d.rows.prefix(number(b'e', id)) {
                let (k, v) = item.into_inner()?;
                let Value::Event(owner, n, event) = serde_json::from_slice(&v)? else {
                    return Err(io::Error::other("bad event").into());
                };
                if owner != id || event_key(id, n) != k[..] || n != events.len() as u64 {
                    return Err(io::Error::other("invalid event order").into());
                }
                events.push(event);
            }
            if events.len() != self.event_count.get(&id).copied().unwrap_or_default() {
                return Err(io::Error::other("missing history").into());
            }
        }
        events.sort_by_key(|e| e.at);
        Ok(events)
    }
    pub(super) fn setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> Res<Option<T>> {
        Ok(self
            .settings
            .get(key)
            .and_then(|s| serde_json::from_str(s).ok()))
    }
    pub(super) fn settings_with_prefix<T: serde::de::DeserializeOwned>(
        &self,
        prefix: &str,
    ) -> Res<Vec<T>> {
        Ok(self
            .settings
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .filter_map(|(_, s)| serde_json::from_str(s).ok())
            .collect())
    }
    pub(super) fn set_setting<T: Serialize>(&mut self, key: &str, value: &T) -> Res<()> {
        self.commit(vec![Put(Value::Setting(
            key.into(),
            serde_json::to_string(value)?,
        ))])
    }
    pub(super) fn remove_setting(&mut self, key: &str) -> Res<()> {
        self.commit(vec![Change::Unset(key.into())])
    }
    #[cfg(test)]
    pub(super) fn fixture_times(&mut self) {
        let changes = self
            .jobs
            .values()
            .cloned()
            .map(|mut j| {
                j.record.created_at = 1000 + j.record.id / 4;
                j.record.updated_at = j.record.id;
                Put(Value::Job(Box::new(j)))
            })
            .collect();
        self.commit(changes).unwrap()
    }
}
