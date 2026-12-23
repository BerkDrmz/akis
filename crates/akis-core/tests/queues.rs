//! Kuyruklar, zamanlama, yinelenen bağlantı, güvenli silme ve kategoriler (MDM E01–E06, A13,
//! B13, F01, F02; yeni özellik 4). Hepsi yerel test sunucusuna karşı.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::{
    AddRequest, AfterQueue, DuplicatePolicy, Event, MAIN_QUEUE, Manager, ManagerError, Preferences,
    Record, Repeat, Schedule, Status, Store, Trigger,
};
use akis_lab::{Faults, content, start};
use tokio::sync::broadcast::Receiver;

const MB: u64 = 1 << 20;

mod support;

fn manager(dir: &Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

/// Çöp yerine test klasörü: dosyalar `trash/` altına taşınır.
fn fake_trash(m: &Manager, dir: &Path, window: Duration) -> PathBuf {
    let bin = dir.join("trash");
    std::fs::create_dir_all(&bin).unwrap();
    let b = bin.clone();
    m.set_trash(
        Arc::new(move |p: &Path| std::fs::rename(p, b.join(p.file_name().unwrap()))),
        window,
    );
    bin
}

async fn until(rx: &mut Receiver<Event>, id: i64, want: &[Status]) -> Record {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
                && want.contains(&record.status)
            {
                return record;
            }
        }
    })
    .await
    .expect("beklenen durum gelmedi")
}

async fn done(m: &Arc<Manager>, url: String) -> Record {
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url,
            ..Default::default()
        })
        .unwrap();
    let r = until(&mut rx, rec.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r.status, Status::Done, "{:?}", r.error);
    r
}

fn queued(m: &Arc<Manager>, url: String) -> Record {
    m.add(AddRequest {
        url,
        queue: true,
        ..Default::default()
    })
    .unwrap()
}

