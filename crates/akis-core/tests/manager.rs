//! Yönetici + depo: kayıtlar indirme boyunca ve yeniden açılışta tutarlı kalır.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::{AddRequest, Event, Manager, ManagerError, Record, Status, Store};
use akis_lab::{Faults, content, start};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::Receiver;

const MB: u64 = 1 << 20;

fn tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("akis-mgr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// `id` için sonuç (çalışmıyor durumu) gelene kadar bekler.
async fn settle(rx: &mut Receiver<Event>, id: i64) -> Record {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
                && record.status != Status::Running
            {
                return record;
            }
        }
    })
    .await
    .expect("sonuç gelmedi")
}

fn manager(dir: &std::path::Path, db: &std::path::Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::open(db).unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

#[tokio::test(flavor = "multi_thread")]
async fn completed_download_is_recorded_with_history() {
    let body = content(4 * MB);
    let lab = start(body.clone(), Faults::default()).await;
    let dir = tmp("done");
    let m = manager(&dir, &dir.join("akis.db"));
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            expected_sha256: Some(hex::encode(Sha256::digest(&body))),
            ..Default::default()
        })
        .unwrap();
    let done = settle(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(done.size, Some(4 * MB));
    assert_eq!(done.downloaded, 4 * MB);
    assert_eq!(done.name.as_deref(), Some("a.bin"));
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
    let kinds: Vec<_> = m
        .store()
        .history(rec.id)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, ["added", "done"]);
    assert!(matches!(m.resume(rec.id), Err(ManagerError::Finished)));
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_survives_restart_and_resumes_from_part_file() {
    let size = 32 * MB;
    let body = content(size);
    let sum = hex::encode(Sha256::digest(&body));
    let lab = start(
        body.clone(),
        Faults {
            rate: MB,
            ..Default::default()
        },
    )
    .await;
    let dir = tmp("restart");
    let db = dir.join("akis.db");

    let id = {
        let m = manager(&dir, &db);
        let mut rx = m.subscribe();
        let rec = m
            .add(AddRequest {
                url: lab.url("b.bin"),
                expected_sha256: Some(sum.clone()),
                ..Default::default()
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(m.pause(rec.id));
        let paused = settle(&mut rx, rec.id).await;
        assert_eq!(paused.status, Status::Paused);
        assert!(
            paused.downloaded > 0 && paused.downloaded < size,
            "{}",
            paused.downloaded
        );
        rec.id
    };
    let sent_before = lab.sent.load(Ordering::Relaxed);

    // Yeni süreç gibi: depoyu yeniden aç, kaydı sürdür.
    let m = manager(&dir, &db);
    assert_eq!(m.list().unwrap()[0].status, Status::Paused);
    let mut rx = m.subscribe();
    m.resume(id).unwrap();
    let done = settle(&mut rx, id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
    let second = lab.sent.load(Ordering::Relaxed) - sent_before;
    assert!(second < size, "ikinci tur baştan indirmemeli: {second}");
    let kinds: Vec<_> = m
        .store()
        .history(id)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, ["added", "paused", "running", "done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_leaves_running_record_paused_on_next_open() {
    let dir = tmp("crash");
    let db = dir.join("akis.db");
    {
        let s = Store::open(&db).unwrap();
        s.insert(
            &akis_core::state::NewDownload {
                url: "https://ornek.invalid/x".into(),
                dir: dir.clone(),
                connections: 8,
                ..Default::default()
            },
            Status::Running,
        )
        .unwrap();
    }
    let m = manager(&dir, &db);
    let r = &m.list().unwrap()[0];
    assert_eq!(r.status, Status::Paused);
    assert!(r.error.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_are_recorded_and_insecure_refused() {
    let dir = tmp("fail");
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    assert!(matches!(
        m.add(AddRequest {
            url: "http://ornek.invalid/x".into(),
            ..Default::default()
        }),
        Err(ManagerError::Refused(_))
    ));
    assert!(
        m.list().unwrap().is_empty(),
        "reddedilen bağlantı listeye girmemeli"
    );

    let body = content(MB);
    let lab = start(body, Faults::default()).await;
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("c.bin"),
            expected_sha256: Some("00".repeat(32)),
            ..Default::default()
        })
        .unwrap();
    let failed = settle(&mut rx, rec.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert!(failed.error.is_some());
    assert_eq!(failed.name.as_deref(), Some("c.bin"));
    m.remove(rec.id, true).unwrap();
    assert!(m.list().unwrap().is_empty());
    assert!(
        !dir.join("c.bin.akis.part").exists(),
        "yarım dosya silinmeli"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn second_process_does_not_pause_owners_downloads() {
    let dir = tmp("owner");
    let db = dir.join("akis.db");
    let first = manager(&dir, &db);
    assert!(first.is_owner());
    first
        .store()
        .insert(
            &akis_core::state::NewDownload {
                url: "https://ornek.invalid/y".into(),
                dir: dir.clone(),
                connections: 8,
                ..Default::default()
            },
            Status::Running,
        )
        .unwrap();
    // Örneğin uygulama açıkken çalışan CLI.
    let second = manager(&dir, &db);
    assert!(!second.is_owner());
    let rec = &second.list().unwrap()[0];
    assert_eq!(rec.status, Status::Running);
    assert!(matches!(
        second.remove(rec.id, true),
        Err(ManagerError::ElsewhereRunning)
    ));
    assert!(matches!(
        second.resume(rec.id),
        Err(ManagerError::ElsewhereRunning)
    ));
    drop(first);
    let third = manager(&dir, &db);
    assert!(third.is_owner(), "sahip kapanınca kilit serbest kalmalı");
}

/// P02: eski tercihlerde alan yoksa dosyalar çöpe atılırken sorulur; seçim yeniden açılışta kalır.
#[test]
fn delete_confirmation_defaults_to_files_and_persists() {
    use akis_core::{ConfirmDelete, Preferences};
    let dir = tmp("confirm");
    let db = dir.join("akis.db");
    {
        let store = Store::open(&db).unwrap();
        store
            .set_setting("preferences", &serde_json::json!({ "connections": 4 }))
            .unwrap();
    }
    let m = manager(&dir, &db);
    assert_eq!(m.preferences().confirm_delete, ConfirmDelete::Files);
    assert_eq!(m.preferences().connections, 4);
    m.set_preferences(Preferences {
        confirm_delete: ConfirmDelete::Never,
        ..m.preferences()
    })
    .unwrap();
    drop(m);
    let m = manager(&dir, &db);
    assert_eq!(m.preferences().confirm_delete, ConfirmDelete::Never);
    let _ = std::fs::remove_dir_all(&dir);
}
