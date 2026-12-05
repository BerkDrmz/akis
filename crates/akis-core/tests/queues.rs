//! Kuyruklar, yinelenen bağlantı, güvenli silme ve kategoriler (MDM E01, E02, E06, A13, B13,
//! F01, F02; yeni özellik 4). Hepsi yerel test sunucusuna karşı.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::{
    AddRequest, DuplicatePolicy, Event, MAIN_QUEUE, Manager, ManagerError, Preferences, Record,
    Status, Store,
};
use akis_lab::{Faults, content, start};
use tokio::sync::broadcast::Receiver;

const MB: u64 = 1 << 20;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-queue-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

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
    let dir = tmp("limit");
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
    let dir = tmp("order");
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
    let dir = tmp("stop");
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
    let dir = tmp("userq");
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
    let dir = tmp("dup");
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
    let dir = tmp("trash");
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
    let dir = tmp("trash-running");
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
    let dir = tmp("cat");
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
