#![cfg(fjall)]
//! Synthetic, isolated client for the multi-process test. Do not use with real profiles.
use akis_core::{
    checksum::{Algo, Check, Source},
    state::*,
};
use std::path::Path;
const HASH: &str = "6cebd1d8403fc58c30e93939b246f3e6e58d0765a5cd50546f16c00fd805d2c3";
const SIZE: u64 = 2826319;

fn run(path: &Path, case: &str) -> Result<(), Box<dyn std::error::Error>> {
    let home = path.parent().unwrap();
    let s = Store::open(path)?;
    let add = |name: &str, status| {
        s.insert(
            &NewDownload {
                url: format!("https://example.invalid/{name}"),
                dir: home.to_owned(),
                name: Some(name.to_owned()),
                connections: 8,
                ..Default::default()
            },
            status,
        )
    };
    match case {
        "empty" => assert!(s.list()?.is_empty()),
        "seed" => {
            let r = add("başlangıç-şğü.zip", Status::Running)?;
            s.update_progress(r.id, 1536, Some(SIZE), None)?;
            let q = s.create_queue("Belge", 2)?;
            let second = add("bekle", Status::Queued)?.id;
            s.assign_queue(&[second], Some(q.id))?;
            let gone = add("siliniyor", Status::Paused)?.id;
            s.mark_deleting(gone, true)?;
            s.set_setting("lab:prefs", &vec![10, 20, 35])?;
            s.put_host(&HostProfile {
                host: "example.invalid".into(),
                ttfb_ms: Some(100),
                best_connections: Some(4),
                ..Default::default()
            })?;
            s.log(r.id, "lab", Some("üç"))?;
        }
        "exercise" => {
            assert_eq!(s.schema_version()?, SCHEMA_VERSION);
            assert_eq!(s.active(50)?.1, 2);
            assert_eq!(s.recover()?, 1);
            assert_eq!(s.recover()?, 0);
            assert_eq!(s.settled(10)?.len(), 1);
            assert_eq!(s.get(1)?.downloaded, 1536);
            assert_eq!(s.get(1)?.status, Status::Paused);
            assert!(s.is_deleting(3)?);
            assert!(s.deleting_before(i64::MAX)?[0].1);
            assert!(s.undo_deleting(3)?);
            s.mark_deleting(3, false)?;
            assert!(s.undo_deleting(3)?);
            s.remove(3)?;
            assert!(s.history(3)?.is_empty());
            assert!(matches!(s.get(3), Err(StoreError::NotFound(3))));
            assert!(matches!(s.queue(999), Err(StoreError::NoQueue(999))));
            assert_eq!(s.queues()?.len(), 3);
            let q = s.create_queue("deneme", 1)?.id;
            s.update_queue(q, "isim", 4)?;
            s.set_queue_running(q, true)?;
            s.set_queue_schedule(q, &Default::default())?;
            assert!(s.queue(q)?.running);
            s.assign_queue(&[1, 2], Some(q))?;
            s.reorder_queue(q, &[2, 1])?;
            assert_eq!(s.queue_waiting(q)?[0].id, 2);
            assert!(s.assign_queue(&[2], Some(10000)).is_err());
            assert_eq!(s.queue_waiting(q)?[0].id, 2);
            s.delete_queue(q)?;
            s.set_category(1, Some("Belge"))?;
            s.set_note(1, Some("işlem"))?;
            s.set_status(1, Status::Running, None)?;
            s.set_failure(1, Status::Failed, Some("test"), None)?;
            s.mark_needs_link(1, "expired")?;
            s.set_url(1, "https://example.invalid/new")?;
            s.set_settings(1, &Default::default(), 4)?;
            assert_eq!(s.find_by_url("https://example.invalid/new")?.len(), 1);
            assert_eq!(s.list_page(None, 1)?.len(), 1);
            assert_eq!(s.hosts()?.len(), 1);
            assert_eq!(
                s.host("example.invalid")?.unwrap().best_connections,
                Some(4)
            );
            assert!(s.forget_host("example.invalid")?);
            s.put_host(&HostProfile {
                host: "new.invalid".into(),
                ranges: Some(true),
                ..Default::default()
            })?;
            s.update_progress(1, 500, Some(600), Some("file"))?;
            s.forget_size(1)?;
            assert_eq!(s.get(1)?.size, None);
            let out = home.join("done");
            s.set_location(1, home, Some("done"), Some(&out))?;
            s.set_pending_name(1, Some("new"))?;
            s.finish(1, &out, 600, HASH, &[])?;
            s.add_check(
                1,
                &Check {
                    algo: Algo::Sha256,
                    expected: HASH.to_owned(),
                    source: Source::User,
                    ok: true,
                },
            )?;
            assert_eq!(s.get(1)?.checks.len(), 1);
            s.prepare_redownload(1, Some(&out))?;
            s.clear_replaces(1)?;
            s.log(1, "checked", None)?;
            assert_eq!(
                s.settings_with_prefix::<Vec<i32>>("lab:")?,
                vec![vec![10, 20, 35]]
            );
            assert_eq!(s.setting::<u32>("lab:prefs")?, None);
            s.remove_setting("lab:prefs")?;
            s.set_setting("lab:test", &42)?;
            let job = add("staged", Status::Running)?;
            s.update_progress(job.id, 12345, Some(SIZE), None)?;
            assert_eq!(s.list()?.len(), 3);
        }
        "verify" => {
            assert_eq!(s.setting::<u32>("lab:test")?, Some(42));
            assert_eq!(s.get(1)?.note.as_deref(), Some("işlem"));
            assert_eq!(s.history(1)?.last().unwrap().kind, "checked");
            assert_eq!(s.host("new.invalid")?.unwrap().ranges, Some(true));
            let row = s
                .find_by_url("https://example.invalid/staged")?
                .pop()
                .unwrap();
            assert_eq!(row.status, Status::Running);
            assert_eq!(row.downloaded, 12345);
            assert_eq!(s.active(50)?.0[0].id, row.id);
        }
        _ => panic!("unknown case"),
    }
    Ok(())
}

#[test]
fn store_contract_across_owner_and_client() -> Result<(), Box<dyn std::error::Error>> {
    for use_ipc in [false, true] {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("new-profile.fjall");
        let owner = if use_ipc {
            Some(Store::open(&path)?)
        } else {
            None
        };
        run(&path, "seed")?;
        run(&path, "exercise")?;
        run(&path, "verify")?;
        drop(owner);
        run(&path, "verify")?;
    }
    Ok(())
}
