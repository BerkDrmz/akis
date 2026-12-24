//! Resim galerisi ana listede (J01–J02): sahte gallery-dl ve yerel resim sunucusuyla.
//! İnternete çıkılmaz.
#![cfg(unix)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akis_core::download::Stage;
use akis_core::explain::Code;
use akis_core::manager::gallery::GalleryStartRequest;
use akis_core::manager::{Event, Manager, ManagerError};
use akis_core::{DownloadId, Record, Status, Store};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// `satirlar` dosyasını yazar; `kip` davranışı seçer, `arg` argümanları tutar.
const FAKE: &str = r#"#!/bin/sh
here="$(dirname "$0")"
[ "$1" = --version ] && { echo 1.32.23; exit 0; }
printf '%s\n' "$@" "---" >> "$here/arg"
kip="$(cat "$here/kip" 2>/dev/null)"
cat "$here/satirlar"
if [ "$kip" = asili ]; then sleep 60 & echo $! > "$here/cocuk"; wait; fi
if [ "$kip" = desteklenmiyor ]; then echo "[gallery-dl][error] Unsupported URL 'x'" >&2; exit 64; fi
exit 0
"#;

#[derive(Default)]
struct Site {
    /// Yol → istek başlıkları.
    asked: Mutex<Vec<(String, String)>>,
    status: Mutex<HashMap<String, u16>>,
    slow: AtomicBool,
    /// Bu kadar isteğe "çok sık istiyorsun" (429) denir.
    limited: Mutex<usize>,
    now: AtomicUsize,
    peak: AtomicUsize,
}

async fn serve(site: Arc<Site>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                break;
            };
            let site = site.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let mut b = [0u8; 2048];
                    match s.read(&mut b).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&b[..n]),
                        _ => return,
                    }
                }
                let req = String::from_utf8_lossy(&buf).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                site.asked.lock().unwrap().push((path.clone(), req));
                let status = site.status.lock().unwrap().get(&path).copied();
                let n = site.now.fetch_add(1, Ordering::SeqCst) + 1;
                site.peak.fetch_max(n, Ordering::SeqCst);
                let wait = if site.slow.load(Ordering::Relaxed) {
                    400
                } else {
                    40
                };
                tokio::time::sleep(Duration::from_millis(wait)).await;
                site.now.fetch_sub(1, Ordering::SeqCst);
                let body = format!("resim {path}");
                let limited = {
                    let mut left = site.limited.lock().unwrap();
                    let hit = *left > 0;
                    *left = left.saturating_sub(1);
                    hit
                };
                let head = match status {
                    _ if limited => "HTTP/1.1 429 Yavas\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    Some(c) => format!(
                        "HTTP/1.1 {c} Yok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    None => format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    ),
                };
                let _ = s.write_all(head.as_bytes()).await;
            });
        }
    });
    base
}

struct Env {
    tmp: tempfile::TempDir,
    m: Arc<Manager>,
    site: Arc<Site>,
    base: String,
}

