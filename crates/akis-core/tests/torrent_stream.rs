//! Torrent akış sunucusu (#31) indirme sürerken: yalnızca inmiş parçalar gönderilir, oynatıcının
//! istediği yere atlanır (yalnızca 127.0.0.1; sahte paylaşıcı motorun kodunu kullanmaz).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use akis_core::manager::bt_engine::BtHooks;
use akis_core::manager::torrent::{
    TorrentAddOptions, TorrentSettings, TorrentState, create_torrent,
};
use akis_core::manager::torrent_stream::WatchTarget;
use akis_core::{Manager, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PIECE: usize = 64 * 1024;
const SIZE: usize = 8 * 1024 * 1024;
/// Blok başına gecikme: ~1,6 MB/sn, bütün dosya ~5 sn.
const BLOCK_DELAY: Duration = Duration::from_millis(10);

fn data(len: usize) -> Vec<u8> {
    let mut x: u32 = 0x9E37_79B9;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// Bütün parçaları olan, her bloğu `BLOCK_DELAY` geciktiren paylaşıcı.
async fn slow_seeder(info_hash: [u8; 20], content: Arc<Vec<u8>>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let c = content.clone();
            tokio::spawn(async move {
                let _ = seed_conn(s, info_hash, c).await;
            });
        }
    });
    addr
}

