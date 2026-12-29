//! Eski SQLite kayıtlarını (`akis.db`, 0.8.10 ve öncesi) Fjall'a taşır. Windows'ta ilk açılışta,
//! profilin kilidi alınmışken çalışır.
//!
//! Eski dosyanın içeriği değişmez ve silinmez: kayıtlar bir kopyasından okunur. Yeni depo ara
//! klasörde kurulur, yeniden açılıp kayıt kayıt karşılaştırılır ve ancak tutarsa yerine konur.
//! Yarıda kesilirse (çökme, elektrik, dolu disk) yerinde depo yoktur; sonraki açılış baştan taşır.
use super::*;
use std::collections::BTreeMap;

/// Ara klasör; profil klasörünün içinde.
const WORK: &str = "tasiniyor";

pub(super) struct Profile {
    pub jobs: Vec<engine::Job>,
    pub events: Vec<(DownloadId, LogEntry)>,
    pub queues: Vec<Queue>,
    pub hosts: Vec<HostProfile>,
    pub settings: BTreeMap<String, String>,
}

fn failed(e: impl std::fmt::Display) -> StoreError {
    io::Error::other(format!(
        "Eski kayıtlar (akis.db) yeni depoya taşınamadı; eski dosya duruyor: {e}"
    ))
    .into()
}

/// Aynı alanlı iki tür arasında.
fn same<T: serde::de::DeserializeOwned>(v: &impl Serialize) -> Result<T, StoreError> {
    Ok(serde_json::from_value(serde_json::to_value(v)?)?)
}

fn read(old: &Path, copy: &Path) -> Result<Profile, StoreError> {
    let e = legacy::Store::open_copy(old, copy)
        .and_then(|s| s.export())
        .map_err(failed)?;
    let queues: Vec<Queue> = same(&e.queues)?;
    let mut jobs = Vec::with_capacity(e.jobs.len());
    for (record, deleted) in &e.jobs {
        let mut record: Record = same(record)?;
        // Kuyruğu olmayan kayıt kuyruksuz kalır; depo sahipsiz bağı kabul etmez.
        if (record.queue_id).is_some_and(|q| !queues.iter().any(|k| k.id == q)) {
            record.queue_id = None;
            record.queue_pos = None;
        }
        jobs.push(engine::Job {
            record,
            deleted: *deleted,
        });
    }
    let ids: std::collections::BTreeSet<_> = jobs.iter().map(|j| j.record.id).collect();
    let mut events = Vec::with_capacity(e.events.len());
    for (id, event) in e.events.iter().filter(|(id, _)| ids.contains(id)) {
        events.push((*id, same(event)?));
    }
    Ok(Profile {
        jobs,
        events,
        queues,
        hosts: same(&e.hosts)?,
        settings: e.settings,
    })
}