/// Kuyruk bitene kadar olayları izler: başlama sırası ve aynı anda en çok kaç indirme sürdü.
async fn watch_queue(rx: &mut Receiver<Event>) -> (Vec<i64>, usize) {
    let mut order = Vec::new();
    let mut running = HashSet::new();
    let mut peak = 0;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match rx.recv().await {
                Ok(Event::Updated { record }) => {
                    if record.status == Status::Running {
                        if running.insert(record.id) && !order.contains(&record.id) {
                            order.push(record.id);
                        }
                    } else {
                        running.remove(&record.id);
                    }
                    peak = peak.max(running.len());
                }
                Ok(Event::QueueDone { id, .. }) if id == MAIN_QUEUE => return,
                _ => {}
            }
        }
    })
    .await
    .expect("kuyruk bitmedi");
    (order, peak)
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_runs_in_order_and_never_more_than_its_limit() {
    let lab = start(
        content(MB),
        Faults {
            rate: 2 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("queues-limit");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let q = m.queues().unwrap();
    assert_eq!(q.len(), 2, "ana kuyruk ve senkronizasyon yerleşik");
    m.update_queue(MAIN_QUEUE, "Ana", 2).unwrap();
    let ids: Vec<i64> = (0..5)
        .map(|i| queued(&m, lab.url(&format!("f{i}.bin"))).id)
        .collect();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(lab.requests().is_empty(), "başlatılmadan istek gitmemeli");

    let mut rx = m.subscribe();
    assert_eq!(m.start_queue(MAIN_QUEUE).unwrap(), 5);
    let (order, peak) = watch_queue(&mut rx).await;
    assert_eq!(order, ids, "kuyruk sırası");
    assert_eq!(peak, 2, "aynı anda en çok 2");
    assert!(m.list().unwrap().iter().all(|r| r.status == Status::Done));
    assert!(!m.queues().unwrap()[0].running, "iş bitince kuyruk durur");
}

#[tokio::test(flavor = "multi_thread")]
async fn reordered_queue_starts_in_the_new_order() {
    let lab = start(content(256 * 1024), Faults::default()).await;
    let fixture = support::fixture("queues-order");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    m.update_queue(MAIN_QUEUE, "Ana kuyruk", 1).unwrap();
    let ids: Vec<i64> = (0..4)
        .map(|i| queued(&m, lab.url(&format!("o{i}.bin"))).id)
        .collect();
    m.reorder_queue(MAIN_QUEUE, &[ids[3], ids[2]]).unwrap();
    let mut rx = m.subscribe();
    m.start_queue(MAIN_QUEUE).unwrap();
    let (order, peak) = watch_queue(&mut rx).await;
    assert_eq!(order, [ids[3], ids[2], ids[0], ids[1]]);
    assert_eq!(peak, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopped_queue_puts_its_downloads_back_and_goes_on_later() {
    // 8 bağlantı × 256 KiB/sn: her dosya ~2 sn sürer.
    let lab = start(
        content(4 * MB),
        Faults {
            rate: 256 * 1024,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("queues-stop");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    m.update_queue(MAIN_QUEUE, "Ana kuyruk", 2).unwrap();
    let ids: Vec<i64> = (0..3)
        .map(|i| queued(&m, lab.url(&format!("s{i}.bin"))).id)
        .collect();
    let mut rx = m.subscribe();
    m.start_queue(MAIN_QUEUE).unwrap();
    // İkisi de veri almaya başlayana kadar.
    let mut moving = HashSet::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while moving.len() < 2 {
            if let Ok(Event::Progress { id, downloaded, .. }) = rx.recv().await
                && downloaded > 0
            {
                moving.insert(id);
            }
        }
    })
    .await
    .expect("iki indirme başlamadı");
    assert_eq!(m.stop_queue(MAIN_QUEUE).unwrap(), 2);
    // İkisinin de "sırada"ya döndüğünü tek döngüde izle (sırayla beklemek diğerinin olayını atar).
    let mut back = HashSet::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while back != moving {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.status == Status::Queued
                && moving.contains(&record.id)
            {
                back.insert(record.id);
            }
        }
    })
    .await
    .expect("durdurulanlar sıraya dönmedi");
    assert_eq!(moving, HashSet::from([ids[0], ids[1]]));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let l = m.list().unwrap();
    assert!(l.iter().all(|r| r.status == Status::Queued), "{l:?}");
    assert!(l.iter().any(|r| r.downloaded > 0), "eldeki kısım korunur");
    let sent = lab.requests().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(lab.requests().len(), sent, "durmuş kuyruk istek göndermez");

    let mut rx = m.subscribe();
    m.start_queue(MAIN_QUEUE).unwrap();
    watch_queue(&mut rx).await;
    assert!(m.list().unwrap().iter().all(|r| r.status == Status::Done));
}

#[tokio::test(flavor = "multi_thread")]
async fn user_queue_can_be_created_moved_into_and_deleted() {
    let lab = start(content(256 * 1024), Faults::default()).await;
    let fixture = support::fixture("queues-userq");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let q = m.create_queue("  Gece  ", 1).unwrap();
    assert_eq!(q.name, "Gece");
    let a = queued(&m, lab.url("u.bin"));
    assert_eq!(a.queue_id, Some(MAIN_QUEUE));
    m.move_to_queue(&[a.id], Some(q.id)).unwrap();
    assert_eq!(m.store().get(a.id).unwrap().queue_id, Some(q.id));
    assert!(matches!(
        m.delete_queue(MAIN_QUEUE),
        Err(ManagerError::Refused(_))
    ));
    m.delete_queue(q.id).unwrap();
    assert_eq!(m.store().get(a.id).unwrap().queue_id, Some(MAIN_QUEUE));
    assert_eq!(m.queues().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicate_link_policies() {
    let lab = start(content(256 * 1024), Faults::default()).await;
    let fixture = support::fixture("queues-dup");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let bin = fake_trash(&m, &dir, Duration::from_millis(100));
    let url = lab.url("ayni.bin");
    let first = done(&m, url.clone()).await;

    // Sor (varsayılan): karar arayüze bırakılır.
    match m.add(AddRequest {
        url: url.clone(),
        ..Default::default()
    }) {
        Err(ManagerError::Duplicate(r)) => assert_eq!(r.id, first.id),
        other => panic!("Duplicate bekleniyordu: {other:?}"),
    }

    // Bitmişi aç: var olan kayıt döner, yeni istek gitmez.
    let before = lab.requests().len();
    let r = m
        .add(AddRequest {
            url: url.clone(),
            on_duplicate: Some(DuplicatePolicy::Reuse),
            ..Default::default()
        })
        .unwrap();
    assert_eq!((r.id, r.status), (first.id, Status::Done));
    assert_eq!(lab.requests().len(), before);

    // Numaralı ad: genel tercih olarak.
    m.set_preferences(Preferences {
        duplicates: DuplicatePolicy::Number,
        ..m.preferences()
    })
    .unwrap();
    let second = done(&m, url.clone()).await;
    assert_ne!(second.path, first.path);
    assert!(first.path.as_ref().unwrap().exists() && second.path.as_ref().unwrap().exists());

    // Üzerine yaz: eskiler kaldırılır, dosyaları çöpe gider, aynı adla yeniden iner.
    let mut rx = m.subscribe();
    let third = m
        .add(AddRequest {
            url: url.clone(),
            on_duplicate: Some(DuplicatePolicy::Replace),
            ..Default::default()
        })
        .unwrap();
    let third = until(&mut rx, third.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(third.path, first.path, "ilk dosyanın adıyla");
    let ids: Vec<i64> = m.list().unwrap().iter().map(|r| r.id).collect();
    assert_eq!(ids, [third.id]);
    let mut trashed: Vec<String> = std::fs::read_dir(&bin)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    trashed.sort();
    assert_eq!(trashed.len(), 2, "{trashed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_can_be_undone_then_moves_the_file_to_the_trash() {
    let lab = start(content(256 * 1024), Faults::default()).await;
    let fixture = support::fixture("queues-trash");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let bin = fake_trash(&m, &dir, Duration::from_millis(400));
    let a = done(&m, lab.url("sil.bin")).await;
    let path = a.path.clone().unwrap();

    assert_eq!(m.delete(&[a.id], true).unwrap(), 1);
    assert!(m.list().unwrap().is_empty(), "hemen listeden kalkar");
    assert!(path.exists(), "geri alma süresinde dosyaya dokunulmaz");
    let back = m.undo_delete(&[a.id]).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(m.list().unwrap().len(), 1);

    m.delete(&[a.id], true).unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(!path.exists());
    assert!(bin.join(path.file_name().unwrap()).exists(), "çöpe gitti");
    assert!(m.store().get(a.id).is_err(), "kayıt kalıcı silindi");
    assert!(m.undo_delete(&[a.id]).unwrap().is_empty(), "süre geçti");

    // Yalnızca listeden: dosya kalır.
    let b = done(&m, lab.url("kalsin.bin")).await;
    m.delete(&[b.id], false).unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(b.path.unwrap().exists());

    // Diskte olmayanlar soluk görünür ve tek eylemle temizlenir.
    let c = done(&m, lab.url("tasindi.bin")).await;
    std::fs::remove_file(c.path.as_ref().unwrap()).unwrap();
    let l = m.list().unwrap();
    assert!(l.iter().find(|r| r.id == c.id).unwrap().missing);
    assert_eq!(m.delete_missing().unwrap(), [c.id]);
}

#[tokio::test(flavor = "multi_thread")]
async fn running_download_is_stopped_and_its_partial_removed_after_delete() {
    let lab = start(
        content(8 * MB),
        Faults {
            rate: MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("queues-trash-running");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    fake_trash(&m, &dir, Duration::from_millis(300));
    let mut rx = m.subscribe();
    let a = m
        .add(AddRequest {
            url: lab.url("yarim.bin"),
            ..Default::default()
        })
        .unwrap();
    until(&mut rx, a.id, &[Status::Running]).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    m.delete(&[a.id], true).unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!m.is_active(a.id), "silinen indirme hemen durur");
    // Durdurulan görev kapanırken süre dolduysa silme bir sonraki temizlikte tamamlanır;
    // her durumda kayıt listede görünmez.
    assert!(m.list().unwrap().is_empty());
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".akis.part"))
        .collect();
    if m.store().get(a.id).is_err() {
        assert!(leftovers.is_empty(), "yarım dosya kalmamalı");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn categories_choose_the_folder() {
    let lab = start(content(64 * 1024), Faults::default()).await;
    let fixture = support::fixture("queues-cat");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let zips = dir.join("arsivler");
    let mut cats = m.categories();
    cats.iter_mut().find(|c| c.id == "compressed").unwrap().dir = Some(zips.clone());
    m.set_categories(cats).unwrap();

    let a = done(&m, lab.url("paket.zip")).await;
    assert_eq!(a.category.as_deref(), Some("compressed"));
    assert_eq!(a.path.unwrap().parent(), Some(zips.as_path()));

    let b = done(&m, lab.url("film.mkv")).await;
    assert_eq!(b.category.as_deref(), Some("video"));
    assert_eq!(b.path.unwrap().parent(), Some(dir.as_path()));

    m.set_preferences(Preferences {
        category_folders: false,
        ..m.preferences()
    })
    .unwrap();
    let c = done(&m, lab.url("baska.zip")).await;
    assert_eq!(
        c.path.unwrap().parent(),
        Some(dir.as_path()),
        "her şey genel klasöre"
    );

    // Yerleşik silinip geri getirilebilir.
    let mut cats = m.categories();
    cats.retain(|c| c.id != "video");
    m.set_categories(cats).unwrap();
    assert!(m.categories().iter().all(|c| c.id != "video"));
    assert!(
        m.restore_categories()
            .unwrap()
            .iter()
            .any(|c| c.id == "video")
    );
}

fn zoned(s: &str) -> jiff::ZonedDateTime {
    s.parse::<jiff::civil::DateTime>()
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .unwrap()
}

/// Kuyruk bitti olayını bekler.
async fn queue_done(rx: &mut Receiver<Event>, q: i64) -> (usize, AfterQueue) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::QueueDone {
                id,
                launched,
                when_done,
                ..
            }) = rx.recv().await
                && id == q
            {
                return (launched, when_done);
            }
        }
    })
    .await
    .expect("kuyruk bitmedi")
}

#[tokio::test]
async fn scheduled_start_and_stop() {
    let fixture = support::fixture("queues-sched");
    let dir = fixture.path().to_path_buf();
    let lab = start(
        content(4 * MB),
        Faults {
            rate: 512 * 1024,
            ..Default::default()
        },
    )
    .await;
    let m = manager(&dir);
    let q = m.create_queue("Gece", 2).unwrap();
    let rec = m
        .add(AddRequest {
            url: lab.url("gece.bin"),
            queue: true,
            queue_id: Some(q.id),
            ..Default::default()
        })
        .unwrap();
    let daily = |at| Trigger {
        at,
        repeat: Repeat::Daily,
    };
    let saved = m
        .set_queue_schedule(
            q.id,
            Schedule {
                start: Some(daily(3 * 60)),
                stop: Some(daily(7 * 60)),
                keep_awake: true,
                when_done: AfterQueue::Quit,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(saved.next_start.is_some() && saved.next_stop.is_some());
    assert_eq!(
        m.queue(q.id).unwrap().schedule,
        saved.schedule,
        "kaydedildi"
    );

    let mut rx = m.subscribe();
    // 03:00 bu aralıkta değil: hiçbir şey olmaz.
    m.scheduler_tick(&zoned("2026-12-07T01:00"), &zoned("2026-12-07T02:00"));
    assert!(!m.queue(q.id).unwrap().running);
    // 03:00 geçti: kuyruk başlar, indirme sürer, sistem uyanık tutulur.
    m.scheduler_tick(&zoned("2026-12-07T02:59"), &zoned("2026-12-07T03:00"));
    assert!(m.queue(q.id).unwrap().running);
    until(&mut rx, rec.id, &[Status::Running]).await;
    assert!(m.keeping_awake());
    // 07:00 geçti: durur, indirme sıraya döner, uyanık tutma biter.
    m.scheduler_tick(&zoned("2026-12-07T06:59"), &zoned("2026-12-07T07:00"));
    until(&mut rx, rec.id, &[Status::Queued]).await;
    assert!(!m.queue(q.id).unwrap().running);
    assert!(!m.keeping_awake());
    // Uyurken hem 03:00 hem 07:00 kaçırıldıysa sonra olan (durdur) geçerli.
    m.scheduler_tick(&zoned("2026-12-08T01:00"), &zoned("2026-12-08T09:00"));
    assert!(!m.queue(q.id).unwrap().running);
    // Ertesi gün yeniden başlar ve biter; bitince işi olayda gelir.
    m.scheduler_tick(&zoned("2026-12-09T02:00"), &zoned("2026-12-09T03:30"));
    let (launched, when_done) = queue_done(&mut rx, q.id).await;
    assert_eq!(launched, 1);
    assert_eq!(when_done, AfterQueue::Quit);
    assert_eq!(m.list().unwrap()[0].status, Status::Done);
    assert!(!m.keeping_awake());
}

#[tokio::test]
async fn empty_queue_reports_nothing_launched() {
    let fixture = support::fixture("queues-empty");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    m.start_queue(MAIN_QUEUE).unwrap();
    let (launched, _) = queue_done(&mut rx, MAIN_QUEUE).await;
    assert_eq!(launched, 0, "boş kuyrukta bitince işi yapılmamalı");
}

#[tokio::test]
async fn failed_file_is_retried_at_the_end_of_the_queue() {
    let fixture = support::fixture("queues-retry");
    let dir = fixture.path().to_path_buf();
    let lab = start(content(MB), Faults::default()).await;
    lab.revoke("kotu.bin");
    let m = manager(&dir);
    m.set_queue_schedule(
        MAIN_QUEUE,
        Schedule {
            retries: 2,
            ..Default::default()
        },
    )
    .unwrap();
    m.update_queue(MAIN_QUEUE, "Ana kuyruk", 1).unwrap();
    let bad = queued(&m, lab.url("kotu.bin"));
    let good = queued(&m, lab.url("iyi.bin"));
    let mut rx = m.subscribe();
    m.start_queue(MAIN_QUEUE).unwrap();
    let mut started = Vec::new();
    let mut retries = 0;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match rx.recv().await {
                Ok(Event::Updated { record }) if record.status == Status::Running => {
                    started.push(record.id)
                }
                Ok(Event::Updated { record })
                    if record.id == bad.id
                        && record.status == Status::Queued
                        && record
                            .error
                            .as_deref()
                            .is_some_and(|e| e.contains("yeniden denenecek")) =>
                {
                    retries += 1
                }
                Ok(Event::QueueDone { .. }) => break,
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(retries, 2);
    // Kötü dosya ilk denemeden sonra sona alındı; iyi dosya araya girdi.
    assert_eq!(started.first(), Some(&bad.id));
    assert_eq!(started.get(1), Some(&good.id));
    let list = m.list().unwrap();
    let get = |id| list.iter().find(|r| r.id == id).unwrap();
    assert_eq!(get(good.id).status, Status::Done);
    assert_eq!(get(bad.id).status, Status::Failed);
}

#[test]
fn bad_schedule_is_refused() {
    let fixture = support::fixture("queues-badsched");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let err = m
        .set_queue_schedule(
            MAIN_QUEUE,
            Schedule {
                retries: 99,
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(err, ManagerError::Schedule(_)), "{err}");
}
