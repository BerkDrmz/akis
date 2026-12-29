use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akis_core::{AddRequest, DownloadSettings, Manager, Preferences, SYNC_QUEUE, Status, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn fresh_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-m2-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn remember_category_folder_updates_category_and_reuses_it() {
    let root = fresh_dir("f02");
    let db = root.join("akis.db");
    let default_dir = root.join("default");
    let custom_video = root.join("movies");
    std::fs::create_dir_all(&default_dir).unwrap();
    std::fs::create_dir_all(&custom_video).unwrap();

    let store = Arc::new(Store::open(&db).unwrap());
    let mgr = Manager::new(store, default_dir.clone()).unwrap();

    // Varsayılan kapalı: özel klasör seçmek kategoriyi değiştirmez.
    mgr.add(AddRequest {
        url: "https://example.invalid/a.mp4".into(),
        dir: Some(custom_video.clone()),
        queue: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        mgr.categories()
            .into_iter()
            .find(|c| c.id == "video")
            .unwrap()
            .dir,
        None
    );

    // F02 açılınca seçilen klasör kategorinin yeni klasörü olur.
    mgr.set_preferences(Preferences {
        category_folders: true,
        remember_category_folder: true,
        ..mgr.preferences()
    })
    .unwrap();
    mgr.add(AddRequest {
        url: "https://example.invalid/b.mp4".into(),
        dir: Some(custom_video.clone()),
        queue: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        mgr.categories()
            .into_iter()
            .find(|c| c.id == "video")
            .unwrap()
            .dir
            .as_ref(),
        Some(&custom_video)
    );

    // Sonraki video indirmesi klasör verilmeden doğrudan yeni kategori klasörüne gider.
    let next = mgr
        .add(AddRequest {
            url: "https://example.invalid/c.mp4".into(),
            queue: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(next.dir, custom_video);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn private_download_uses_cookie_in_memory_without_persisting_to_db() {
    let root = fresh_dir("b16");
    let db = root.join("akis.db");
    let dl = root.join("dl");
    std::fs::create_dir_all(&dl).unwrap();

    // Yalnızca doğru Cookie başlığı geldiğinde 200 dönen küçük HTTP sunucusu.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let payload = b"gizli-pencere-icerigi";
    let srv = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let has_cookie = req.lines().any(|l| {
                    l.to_ascii_lowercase().contains("cookie:") && l.contains("secret-tok-987")
                });
                let resp = if has_cookie {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    )
                } else {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = sock.write_all(resp.as_bytes()).await;
                if has_cookie {
                    let _ = sock.write_all(payload).await;
                }
            });
        }
    });

    let store = Arc::new(Store::open(&db).unwrap());
    let mgr = Manager::new(store, dl.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);

    let rec = mgr
        .add(AddRequest {
            url: format!("http://{addr}/dosya.bin"),
            connections: Some(1),
            settings: DownloadSettings {
                private: true,
                headers: vec![
                    ("Cookie".into(), "sid=secret-tok-987".into()),
                    ("X-Custom".into(), "kept-value".into()),
                ],
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();

    // Hemen dönen kayıtta bile çerez yok ama özel işaret ve normal başlık duruyor.
    assert!(rec.settings.private);
    assert!(
        !rec.settings
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("cookie"))
    );
    assert!(
        rec.settings
            .headers
            .iter()
            .any(|(k, v)| k == "X-Custom" && v == "kept-value")
    );

    mgr.wait_idle(Duration::from_secs(5)).await;
    srv.abort();

    // İndirme bellekteki çerezle başarıyla bitmiş ve listede kalmış olmalı.
    let done = mgr
        .list()
        .unwrap()
        .into_iter()
        .find(|r| r.id == rec.id)
        .unwrap();
    assert_eq!(done.status, Status::Done);
    assert!(done.settings.private);
    assert_eq!(std::fs::read(done.path.as_ref().unwrap()).unwrap(), payload);

    // Veritabanını kapatıp ham disk baytlarında çerez izinin hiç olmadığını doğrula.
    drop(mgr);
    // SQLite tek dosya, Fjall ise günlük ve veri dosyaları içeren bir klasördür.
    fn check_files(path: &std::path::Path) -> usize {
        if path.is_dir() {
            return std::fs::read_dir(path)
                .unwrap()
                .map(|entry| check_files(&entry.unwrap().path()))
                .sum();
        }
        let raw = std::fs::read(path).unwrap();
        let needle = b"secret-tok-987";
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle),
            "gizli pencere çerezi kalıcı depoya yazılmış!"
        );
        raw.len()
    }
    assert!(check_files(&db) > 0);
    let reopened = Store::open(&db).unwrap();
    let persisted = reopened.get(rec.id).unwrap();
    assert_eq!(persisted.status, Status::Done);
    assert!(persisted.settings.private);
    assert!(
        !persisted
            .settings
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("cookie") || v.contains("secret-tok-987"))
    );
    drop(reopened);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn sync_queue_rechecks_server_and_redownloads_only_when_changed() {
    let root = fresh_dir("e01");
    let db = root.join("akis.db");
    let dl = root.join("dl");
    std::fs::create_dir_all(&dl).unwrap();

    let version = Arc::new(AtomicUsize::new(1));
    let get_hits = Arc::new(AtomicUsize::new(0));
    let head_hits = Arc::new(AtomicUsize::new(0));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let v_srv = version.clone();
    let g_srv = get_hits.clone();
    let h_srv = head_hits.clone();
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let v_srv = v_srv.clone();
            let g_srv = g_srv.clone();
            let h_srv = h_srv.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first = req.lines().next().unwrap_or("");
                let cur = v_srv.load(Ordering::SeqCst);
                let (etag, body): (&str, &[u8]) = if cur == 1 {
                    ("\"v1\"", b"surum-bir")
                } else {
                    ("\"v2\"", b"surum-iki-guncellendi")
                };
                if first.starts_with("HEAD ") {
                    h_srv.fetch_add(1, Ordering::SeqCst);
                    let inm = req
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("if-none-match:"))
                        .and_then(|l| l.split_once(':'))
                        .map(|(_, v)| v.trim());
                    if inm == Some(etag) {
                        let _ = sock
                            .write_all(b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n")
                            .await;
                    } else {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                    return;
                }
                g_srv.fetch_add(1, Ordering::SeqCst);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(body).await;
            });
        }
    });

    let store = Arc::new(Store::open(&db).unwrap());
    let mgr = Manager::new(store, dl.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);
    // Testte gerçek sistem çöpüne dokunma: yerel silme kullan.
    mgr.set_trash(Arc::new(|p| std::fs::remove_file(p)), Duration::ZERO);

    // 1. tur: Senkronizasyon kuyruğuna ekle ve çalıştır.
    let rec = mgr
        .add(AddRequest {
            url: format!("http://{addr}/feed.txt"),
            connections: Some(1),
            queue: true,
            queue_id: Some(SYNC_QUEUE),
            ..Default::default()
        })
        .unwrap();
    mgr.start_queue(SYNC_QUEUE).unwrap();
    mgr.wait_idle(Duration::from_secs(5)).await;

    let r1 = mgr
        .list()
        .unwrap()
        .into_iter()
        .find(|r| r.id == rec.id)
        .unwrap();
    assert_eq!(r1.status, Status::Done);
    assert_eq!(r1.queue_id, Some(SYNC_QUEUE));
    let file_path = r1.path.clone().unwrap();
    assert_eq!(std::fs::read(&file_path).unwrap(), b"surum-bir");
    let gets_after_first = get_hits.load(Ordering::SeqCst);

    // 2. tur: Sunucu değişmedi -> HEAD 304 dönmeli, yeniden GET yapılmamalı.
    mgr.start_queue(SYNC_QUEUE).unwrap();
    mgr.wait_idle(Duration::from_secs(5)).await;
    assert!(head_hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(get_hits.load(Ordering::SeqCst), gets_after_first);
    assert_eq!(std::fs::read(&file_path).unwrap(), b"surum-bir");

    // 3. tur: Sunucuda yeni sürüm -> HEAD değişimi yakalayıp yeniden indirmeli.
    version.store(2, Ordering::SeqCst);
    mgr.start_queue(SYNC_QUEUE).unwrap();
    mgr.wait_idle(Duration::from_secs(5)).await;
    let r3 = mgr
        .list()
        .unwrap()
        .into_iter()
        .find(|r| r.id == rec.id)
        .unwrap();
    assert_eq!(r3.status, Status::Done);
    assert_eq!(r3.queue_id, Some(SYNC_QUEUE));
    assert!(get_hits.load(Ordering::SeqCst) > gets_after_first);
    assert_eq!(
        std::fs::read(r3.path.as_ref().unwrap()).unwrap(),
        b"surum-iki-guncellendi"
    );

    srv.abort();
    let _ = std::fs::remove_dir_all(&root);
}
