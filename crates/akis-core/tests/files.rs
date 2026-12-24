//! Sağ tık ve özellikler motoru: taşıma, yeniden adlandırma (ertelenmiş dahil), güvenli yeniden
//! indirme, sunucu özetleri ve yapıştırılan özet (MDM B09, B10, B11, B14). Yerel test sunucusuyla.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::checksum::{Algo, Source};
use akis_core::links::base64_encode;
use akis_core::{AddRequest, Event, Manager, Record, Status, Store};
use akis_lab::{Faults, content, start};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::Receiver;

mod support;

fn manager(dir: &Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

/// Çöp yerine test klasörü.
fn fake_trash(m: &Manager, dir: &Path) -> PathBuf {
    let bin = dir.join("trash");
    std::fs::create_dir_all(&bin).unwrap();
    let b = bin.clone();
    m.set_trash(
        Arc::new(move |p: &Path| std::fs::rename(p, b.join(p.file_name().unwrap()))),
        Duration::from_millis(10),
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

/// İlk ilerleme bildirimi gelene kadar bekler.
async fn some_progress(rx: &mut Receiver<Event>, id: i64) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(Event::Progress {
                id: i, downloaded, ..
            }) = rx.recv().await
                && i == id
                && downloaded > 0
            {
                return;
            }
        }
    })
    .await
    .expect("ilerleme gelmedi")
}