impl Env {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("dl")).unwrap();
        let store = Store::open(&tmp.path().join("akis.db")).unwrap();
        let m = Manager::new(Arc::new(store), tmp.path().join("dl")).unwrap();
        m.allow_insecure_http.store(true, Ordering::Relaxed);
        let tools = m.tools_managed_dir();
        fs::create_dir_all(&tools).unwrap();
        let bin = tools.join("gallery-dl");
        fs::write(&bin, FAKE).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let site = Arc::new(Site::default());
        let base = serve(site.clone()).await;
        Self { tmp, m, site, base }
    }
    fn dl(&self) -> PathBuf {
        self.tmp.path().join("dl")
    }
    fn tool(&self, f: &str) -> PathBuf {
        self.m.tools_managed_dir().join(f)
    }
    fn lines(&self, l: &[String]) {
        fs::write(self.tool("satirlar"), l.join("\n") + "\n").unwrap();
    }
    fn album(&self, n: std::ops::RangeInclusive<usize>) -> Vec<String> {
        let mut l = vec![r#"[2,{"subcategory":"album","title":"Kış / Yaz"}]"#.to_string()];
        l.extend(n.map(|i| self.image(i)));
        l
    }
    fn image(&self, i: usize) -> String {
        format!(
            r#"[3,"{0}/r/{i}.jpg?imza={i}",{{"filename":"r{i}","extension":"jpg","_http_headers":{{"Referer":"https://galeri.test/"}}}}]"#,
            self.base
        )
    }
    fn req(&self) -> GalleryStartRequest {
        GalleryStartRequest {
            url: "https://imgur.com/a/deneme".into(),
            dir: Some(self.dl()),
            ..Default::default()
        }
    }
    async fn wait(&self, id: DownloadId, f: impl Fn(&Record) -> bool) -> Record {
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            let r = self
                .m
                .list()
                .unwrap()
                .into_iter()
                .find(|r| r.id == id)
                .unwrap();
            if f(&r) {
                return r;
            }
            assert!(Instant::now() < until, "beklenen durum gelmedi: {r:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    async fn ended(&self, id: DownloadId) -> Record {
        self.wait(id, |r| matches!(r.status, Status::Done | Status::Failed))
            .await
    }
    fn files(&self, dir: &str) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.dl().join(dir))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
    fn asked(&self) -> usize {
        self.site.asked.lock().unwrap().len()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gallery_is_one_row_and_lands_in_its_own_folder_four_at_a_time() {
    let e = Env::new().await;
    e.lines(&e.album(1..=10));
    let mut events = e.m.subscribe();
    let r = e.m.add_gallery(&e.req(), None).unwrap();
    assert_eq!(r.category.as_deref(), Some("images"));
    let r = e.ended(r.id).await;
    assert_eq!(r.status, Status::Done, "{r:?}");
    assert_eq!(e.m.list().unwrap().len(), 1);
    assert_eq!(r.name.as_deref(), Some("Kış - Yaz"));
    assert_eq!(r.path.as_deref(), Some(e.dl().join("Kış - Yaz").as_path()));
    assert!(!r.missing);
    assert_eq!(
        (r.category.as_deref(), r.sha256.as_deref()),
        (Some("images"), None)
    );
    assert_eq!(e.files("Kış - Yaz").len(), 10);
    let size: u64 = (1..=10)
        .map(|i| format!("resim /r/{i}.jpg?imza={i}").len() as u64)
        .sum();
    assert_eq!(r.size, Some(size));
    assert_eq!(e.site.peak.load(Ordering::SeqCst), 4);
    assert!(e.site.asked.lock().unwrap().iter().all(|(_, h)| {
        h.to_ascii_lowercase()
            .contains("referer: https://galeri.test/")
    }));
    let mut items = Vec::new();
    while let Ok(ev) = events.try_recv() {
        if let Event::Progress {
            detail: Some(d), ..
        } = ev
        {
            items.extend(d.items);
        }
    }
    assert_eq!(items.last(), Some(&(10, 10)));
    let args = fs::read_to_string(e.tool("arg")).unwrap();
    assert!(args.contains("--resolve-json\n") && args.contains("output.jsonl=true\n"));
    assert!(
        args.ends_with("--\nhttps://imgur.com/a/deneme\n---\n"),
        "{args}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn adding_the_same_gallery_again_fetches_only_new_pictures() {
    let e = Env::new().await;
    e.lines(&e.album(1..=3));
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    e.ended(id).await;
    // Kullanıcının sildiği resim geri gelmez; imza değişse de aynı resim sayılır.
    fs::remove_file(e.dl().join("Kış - Yaz/r2.jpg")).unwrap();
    let mut l = e.album(1..=5);
    l[1] = l[1].replace("imza=1", "imza=yeni");
    e.lines(&l);
    let r = e.m.add_gallery(&e.req(), None).unwrap();
    // Eski boyut kalırsa satır resimler inerken "%100" yazar.
    assert_eq!((r.id, r.status, r.size), (id, Status::Running, None));
    let r = e.ended(id).await;
    assert_eq!(r.status, Status::Done);
    assert!(r.size.is_some());
    assert_eq!(e.asked(), 5);
    assert_eq!(
        e.files("Kış - Yaz"),
        ["r1.jpg", "r3.jpg", "r4.jpg", "r5.jpg"]
    );
    // Klasör silinmişse hepsi yeniden iner.
    fs::remove_dir_all(e.dl().join("Kış - Yaz")).unwrap();
    e.m.redownload(id).unwrap();
    e.ended(id).await;
    assert_eq!(e.files("Kış - Yaz").len(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_keeps_pictures_and_resume_gets_the_rest() {
    let e = Env::new().await;
    e.lines(&e.album(1..=12));
    e.site.slow.store(true, Ordering::Relaxed);
    fs::write(e.tool("kip"), "asili").unwrap();
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    // Listeleme bitmeden inmeye başlar.
    let until = Instant::now() + Duration::from_secs(10);
    while !e.dl().join("Kış - Yaz/r1.jpg").exists() {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    e.m.pause(id);
    let r = e.wait(id, |r| r.status == Status::Paused).await;
    assert!(!e.m.is_active(id));
    let had = e
        .files("Kış - Yaz")
        .into_iter()
        .filter(|f| f.ends_with(".jpg"))
        .count();
    assert!((1..12).contains(&had), "{had}");
    assert_eq!(r.name.as_deref(), Some("Kış - Yaz"));
    let child = fs::read_to_string(e.tool("cocuk")).unwrap();
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", child.trim()])
        .output()
        .unwrap()
        .status
        .success();
    assert!(!alive, "gallery-dl süreci kaldı");

    // Dururken başka klasöre taşınır; inenler birlikte gider.
    let other = e.tmp.path().join("baska");
    fs::create_dir_all(&other).unwrap();
    e.m.relocate(id, Some(other.clone()), None).unwrap();
    assert!(!e.dl().join("Kış - Yaz").exists());
    fs::write(e.tool("kip"), "").unwrap();
    e.site.slow.store(false, Ordering::Relaxed);
    e.site.asked.lock().unwrap().clear();
    e.m.resume(id).unwrap();
    let r = e.ended(id).await;
    assert_eq!(r.status, Status::Done, "{r:?}");
    assert_eq!(r.path, Some(other.join("Kış - Yaz")));
    assert_eq!(fs::read_dir(other.join("Kış - Yaz")).unwrap().count(), 12);
    assert_eq!(e.asked(), 12 - had);

    // Bitmiş klasör yeniden adlandırılır.
    let r = e.m.relocate(id, None, Some("Albüm")).unwrap();
    assert_eq!(r.path, Some(other.join("Albüm")));
    assert!(other.join("Albüm/r12.jpg").is_file());
    // Sonradan gelen resim de yeni adlı klasöre iner.
    e.lines(&e.album(1..=13));
    e.site.asked.lock().unwrap().clear();
    e.m.add_gallery(&e.req(), None).unwrap();
    let r = e.ended(id).await;
    assert_eq!((r.path, e.asked()), (Some(other.join("Albüm")), 1));
    assert!(other.join("Albüm/r13.jpg").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn limit_same_names_and_non_files() {
    let e = Env::new().await;
    let mut l = vec![r#"[2,{"subcategory":"album"}]"#.to_string()];
    l.push(r#"[3,"ytdl:https://x.test/v",{}]"#.into());
    for i in 1..=6 {
        l.push(format!(r#"[3,"{}/{i}/foto.jpg",{{}}]"#, e.base));
    }
    // Aynı resim iki kez listelenebilir.
    l.insert(3, l[2].clone());
    e.lines(&l);
    fs::write(e.tool("kip"), "asili").unwrap();
    let req = GalleryStartRequest {
        max_files: Some(3),
        ..e.req()
    };
    // Sınır dolunca listeleme beklenmez, süreç kapanır.
    let id = e.m.add_gallery(&req, None).unwrap().id;
    let r = e.ended(id).await;
    assert_eq!(r.status, Status::Done, "{r:?}");
    assert_eq!(
        e.files("Imgur deneme"),
        ["foto (1).jpg", "foto (2).jpg", "foto.jpg"]
    );
    assert!(
        fs::read_to_string(e.tool("arg"))
            .unwrap()
            .contains("--range\n1-3\n")
    );
}

/// Wikimedia özgün boy resimlerde sık isteği 429 ile keser; iş beklemeli ve kendisi sürmeli.
#[tokio::test(flavor = "multi_thread")]
async fn rate_limited_site_is_given_a_rest_then_taken_one_by_one() {
    let e = Env::new().await;
    e.lines(&e.album(1..=6));
    *e.site.limited.lock().unwrap() = 4;
    let mut ev = e.m.subscribe();
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    e.wait(id, |_| *e.site.limited.lock().unwrap() == 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    e.site.peak.store(0, Ordering::SeqCst);
    let r = e.ended(id).await;
    assert_eq!(r.status, Status::Done, "{r:?}");
    assert_eq!(e.files("Kış - Yaz").len(), 6);
    assert_eq!(e.site.peak.load(Ordering::SeqCst), 1, "yavaşlamadı");
    let mut waited = false;
    while let Ok(x) = ev.try_recv() {
        if let Event::Progress {
            detail: Some(d), ..
        } = x
        {
            waited |= d.stage == Some(Stage::Waiting);
        }
    }
    assert!(waited, "beklendiği ekranda görünmüyor");
}

#[tokio::test(flavor = "multi_thread")]
async fn site_that_keeps_refusing_ends_with_a_clear_reason() {
    let e = Env::new().await;
    e.lines(&e.album(1..=3));
    *e.site.limited.lock().unwrap() = 1000;
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    let r = e
        .wait(id, |r| r.error_code == Some(Code::RateLimited))
        .await;
    assert!(e.asked() <= 9, "site boşuna zorlandı: {} {r:?}", e.asked());
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_pictures_are_reported_and_retried() {
    let e = Env::new().await;
    e.lines(&e.album(1..=4));
    let path = |i: usize| format!("/r/{i}.jpg?imza={i}");
    e.site.status.lock().unwrap().insert(path(2), 403);
    e.site.status.lock().unwrap().insert(path(3), 404);
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    let r = e.ended(id).await;
    assert_eq!(
        (r.status, r.error_code),
        (Status::Failed, Some(Code::GalleryPartial))
    );
    assert!(
        r.error
            .as_deref()
            .unwrap()
            .starts_with("4 resimden 1 tanesi alınamadı"),
        "{r:?}"
    );
    assert_eq!(e.files("Kış - Yaz"), ["r1.jpg", "r4.jpg"]);
    e.site.status.lock().unwrap().remove(&path(2));
    e.m.resume(id).unwrap();
    let r = e.ended(id).await;
    // Sitede artık olmayan resim işi başarısız yapmaz.
    assert_eq!(r.status, Status::Done, "{r:?}");
    assert_eq!(e.files("Kış - Yaz"), ["r1.jpg", "r2.jpg", "r4.jpg"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_errors_are_not_mistaken_for_success() {
    let e = Env::new().await;
    // gallery-dl bu hatada 0 ile çıkar.
    e.lines(&[r#"[-1,{"error":"AuthRequired","message":"'api-key' required"}]"#.into()]);
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    let r = e.ended(id).await;
    assert_eq!(
        (r.status, r.error_code),
        (Status::Failed, Some(Code::GalleryLogin))
    );

    e.lines(&[]);
    fs::write(e.tool("kip"), "desteklenmiyor").unwrap();
    e.m.resume(id).unwrap();
    let r = e
        .wait(id, |r| r.error_code == Some(Code::GalleryEmpty))
        .await;
    assert!(r.error.unwrap().contains("Unsupported URL 'x'"));

    // Liste yarıda kesildi: inenler durur, sonuç "tamam" sayılmaz.
    fs::write(e.tool("kip"), "").unwrap();
    let mut l = e.album(1..=2);
    l.push(r#"[-1,{"error":"HttpError","message":"'502 Bad Gateway'"}]"#.into());
    e.lines(&l);
    e.m.resume(id).unwrap();
    let r = e
        .wait(id, |r| r.error_code == Some(Code::GalleryFailed))
        .await;
    assert_eq!(r.status, Status::Failed);
    assert_eq!(e.files("Kış - Yaz").len(), 2);
    assert!(fs::read_dir(e.dl()).unwrap().count() == 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_keeps_the_folder_unless_files_are_wanted_gone() {
    let e = Env::new().await;
    let bin = e.tmp.path().join("cop");
    fs::create_dir_all(&bin).unwrap();
    let to = bin.clone();
    e.m.set_trash(
        Arc::new(move |p| fs::rename(p, to.join(p.file_name().unwrap()))),
        Duration::from_millis(10),
    );
    e.lines(&e.album(1..=2));
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    e.ended(id).await;
    let gone = |id| {
        let m = e.m.clone();
        async move {
            let until = Instant::now() + Duration::from_secs(5);
            while m.store().get(id).is_ok() {
                assert!(Instant::now() < until);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    e.m.delete(&[id], false).unwrap();
    gone(id).await;
    assert_eq!(e.files("Kış - Yaz").len(), 2);

    // Listeden silinen galeri yeniden eklenince aynı klasörden sürer.
    e.lines(&e.album(1..=3));
    e.site.asked.lock().unwrap().clear();
    let id = e.m.add_gallery(&e.req(), None).unwrap().id;
    e.ended(id).await;
    assert_eq!((e.asked(), e.files("Kış - Yaz").len()), (1, 3));
    e.m.delete(&[id], true).unwrap();
    gone(id).await;
    assert!(!e.dl().join("Kış - Yaz").exists() && bin.join("Kış - Yaz").is_dir());
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_an_unstarted_gallery_never_takes_a_folder_with_the_same_name() {
    let e = Env::new().await;
    let bin = e.tmp.path().join("cop");
    fs::create_dir_all(&bin).unwrap();
    let to = bin.clone();
    e.m.set_trash(
        Arc::new(move |p| fs::rename(p, to.join(p.file_name().unwrap()))),
        Duration::from_millis(10),
    );
    fs::create_dir_all(e.dl().join("Aile")).unwrap();
    fs::write(e.dl().join("Aile/ozel.jpg"), "x").unwrap();
    let req = GalleryStartRequest {
        title: Some("Aile".into()),
        ..e.req()
    };
    let r = e.m.add_gallery(&req, Some(1)).unwrap();
    assert_eq!(
        (r.status, r.name.as_deref()),
        (Status::Queued, Some("Aile"))
    );
    e.m.delete(&[r.id], true).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while e.m.store().get(r.id).is_ok() {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(e.dl().join("Aile/ozel.jpg").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_tool_and_bad_address_are_refused_up_front() {
    let e = Env::new().await;
    let bad = GalleryStartRequest {
        url: "dosya".into(),
        ..e.req()
    };
    assert!(matches!(
        e.m.add_gallery(&bad, None),
        Err(ManagerError::Refused(_))
    ));
    let out =
        e.m.download_gallery(&e.req(), Arc::new(AtomicBool::new(false)), &|_| {})
            .await;
    assert!(out.is_err(), "boş liste başarı sayılmamalı");
}
