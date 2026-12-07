//! İndirilirken önizleme (MDM B07): sıralı indirme, kesintisiz başın kopyası, sürerken kipi
//! değiştirme. Yerel test sunucusuyla.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::manager::MIN_PREVIEW;
use akis_core::{AddRequest, DownloadSettings, Event, Manager, Record, Status, Store};
use akis_lab::{Faults, content, start};
use tokio::sync::broadcast::Receiver;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-preview-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn manager(dir: &Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m.set_preview_dir(dir.join("onizleme"));
    m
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

async fn progress_at_least(rx: &mut Receiver<Event>, id: i64, bytes: u64) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(Event::Progress {
                id: i, downloaded, ..
            }) = rx.recv().await
                && i == id
                && downloaded >= bytes
            {
                return;
            }
        }
    })
    .await
    .expect("ilerleme gelmedi")
}

#[tokio::test(flavor = "multi_thread")]
async fn sequential_download_grows_a_playable_prefix() {
    let size = 12_000_000;
    let body = content(size);
    let lab = start(
        body.clone(),
        Faults {
            rate: 400_000,
            ..Default::default()
        },
    )
    .await;
    let dir = tmp("seq");
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("film.mkv"),
            connections: Some(4),
            settings: DownloadSettings {
                sequential: true,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert!(rec.settings.sequential);
    // Devam bilgisi iki saniyede bir yazılır.
    progress_at_least(&mut rx, rec.id, 3_000_000).await;
    tokio::time::sleep(Duration::from_millis(2300)).await;
    let p = m.preview(rec.id).unwrap();
    assert!(!p.complete);
    assert!(p.bytes >= MIN_PREVIEW, "{}", p.bytes);
    assert!(p.path.starts_with(dir.join("onizleme")));
    assert!(p.path.to_string_lossy().ends_with(".mkv"));
    let copy = std::fs::read(&p.path).unwrap();
    assert_eq!(copy.len() as u64, p.bytes);
    assert_eq!(copy, body[..p.bytes as usize]);

    let r = until(&mut rx, rec.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r.status, Status::Done, "{:?}", r.error);
    assert_eq!(std::fs::read(dir.join("film.mkv")).unwrap(), body);
    let p = m.preview(rec.id).unwrap();
    assert!(p.complete && p.path == dir.join("film.mkv"));
    m.clear_previews();
    assert!(!dir.join("onizleme").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_to_sequential_while_running_relaunches() {
    let size = 6_000_000;
    let body = content(size);
    let lab = start(
        body.clone(),
        Faults {
            rate: 300_000,
            ..Default::default()
        },
    )
    .await;
    let dir = tmp("switch");
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("dizi.mp4"),
            connections: Some(4),
            ..Default::default()
        })
        .unwrap();
    progress_at_least(&mut rx, rec.id, 500_000).await;
    let r = m.set_sequential(rec.id, true).unwrap();
    assert!(r.settings.sequential);
    // Durur ve kendiliğinden yeniden başlar.
    until(&mut rx, rec.id, &[Status::Paused]).await;
    until(&mut rx, rec.id, &[Status::Running]).await;
    let r = until(&mut rx, rec.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r.status, Status::Done, "{:?}", r.error);
    assert!(r.settings.sequential);
    assert_eq!(std::fs::read(dir.join("dizi.mp4")).unwrap(), body);
    // Bitmiş indirmede kip değişmez.
    assert!(m.set_sequential(rec.id, false).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_needs_some_data_first() {
    let lab = start(content(100_000), Faults::default()).await;
    let dir = tmp("early");
    let m = manager(&dir);
    let q = m
        .add(AddRequest {
            url: lab.url("bekleyen.mp3"),
            queue: true,
            ..Default::default()
        })
        .unwrap();
    let e = m.preview(q.id).unwrap_err();
    assert!(e.to_string().contains("yeterince"), "{e}");
    // Ayar kalıcı ve kuyruktakinde de değişir.
    assert!(m.set_sequential(q.id, true).unwrap().settings.sequential);
    assert!(m.store().get(q.id).unwrap().settings.sequential);
}
