//! M6 (J01–J02) galeri testleri: 11 site algılama, gallery-dl JSON ayrıştırma,
//! 4'erli paralel indirme, "En fazla N dosya", sürdürünce yalnızca yeniler ve
//! listeden kaldırınca klasörün korunması.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use akis_core::manager::gallery::{
    GalleryImage, GalleryStartRequest, GalleryStatus, detect_gallery_site, parse_gallery_dl_json,
};
use akis_core::{Manager, Store};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

async fn spawn_image_server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = hits.clone();
    let h = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let counter = hits_c.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                counter.fetch_add(1, Ordering::Relaxed);
                let body = format!("IMG-PAYLOAD:{path}");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), hits, h)
}

#[tokio::test]
async fn j01_j02_gallery_sites_cap_resume_only_new_and_keep_folder_on_remove() {
    // J01: 11 desteklenen site algılama
    for url in [
        "https://commons.wikimedia.org/wiki/Category:Istanbul",
        "https://www.flickr.com/photos/nasa/albums/1",
        "https://www.deviantart.com/artist/gallery",
        "https://www.artstation.com/artist",
        "https://imgur.com/a/abc123",
        "https://www.pixiv.net/en/users/12345",
        "https://www.pinterest.com/board/design/",
        "https://danbooru.donmai.us/posts?tags=scenery",
        "https://gelbooru.com/index.php?page=post",
        "https://example.tumblr.com/archive",
        "https://bsky.app/profile/akis.app",
    ] {
        assert!(detect_gallery_site(url).is_some(), "algılanamadı: {url}");
    }

    // J01: gallery-dl --dump-json ayrıştırma
    let sample = r#"[
        [2, {"title": "Boğaz Fotoğrafları", "category": "flickr"}],
        [3, "https://img.example/1.jpg", {"id": "p1", "filename": "kopru", "extension": "jpg"}],
        [3, "https://img.example/2.png", {"id": "p2", "filename": "vapur", "extension": "png"}]
    ]"#;
    let (title, parsed) = parse_gallery_dl_json(sample).unwrap();
    assert_eq!(title.as_deref(), Some("Boğaz Fotoğrafları"));
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].filename, "kopru.jpg");
    assert_eq!(parsed[1].filename, "vapur.png");

    // J02: Canlı yerel sunucu ile "En fazla N dosya", 4'erli indirme, sürdürünce yalnız yeniler,
    // kaldırınca klasörün korunması.
    let (base, hits, srv) = spawn_image_server().await;
    let tmp = std::env::temp_dir().join(format!(
        "akis-m6-gallery-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let out_dir = tmp.join("album");
    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);

    let all_images: Vec<GalleryImage> = (1..=6)
        .map(|i| GalleryImage {
            id: format!("img-{i}"),
            url: format!("{base}/photo_{i}.jpg"),
            filename: format!("photo_{i}.jpg"),
            referer: Some(format!("{base}/gallery")),
        })
        .collect();

    // 1. İlk çalıştırma: "En fazla 3 dosya"
    let rec = mgr
        .upsert_gallery_record(&GalleryStartRequest {
            url: format!("{base}/gallery"),
            title: Some("Test Albümü".into()),
            dir: Some(out_dir.clone()),
            max_files: Some(3),
        })
        .unwrap();
    let run1 = mgr
        .download_gallery_items(rec.id, all_images.clone(), Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    assert_eq!(run1.newly_downloaded, 3);
    assert_eq!(run1.skipped_existing, 0);
    assert_eq!(run1.record.status, GalleryStatus::Done);
    assert_eq!(hits.load(Ordering::Relaxed), 3);
    assert!(out_dir.join("photo_1.jpg").is_file());
    assert!(out_dir.join("photo_3.jpg").is_file());
    assert!(!out_dir.join("photo_4.jpg").exists());

    // 2. Sürdür: sınırı 6'ya çıkar — yalnızca yeni 3 resmi çekmeli, ilk 3'ü atlamalı!
    let rec2 = mgr
        .upsert_gallery_record(&GalleryStartRequest {
            url: format!("{base}/gallery"),
            title: None,
            dir: Some(out_dir.clone()),
            max_files: Some(6),
        })
        .unwrap();
    assert_eq!(rec2.id, rec.id);
    let run2 = mgr
        .download_gallery_items(
            rec2.id,
            all_images.clone(),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap();
    assert_eq!(run2.newly_downloaded, 3);
    assert_eq!(run2.skipped_existing, 3);
    assert_eq!(hits.load(Ordering::Relaxed), 6); // 3 eski + 3 yeni; tekrar indirme yok!
    assert!(out_dir.join("photo_6.jpg").is_file());

    // 3. Listeden kaldırınca klasör ve tüm dosyalar DİSKTE KALMALI (J02).
    assert!(mgr.remove_gallery(rec.id).unwrap());
    assert!(mgr.list_galleries().is_empty());
    assert!(out_dir.is_dir());
    for i in 1..=6 {
        assert!(out_dir.join(format!("photo_{i}.jpg")).is_file());
    }

    srv.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}
