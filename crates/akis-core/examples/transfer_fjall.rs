//! Offline macOS migration utility. An independent read-only exporter supplies the
//! SQLite snapshot on stdin. No SQLite driver is linked to Akış.
#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    transfer::run()
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS required");
}

#[cfg(target_os = "macos")]
mod transfer {
    use akis_core::state::{
        HostProfile, LogEntry, MAIN_QUEUE, Queue, Record, SCHEMA_VERSION, SYNC_QUEUE, Store,
    };
    use fjall::{Database, KeyspaceCreateOptions, PersistMode};
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    use std::{
        collections::{BTreeMap, BTreeSet},
        fs, io,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
        path::Path,
    };

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
    #[derive(Serialize, Deserialize)]
    struct Job {
        record: Record,
        deleted: Option<(i64, bool)>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Export {
        version: i64,
        jobs: Vec<Job>,
        queues: Vec<Queue>,
        settings: BTreeMap<String, String>,
        hosts: Vec<HostProfile>,
        events: Vec<(i64, LogEntry)>,
    }
    fn check(ok: bool, why: &'static str) -> Result<()> {
        if !ok {
            return Err(why.into());
        }
        Ok(())
    }
    fn key(kind: u8, id: i64) -> Vec<u8> {
        let mut k = vec![kind];
        k.extend(id.to_be_bytes());
        k
    }
    impl Export {
        fn wire(&self) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
            check(
                self.version == 11 && SCHEMA_VERSION == 1,
                "unsupported schema",
            )?;
            let mut entries = BTreeMap::new();
            let mut insert = |k: Vec<u8>, v: Value| -> Result<()> {
                check(
                    entries.insert(k, serde_json::to_vec(&v)?).is_none(),
                    "duplicate key",
                )
            };
            insert(b"#version".to_vec(), json!(SCHEMA_VERSION))?;
            let queues: BTreeSet<_> = self.queues.iter().map(|q| q.id).collect();
            check(
                queues.contains(&MAIN_QUEUE) && queues.contains(&SYNC_QUEUE),
                "built-in queues missing",
            )?;
            for q in &self.queues {
                insert(key(b'q', q.id), json!({"Queue":q}))?;
            }
            let mut counts = BTreeMap::new();
            for j in &self.jobs {
                let r = &j.record;
                check(
                    r.queue_id.is_none_or(|id| queues.contains(&id)),
                    "orphan job",
                )?;
                counts.insert(r.id, 0u64);
                insert(key(b'd', r.id), json!({"Job":j}))?;
            }
            for (id, event) in &self.events {
                let n = counts.get_mut(id).ok_or("orphan event")?;
                let mut k = key(b'e', *id);
                k.extend(n.to_be_bytes());
                insert(k, json!({"Event":[*id,*n,event]}))?;
                *n += 1;
            }
            for host in &self.hosts {
                insert(format!("h{}", host.host).into_bytes(), json!({"Host":host}))?;
            }
            for (k, raw) in &self.settings {
                let _: Value = serde_json::from_str(raw)?;
                insert(format!("s{k}").into_bytes(), json!({"Setting":[k,raw]}))?;
            }
            Ok(entries)
        }

        fn create(&self, dest: &Path) -> Result<()> {
            let entries = self.wire()?;
            fs::DirBuilder::new().mode(0o700).create(dest)?;
            let lock = fs::OpenOptions::new()
                .write(true)
                .mode(0o600)
                .create_new(true)
                .open(dest.join("owner.lock"))?;
            lock.try_lock()?;
            let data = dest.join("fjall-store");
            {
                let db = Database::builder(&data).open()?;
                let rows = db.keyspace("records", KeyspaceCreateOptions::default)?;
                let mut batch = db.batch().durability(Some(PersistMode::SyncAll));
                for (k, v) in &entries {
                    batch.insert(&rows, &k[..], &v[..]);
                }
                batch.commit()?;
                db.persist(PersistMode::SyncAll)?;
            }
            {
                let db = Database::builder(&data).open()?;
                let rows = db.keyspace("records", KeyspaceCreateOptions::default)?;
                check(rows.len()? == entries.len(), "key count mismatch")?;
                for (k, v) in &entries {
                    check(
                        rows.get(k)?.as_deref() == Some(v.as_slice()),
                        "reopened value mismatch",
                    )?;
                }
                db.persist(PersistMode::SyncAll)?;
            }
            for p in [&data, dest, dest.parent().ok_or("missing parent")?] {
                fs::File::open(p)?.sync_all()?;
            }
            drop(lock);
            Ok(())
        }
        fn verify(&self, dest: &Path, history_only: bool) -> Result<()> {
            check(dest.join("fjall-store").is_dir(), "missing destination")?;
            let s = Store::open(dest)?;
            check(s.schema_version()? == SCHEMA_VERSION, "wrong Fjall version")?;
            let mut history: BTreeMap<i64, Vec<LogEntry>> = BTreeMap::new();
            for (id, ev) in &self.events {
                history.entry(*id).or_default().push(ev.clone());
            }
            let mut hidden = 0;
            for j in &self.jobs {
                let id = j.record.id;
                check(s.get(id)? == j.record, "download mismatch")?;
                check(
                    s.history(id)? == history.remove(&id).unwrap_or_default(),
                    "event mismatch",
                )?;
                check(
                    s.is_deleting(id)? == j.deleted.is_some(),
                    "delete flag mismatch",
                )?;
                if j.deleted.is_some() {
                    hidden += 1;
                }
            }
            check(history.is_empty(), "unmatched events")?;
            check(
                s.list()?.len() + hidden == self.jobs.len(),
                "download count mismatch",
            )?;
            check(s.queues()? == self.queues, "queues mismatch")?;
            if !history_only {
                check(s.hosts()? == self.hosts, "host mismatch")?;
                for (k, v) in &self.settings {
                    check(
                        s.setting::<Value>(k)? == Some(serde_json::from_str(v)?),
                        "setting mismatch",
                    )?;
                }
                check(
                    s.settings_with_prefix::<Value>("")?.len() == self.settings.len(),
                    "setting count mismatch",
                )?;
            }
            println!(
                "OK {} downloads {} events {} queues {} settings {} hosts",
                self.jobs.len(),
                self.events.len(),
                self.queues.len(),
                self.settings.len(),
                self.hosts.len()
            );
            Ok(())
        }
    }
    pub fn run() -> Result<()> {
        let args: Vec<_> = std::env::args_os().collect();
        check(
            args.len() == 3,
            "usage: transfer_fjall import|verify|history DEST",
        )?;
        let profile: Export = serde_json::from_reader(io::stdin().lock())?;
        let dest = Path::new(&args[2]);
        match args[1].to_str() {
            Some("import") => {
                profile.create(dest)?;
                profile.verify(dest, false)
            }
            Some("verify") => profile.verify(dest, false),
            Some("history") => profile.verify(dest, true),
            _ => Err("invalid operation".into()),
        }
    }
}
