//! §13 #14 (DRR öncelik sınıfları & adil paylaşım) ve #31 (VLC/mpv uyumlu yerel torrent HTTP
//! Range akış sunucusu) testleri.

use std::collections::HashMap;
use std::sync::Arc;

use akis_core::manager::priority::{DrrScheduler, PriorityClass};
use akis_core::manager::torrent::{TorrentAddOptions, create_torrent};
use akis_core::{Manager, Store};

#[test]
fn p1_drr_priority_scheduler_allocates_fair_proportional_shares() {
    let mut drr = DrrScheduler::new();
    drr.register(1, PriorityClass::High); // ağırlık 4
    drr.register(2, PriorityClass::Normal); // ağırlık 2
    drr.register(3, PriorityClass::Background); // ağırlık 1

    // 700 dilimde (64 KiB) yaklaşık 4:2:1 oranında dağıtım (aç kalma yok!)
    let mut grants: HashMap<i64, usize> = HashMap::new();
    for _ in 0..700 {
        let id = drr.next_grant(64 * 1024).unwrap();
        *grants.entry(id).or_default() += 1;
    }
    assert_eq!(grants[&1], 400);
    assert_eq!(grants[&2], 200);
    assert_eq!(grants[&3], 100);

    // Bant genişliği bütçesi: 7 MB/s → 4 / 2 / 1 MB/s
    let alloc = drr.allocate_bandwidth(7_000_000);
    assert_eq!(alloc[&1], 4_000_000);
    assert_eq!(alloc[&2], 2_000_000);
    assert_eq!(alloc[&3], 1_000_000);
}

#[tokio::test]
async fn p2_torrent_http_range_stream_server_for_vlc_mpv() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("akis-p2-tstream-{stamp}"));
    std::fs::create_dir_all(&tmp).unwrap();

    // Sahte video dosyası ve .torrent üret
    let video_src = tmp.join("demo.mp4");
    let content = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_AKIS_STREAM_PAYLOAD";
    std::fs::write(&video_src, content).unwrap();
    let (tor_bytes, _) = create_torrent(&video_src, &[], Some(16 * 1024), false, None).unwrap();

    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();
    let rec = mgr
        .add_torrent_bytes(
            &tor_bytes,
            TorrentAddOptions {
                save_dir: Some(tmp.clone()),
                use_existing_files: true,
                sequential: false,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!rec.sequential);

    // Yerel akış sunucusunu başlat ve VLC/mpv gibi Range isteği gönder!
    let srv = mgr.start_torrent_stream_server(0).await.unwrap();
    let url = srv.stream_url(rec.id, 0);
    let http = reqwest::Client::new();

    // Çapraz köken Origin başlığı 403 ile engellenmeli
    let cors = http
        .get(&url)
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(cors.status().as_u16(), 403);

    // Bir web sayfasındaki `<video src>` Origin göndermez: anahtarsız adres hiçbir şey söylememeli
    let guessed = format!("http://{}/stream/{}/0", srv.addr, rec.id);
    assert_eq!(http.get(&guessed).send().await.unwrap().status(), 404);

    // RFC 7233 206 Partial Content isteği
    let resp = http
        .get(&url)
        .header("Range", "bytes=10-35")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 206);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "video/mp4"
    );
    assert_eq!(
        resp.headers()
            .get("content-range")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("bytes 10-35/{}", content.len())
    );
    let slice = resp.bytes().await.unwrap();
    assert_eq!(slice.as_ref(), &content[10..=35]);

    // Oynatma isteği torrenti otomatik sıralı indirme kipine almalı!
    let updated = mgr
        .list_torrents()
        .into_iter()
        .find(|t| t.id == rec.id)
        .unwrap();
    assert!(updated.sequential);

    srv.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}