/// `profile`: kilidi çağıranda olan, içinde henüz depo bulunmayan profil klasörü.
pub(super) fn run(old: &Path, profile: &Path) -> Result<(), StoreError> {
    let work = profile.join(WORK);
    match std::fs::remove_dir_all(&work) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(e)),
        _ => {}
    }
    std::fs::create_dir(&work)?;
    let data = read(old, &work.join("kopya.db"))?;
    let lock = || std::fs::File::create(work.join("kilit"));
    {
        let mut e = Engine::open(&work, lock()?)?;
        e.fill(&data)?;
    }
    if !Engine::open(&work, lock()?)?.holds(&data)? {
        return Err(failed("taşınan kayıtlar tutmadı"));
    }
    // Tek adım: ya hepsi yerindedir ya hiçbiri. Virüs tarayıcısı klasörü kısa süre tutabilir.
    let (from, to) = (work.join(engine::DATA), profile.join(engine::DATA));
    let mut tries = 0;
    while let Err(e) = std::fs::rename(&from, &to) {
        tries += 1;
        if tries == 40 {
            return Err(failed(e));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&work);
    log::info!(
        "eski kayıtlar taşındı: {} indirme, {} olay, {} ayar",
        data.jobs.len(),
        data.events.len(),
        data.settings.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(db: &Path, jobs: usize) {
        let s = legacy::Store::open(db).unwrap();
        let q = s.create_queue("Belgeler ğüş", 4).unwrap();
        for i in 0..jobs {
            let r = s
                .insert(
                    &legacy::NewDownload {
                        url: format!("https://ornek.test/{i}?a=ü"),
                        dir: db.parent().unwrap().to_path_buf(),
                        name: Some(format!("dosya şı {i}.zip")),
                        connections: 8,
                        queue_id: (i % 3 == 0).then_some(q.id),
                        note: (i % 5 == 0).then(|| "açıklama".into()),
                        ..Default::default()
                    },
                    [legacy::Status::Queued, legacy::Status::Running][i % 2],
                )
                .unwrap();
            s.update_progress(r.id, 1000 + i as u64, Some(5000), None)
                .unwrap();
            s.log(r.id, "deneme", Some("üç")).unwrap();
            if i % 7 == 0 {
                s.set_status(r.id, legacy::Status::Failed, Some("kesildi"))
                    .unwrap();
            }
        }
        s.mark_deleting(2, true).unwrap();
        s.set_setting("tercihler", &vec![1, 2, 3]).unwrap();
        s.put_host(&legacy::HostProfile {
            host: "ornek.test".into(),
            ttfb_ms: Some(120),
            best_connections: Some(6),
            ..Default::default()
        })
        .unwrap();
    }

    #[test]
    fn old_records_arrive_complete_and_the_old_file_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, dir) = (tmp.path().join("akis.db"), tmp.path().join("akis.fjall"));
        seed(&db, 60);
        std::fs::create_dir(&dir).unwrap();
        // Yarıda kesilmiş önceki deneme.
        std::fs::create_dir_all(dir.join(WORK).join(engine::DATA)).unwrap();
        run(&db, &dir).unwrap();
        assert!(!dir.join(WORK).exists());
        let before = read(&db, &tmp.path().join("k.db")).unwrap();
        assert_eq!((before.jobs.len(), before.settings.len()), (60, 1));
        assert!(before.events.len() >= 120);
        let e = Engine::open(&dir, std::fs::File::create(tmp.path().join("l")).unwrap()).unwrap();
        assert!(e.holds(&before).unwrap());
        // Bir kayıt bile farklıysa kabul edilmez.
        let mut wrong = read(&db, &tmp.path().join("k2.db")).unwrap();
        wrong.jobs[41].record.downloaded += 1;
        assert!(!e.holds(&wrong).unwrap());
        wrong.jobs[41].record.downloaded -= 1;
        wrong.events.pop();
        assert!(!e.holds(&wrong).unwrap());
        assert_eq!(legacy::Store::open(&db).unwrap().list().unwrap().len(), 59);
    }

    #[test]
    fn an_unreadable_or_newer_file_is_refused_and_leaves_no_store() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, dir) = (tmp.path().join("akis.db"), tmp.path().join("akis.fjall"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(&db, b"bu bir veritabani degil, yalniz metin").unwrap();
        assert!(run(&db, &dir).is_err());
        std::fs::remove_file(&db).unwrap();
        seed(&db, 3);
        rusqlite::Connection::open(&db)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(run(&db, &dir).is_err());
        assert!(!dir.join(engine::DATA).exists());
    }

    /// Eski şemadaki dosya önce kopyasında yükseltilir; aslının sürümü değişmez.
    #[test]
    fn a_first_version_file_is_upgraded_in_the_copy_only() {
        let tmp = tempfile::tempdir().unwrap();
        let (db, dir) = (tmp.path().join("akis.db"), tmp.path().join("akis.fjall"));
        std::fs::create_dir(&dir).unwrap();
        let c = rusqlite::Connection::open(&db).unwrap();
        legacy::first_schema(&c).unwrap();
        c.execute_batch(
            "INSERT INTO downloads (id, url, dir, status, connections, created_at, updated_at)
             VALUES (7, 'https://a/b', 'd', 'queued', 4, 11, 12);
             INSERT INTO events (download_id, at, kind) VALUES (7, 11, 'added');",
        )
        .unwrap();
        run(&db, &dir).unwrap();
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 1);
        let lock = std::fs::File::create(tmp.path().join("l")).unwrap();
        let e = Engine::open(&dir, lock).unwrap();
        let r = e.get(7).unwrap();
        assert_eq!((r.queue_id, r.created_at), (Some(MAIN_QUEUE), 11));
        assert_eq!(e.history(7).unwrap()[0].kind, "added");
    }
}