async fn seed_conn(
    mut s: TcpStream,
    info_hash: [u8; 20],
    content: Arc<Vec<u8>>,
) -> std::io::Result<()> {
    let mut hs = [0u8; 68];
    s.read_exact(&mut hs).await?;
    if hs[28..48] != info_hash {
        return Ok(());
    }
    let mut ours = vec![19u8];
    ours.extend_from_slice(b"BitTorrent protocol");
    ours.extend_from_slice(&[0; 8]);
    ours.extend_from_slice(&info_hash);
    ours.extend_from_slice(b"-TS0001-streamtest01");
    s.write_all(&ours).await?;
    let pieces = content.len().div_ceil(PIECE);
    let mut bf = vec![0u8; pieces.div_ceil(8)];
    for i in 0..pieces {
        bf[i / 8] |= 0x80 >> (i % 8);
    }
    let mut msg = ((1 + bf.len()) as u32).to_be_bytes().to_vec();
    msg.push(5);
    msg.extend_from_slice(&bf);
    s.write_all(&msg).await?;
    loop {
        let mut len = [0u8; 4];
        s.read_exact(&mut len).await?;
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 {
            continue;
        }
        let mut body = vec![0u8; len];
        s.read_exact(&mut body).await?;
        match body[0] {
            2 => s.write_all(&[0, 0, 0, 1, 1]).await?,
            6 => {
                let u = |i: usize| u32::from_be_bytes(body[i..i + 4].try_into().unwrap()) as usize;
                let (index, begin, length) = (u(1), u(5), u(9));
                tokio::time::sleep(BLOCK_DELAY).await;
                let start = index * PIECE + begin;
                let mut out = ((9 + length) as u32).to_be_bytes().to_vec();
                out.push(7);
                out.extend_from_slice(&(index as u32).to_be_bytes());
                out.extend_from_slice(&(begin as u32).to_be_bytes());
                out.extend_from_slice(&content[start..start + length]);
                s.write_all(&out).await?;
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stream_waits_for_pieces_and_jumps_to_requested_range() {
    let root = tempfile::Builder::new()
        .prefix("akis-tstream-")
        .tempdir()
        .unwrap();
    let src = root.path().join("film.mp4");
    let content = Arc::new(data(SIZE));
    std::fs::write(&src, content.as_slice()).unwrap();
    let (bytes, meta) = create_torrent(&src, &[], Some(PIECE as u64), false, None).unwrap();
    let ih: [u8; 20] = hex::decode(&meta.info_hash).unwrap().try_into().unwrap();
    let seeder = slow_seeder(ih, content.clone()).await;

    let dl = root.path().join("indirilen");
    std::fs::create_dir_all(&dl).unwrap();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dl.clone()).unwrap();
    m.set_bt_hooks(BtHooks {
        allow_loopback: true,
        listen: Some("127.0.0.1:0".parse().unwrap()),
        ..Default::default()
    });
    m.set_torrent_settings(TorrentSettings {
        public_trackers: Vec::new(),
        dht_enabled: false,
        seed_after_finish: false,
        seed_ratio_limit: None,
        ..Default::default()
    })
    .unwrap();
    let rec = m
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                save_dir: Some(dl.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    m.run_torrent_engine();
    let t0 = Instant::now();
    while m.add_torrent_peer(rec.id, seeder).is_err() {
        assert!(t0.elapsed() < Duration::from_secs(10), "torrent başlamadı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let srv = m.start_torrent_stream_server(0).await.unwrap();
    let url = srv.stream_url(rec.id, 0);
    let http = reqwest::Client::new();

    // Boyut torrentten gelir; dosya diskte henüz yokken de HEAD yanıtlanır.
    let head = http.head(&url).send().await.unwrap();
    assert_eq!(head.status().as_u16(), 200);
    assert_eq!(
        head.headers()["content-length"].to_str().unwrap(),
        SIZE.to_string()
    );

    // Oynatıcı sona doğru atlıyor (ör. MP4 `moov` ya da ileri sarma): parçalar sırayla
    // inseydi buraya ~4 sn'de gelinirdi.
    let (a, b) = (6 * 1024 * 1024 + 1000, 6 * 1024 * 1024 + 300_000);
    let asked = Instant::now();
    let resp = http
        .get(&url)
        .header("Range", format!("bytes={a}-{b}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 206);
    assert_eq!(
        resp.headers()["content-range"].to_str().unwrap(),
        format!("bytes {a}-{b}/{SIZE}")
    );
    let body = resp.bytes().await.unwrap();
    let took = asked.elapsed();
    let now = m
        .list_torrents()
        .into_iter()
        .find(|t| t.id == rec.id)
        .unwrap();
    assert!(
        body.as_ref() == &content[a..=b],
        "inmemiş yer gönderilmedi; gelen {} bayt",
        body.len()
    );
    eprintln!(
        "aralık {:.2} sn'de geldi; o an {}/{} parça inmişti",
        took.as_secs_f64(),
        now.pieces_have.iter().filter(|h| **h).count(),
        now.pieces_have.len()
    );
    assert!(now.sequential, "akış torrenti sıralı kipe aldı");
    assert!(
        !now.pieces_have[1..=24].iter().all(|h| *h),
        "motor baştan sırayla değil istenen yerden indirdi"
    );
    assert!(took < Duration::from_secs(3), "aralık {took:?} sürdü");

    // Baştan okuma da doğru bayt verir (oynatıcının ilk isteği).
    let first = http
        .get(&url)
        .header("Range", "bytes=0-99999")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(first.as_ref() == &content[..100_000]);
    srv.stop();
}

/// "İzle": inerken akış, inince dosyanın kendisi; duraklatılmışsa sürer, seçilmemişse söylenir.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn watch_streams_while_downloading_and_opens_the_file_when_done() {
    let root = tempfile::Builder::new()
        .prefix("akis-tizle-")
        .tempdir()
        .unwrap();
    let src = root.path().join("Yaz Filmi #1.mp4");
    let content = Arc::new(data(1024 * 1024));
    std::fs::write(&src, content.as_slice()).unwrap();
    let (bytes, meta) = create_torrent(&src, &[], Some(PIECE as u64), false, None).unwrap();
    let ih: [u8; 20] = hex::decode(&meta.info_hash).unwrap().try_into().unwrap();
    let seeder = slow_seeder(ih, content.clone()).await;

    let dl = root.path().join("indirilen");
    std::fs::create_dir_all(&dl).unwrap();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dl.clone()).unwrap();
    m.set_bt_hooks(BtHooks {
        allow_loopback: true,
        listen: Some("127.0.0.1:0".parse().unwrap()),
        ..Default::default()
    });
    m.set_torrent_settings(TorrentSettings {
        public_trackers: Vec::new(),
        dht_enabled: false,
        seed_after_finish: false,
        seed_ratio_limit: None,
        ..Default::default()
    })
    .unwrap();
    let id = m
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                save_dir: Some(dl.clone()),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
    let state = |m: &Manager| m.list_torrents().into_iter().find(|t| t.id == id).unwrap();

    m.set_torrent_files(id, &[]).unwrap();
    assert_eq!(
        m.torrent_watch_target(id, 0).unwrap(),
        WatchTarget::NotSelected
    );
    assert!(m.torrent_watch_target(id, 7).is_err());
    m.set_torrent_files(id, &[0]).unwrap();
    m.set_torrent_state(id, TorrentState::Paused).unwrap();

    let name = "Yaz Filmi #1.mp4".to_string();
    assert_eq!(
        m.torrent_watch_target(id, 0).unwrap(),
        WatchTarget::Stream(name.clone())
    );
    let rec = state(&m);
    assert!(rec.sequential, "inerken izlenecekse sırayla iner");
    assert_eq!(rec.state, TorrentState::Downloading, "duraklatılmış sürer");

    m.run_torrent_engine();
    let t0 = Instant::now();
    while m.add_torrent_peer(id, seeder).is_err() {
        assert!(t0.elapsed() < Duration::from_secs(10), "torrent başlamadı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Adresin sonundaki ad (boşluk, #) sunucuyu şaşırtmaz.
    let srv = m.start_torrent_stream_server(0).await.unwrap();
    let url = srv.named_url(id, 0, &name);
    assert!(url.ends_with("/Yaz%20Filmi%20%231.mp4"), "{url}");
    let resp = reqwest::get(&url).await.unwrap();
    assert_eq!(resp.headers()["content-type"], "video/mp4");
    assert!(resp.bytes().await.unwrap().as_ref() == content.as_slice());

    // Hepsi inince akış değil dosya açılır.
    assert_eq!(
        m.torrent_watch_target(id, 0).unwrap(),
        WatchTarget::File(dl.join(&name))
    );
    srv.stop();
}