async fn finished(m: &Arc<Manager>, url: String) -> Record {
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

#[tokio::test(flavor = "multi_thread")]
async fn done_file_moves_and_renames_without_overwriting() {
    let lab = start(content(50_000), Faults::default()).await;
    let fixture = support::fixture("files-move");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let r = finished(&m, lab.url("rapor.bin")).await;
    let other = dir.join("arsiv/2026");

    let r = m
        .relocate(r.id, Some(other.clone()), Some("Yıllık.bin"))
        .unwrap();
    let p = other.join("Yıllık.bin");
    assert_eq!(r.path.as_deref(), Some(p.as_path()));
    assert_eq!(r.name.as_deref(), Some("Yıllık.bin"));
    assert_eq!(r.dir, other);
    assert!(p.is_file() && !dir.join("rapor.bin").exists());
    assert_eq!(std::fs::read(&p).unwrap(), content(50_000));

    // Hedefte aynı adda dosya varsa üzerine yazılmaz.
    std::fs::write(other.join("dolu.bin"), b"x").unwrap();
    let e = m.relocate(r.id, None, Some("dolu.bin")).unwrap_err();
    assert!(e.to_string().contains("aynı adda"), "{e}");
    assert_eq!(std::fs::read(other.join("dolu.bin")).unwrap(), b"x");
    // Geçersiz ad yol parçası taşımaz.
    let r = m.relocate(r.id, None, Some("../../kacak.bin")).unwrap();
    assert_eq!(r.path.as_deref(), Some(other.join("kacak.bin").as_path()));

    // Diskte olmayan dosya taşınamaz.
    std::fs::remove_file(other.join("kacak.bin")).unwrap();
    assert!(m.relocate(r.id, Some(dir.clone()), None).is_err());

    let log: Vec<String> = m
        .history(r.id)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(log.iter().filter(|k| *k == "moved").count() >= 2, "{log:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn paused_partial_moves_and_resumes_intact() {
    let size = 1_500_000;
    let lab = start(
        content(size),
        Faults {
            rate: 150_000,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("files-partial");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("veri.bin"),
            connections: Some(2),
            ..Default::default()
        })
        .unwrap();
    some_progress(&mut rx, rec.id).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    m.pause(rec.id);
    let paused = until(&mut rx, rec.id, &[Status::Paused]).await;
    assert!(paused.downloaded > 0);
    assert!(dir.join("veri.bin.akis.part").exists());

    let other = dir.join("baska");
    let r = m
        .relocate(rec.id, Some(other.clone()), Some("yeni ad.bin"))
        .unwrap();
    assert_eq!(r.name.as_deref(), Some("yeni ad.bin"));
    assert!(!dir.join("veri.bin.akis.part").exists());
    assert!(other.join("yeni ad.bin.akis.part").exists());
    assert!(other.join("yeni ad.bin.akis.part.json").exists());

    let sent_before = lab.sent.load(Ordering::Relaxed);
    m.resume(rec.id).unwrap();
    let r = until(&mut rx, rec.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r.status, Status::Done, "{:?}", r.error);
    assert_eq!(r.path.as_deref(), Some(other.join("yeni ad.bin").as_path()));
    assert_eq!(
        std::fs::read(other.join("yeni ad.bin")).unwrap(),
        content(size)
    );
    // Kaldığı yerden sürdü: baştan indirmedi.
    let resent = lab.sent.load(Ordering::Relaxed) - sent_before;
    assert!(resent < size, "yeniden gönderilen {resent}");
}

#[tokio::test(flavor = "multi_thread")]
async fn name_given_while_running_is_applied_at_the_end() {
    let size = 800_000;
    let lab = start(
        content(size),
        Faults {
            rate: 200_000,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("files-pending");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    std::fs::write(dir.join("hedef.bin"), b"var olan").unwrap();
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("akan.bin"),
            connections: Some(1),
            ..Default::default()
        })
        .unwrap();
    some_progress(&mut rx, rec.id).await;

    // Sürerken klasör değişmez; ad bekletilir.
    assert!(m.relocate(rec.id, Some(dir.join("x")), None).is_err());
    let r = m.relocate(rec.id, None, Some("hedef.bin")).unwrap();
    assert_eq!(r.pending_name.as_deref(), Some("hedef.bin"));

    let r = until(&mut rx, rec.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r.status, Status::Done, "{:?}", r.error);
    // Aynı adda dosya vardı: numaralı ad, var olana dokunulmaz.
    assert_eq!(r.path.as_deref(), Some(dir.join("hedef (1).bin").as_path()));
    assert_eq!(r.name.as_deref(), Some("hedef (1).bin"));
    assert!(r.pending_name.is_none());
    assert_eq!(std::fs::read(dir.join("hedef.bin")).unwrap(), b"var olan");
    assert_eq!(
        std::fs::read(dir.join("hedef (1).bin")).unwrap(),
        content(size)
    );
    assert!(!dir.join("akan.bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn redownload_replaces_old_file_only_after_success() {
    let size = 600_000;
    let lab = start(
        content(size),
        Faults {
            rate: 400_000,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("files-redl");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let bin = fake_trash(&m, &dir);
    let r = finished(&m, lab.url("kurulum.dmg")).await;
    let path = r.path.clone().unwrap();
    std::fs::write(&path, b"bozuk eski kopya").unwrap();

    let mut rx = m.subscribe();
    let r2 = m.redownload(r.id).unwrap();
    assert_eq!(r2.status, Status::Running);
    assert_eq!(r2.replaces.as_deref(), Some(path.as_path()));
    some_progress(&mut rx, r.id).await;
    // Yenisi inerken eskisi yerinde.
    assert_eq!(std::fs::read(&path).unwrap(), b"bozuk eski kopya");

    let r3 = until(&mut rx, r.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r3.status, Status::Done, "{:?}", r3.error);
    assert_eq!(r3.path.as_deref(), Some(path.as_path()));
    assert!(r3.replaces.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), content(size));
    assert_eq!(
        std::fs::read(bin.join("kurulum.dmg")).unwrap(),
        b"bozuk eski kopya"
    );
    assert!(!dir.join("kurulum (1).dmg").exists());

    // Yeni indirme başarısız olursa eski dosyaya dokunulmaz.
    lab.revoke("kurulum.dmg");
    let r4 = m.redownload(r.id).unwrap();
    let r4 = until(&mut rx, r4.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r4.status, Status::Failed);
    assert_eq!(std::fs::read(&path).unwrap(), content(size));
}

#[tokio::test(flavor = "multi_thread")]
async fn server_digests_are_checked_and_mismatch_warns() {
    let body = content(70_000);
    let sha = base64_encode(&Sha256::digest(&body));
    let lab = start(
        body.clone(),
        Faults {
            extra_headers: vec![
                ("Repr-Digest".into(), format!("sha-256=:{sha}:")),
                // Yanlış MD5: indirme düşmez, uyarı olarak kaydedilir.
                (
                    "Digest".into(),
                    format!("MD5={}", base64_encode(&[0u8; 16])),
                ),
            ],
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("files-digest");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let r = finished(&m, lab.url("ozetli.iso")).await;
    assert_eq!(r.checks.len(), 2, "{:?}", r.checks);
    let sha256 = r.checks.iter().find(|c| c.algo == Algo::Sha256).unwrap();
    assert!(sha256.ok && sha256.source == Source::Server);
    let md5 = r.checks.iter().find(|c| c.algo == Algo::Md5).unwrap();
    assert!(!md5.ok);
    assert!(r.path.as_deref().unwrap().is_file());
    let log = m.history(r.id).unwrap();
    assert!(
        log.iter()
            .any(|e| e.kind == "checksum_mismatch" && e.detail.as_deref().unwrap().contains("MD5"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pasted_checksum_is_verified() {
    let body = content(40_000);
    let lab = start(body.clone(), Faults::default()).await;
    let fixture = support::fixture("files-paste");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let r = finished(&m, lab.url("belge.pdf")).await;

    let all = m.checksums(r.id, &Algo::ALL, None).unwrap();
    assert_eq!(all.len(), 5);
    assert_eq!(all[2], (Algo::Sha256, r.sha256.clone().unwrap()));
    let md5 = all[0].1.clone();

    let c = m.verify(r.id, &md5.to_uppercase(), None).unwrap();
    assert!(c.ok && c.algo == Algo::Md5 && c.source == Source::User);
    let c = m.verify(r.id, &"0".repeat(64), None).unwrap();
    assert!(!c.ok && c.algo == Algo::Sha256);
    assert!(m.verify(r.id, "bu bir özet değil", None).is_err());
    let rec = m.store().get(r.id).unwrap();
    assert_eq!(rec.checks.len(), 2);

    // Yarım indirmede özet hesaplanmaz.
    let q = m
        .add(AddRequest {
            url: lab.url("sonra.bin"),
            queue: true,
            ..Default::default()
        })
        .unwrap();
    assert!(m.checksums(q.id, &[Algo::Md5], None).is_err());
}

/// Google görselleri gibi: adres `images` ile bitiyor, dosyanın türünü yalnızca sunucu söylüyor.
#[tokio::test(flavor = "multi_thread")]
async fn extensionless_link_gets_extension_from_server_type() {
    let faults = Faults {
        content_type: Some("image/jpeg".into()),
        ..Default::default()
    };
    let lab = start(content(30_000), faults).await;
    let fixture = support::fixture("files-type-ext");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let a = finished(&m, lab.url("images?q=1")).await;
    let b = finished(&m, lab.url("images?q=2")).await;
    assert_eq!(a.name.as_deref(), Some("images.jpg"));
    // Uzantı belli olunca Genel'den Resimler'e geçer.
    assert_eq!(a.category.as_deref(), Some("images"));
    assert_eq!(b.name.as_deref(), Some("images (1).jpg"));
    assert!(dir.join("images.jpg").is_file() && dir.join("images (1).jpg").is_file());

    // Kullanıcının verdiği ad olduğu gibi kalır.
    let mut rx = m.subscribe();
    let c = m
        .add(AddRequest {
            url: lab.url("images?q=3"),
            name: Some("kapak".into()),
            ..Default::default()
        })
        .unwrap();
    let c = until(&mut rx, c.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(c.name.as_deref(), Some("kapak"));

    // Eskiden uzantısız inmiş dosya yeniden indirilince düzelir.
    let old = dir.join("images (12)");
    std::fs::rename(b.path.as_deref().unwrap(), &old).unwrap();
    m.store()
        .set_location(b.id, &dir, Some("images (12)"), Some(&old))
        .unwrap();
    fake_trash(&m, &dir);
    m.redownload(b.id).unwrap();
    let b = until(&mut rx, b.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(b.name.as_deref(), Some("images (12).jpg"));
    assert!(dir.join("images (12).jpg").is_file() && !old.exists());
}

/// Uzantısız adla yarım kalmış indirme aynı dosyadan sürer, baştan başlamaz.
#[tokio::test(flavor = "multi_thread")]
async fn half_done_extensionless_download_keeps_its_name() {
    let faults = Faults {
        content_type: Some("image/jpeg".into()),
        ..Default::default()
    };
    let lab = start(content(30_000), faults).await;
    let fixture = support::fixture("files-type-ext-half");
    let dir = fixture.path().to_path_buf();
    std::fs::write(dir.join("images.akis.part"), b"").unwrap();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let r = m
        .add(AddRequest {
            url: lab.url("images"),
            name: Some("images".into()),
            ..Default::default()
        })
        .unwrap();
    let r = until(&mut rx, r.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(r.name.as_deref(), Some("images"));
}
