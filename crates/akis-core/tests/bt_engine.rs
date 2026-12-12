//! BitTorrent motoru uçtan uca (yalnızca 127.0.0.1): bağımsız yazılmış sahte paylaşıcıdan indirme,
//! bozuk veri gönderen eş, dosya seçimi, yerel HTTP tracker üzerinden iki Akış arasında magnet
//! (üst veri BEP 9) ile indirme ve paylaşma, yerel adres koruması, WebSeed (BEP 19).

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akis_core::manager::bt_engine::BtHooks;
use akis_core::manager::torrent::{
    TorrentAddOptions, TorrentRecord, TorrentSettings, TorrentState, create_torrent,
};
use akis_core::{Manager, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-bt-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn data(len: usize, seed: u8) -> Vec<u8> {
    let mut x = u32::from(seed).wrapping_mul(2_654_435_761) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

fn local_hooks(allow: bool) -> BtHooks {
    BtHooks {
        allow_loopback: allow,
        listen: Some("127.0.0.1:0".parse().unwrap()),
        ..Default::default()
    }
}

fn manager(dir: &Path, hooks: BtHooks, seed: bool) -> Arc<Manager> {
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Manager::new(store, dir.to_path_buf()).unwrap();
    m.set_bt_hooks(hooks);
    m.set_torrent_settings(TorrentSettings {
        public_trackers: Vec::new(),
        dht_enabled: false,
        seed_after_finish: seed,
        seed_ratio_limit: None,
        ..Default::default()
    })
    .unwrap();
    m
}

fn rec(m: &Manager, id: u64) -> TorrentRecord {
    m.list_torrents().into_iter().find(|t| t.id == id).unwrap()
}

async fn wait_for(
    m: &Manager,
    id: u64,
    secs: u64,
    what: &str,
    f: impl Fn(&TorrentRecord) -> bool,
) -> TorrentRecord {
    let t0 = Instant::now();
    loop {
        let r = rec(m, id);
        if f(&r) {
            return r;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(secs),
            "{what} beklenirken süre doldu: durum {:?}, hata {:?}, {}/{} bayt, eşler {}",
            r.state,
            r.error,
            r.downloaded_bytes,
            r.total_size,
            r.peers.len()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn add_peer_when_running(m: &Manager, id: u64, a: SocketAddr) {
    let t0 = Instant::now();
    while m.add_torrent_peer(id, a).is_err() {
        assert!(t0.elapsed() < Duration::from_secs(10), "torrent başlamadı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ---------------------------------------------------------------------------
// Bağımsız sahte paylaşıcı (motorun kodunu kullanmaz; ileti çerçevesi elle).
// ---------------------------------------------------------------------------

#[derive(Default)]
struct SeedLog {
    connections: usize,
    requests: usize,
}

async fn fake_seeder(
    info_hash: [u8; 20],
    content: Arc<Vec<u8>>,
    piece_len: usize,
    corrupt: bool,
) -> (SocketAddr, Arc<Mutex<SeedLog>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let log = Arc::new(Mutex::new(SeedLog::default()));
    let log2 = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = l.accept().await else { return };
            log2.lock().unwrap().connections += 1;
            let (c, lg) = (content.clone(), log2.clone());
            tokio::spawn(async move {
                let _ = seed_conn(s, info_hash, c, piece_len, corrupt, lg).await;
            });
        }
    });
    (addr, log)
}

async fn seed_conn(
    mut s: TcpStream,
    info_hash: [u8; 20],
    content: Arc<Vec<u8>>,
    piece_len: usize,
    corrupt: bool,
    log: Arc<Mutex<SeedLog>>,
) -> std::io::Result<()> {
    let mut hs = [0u8; 68];
    s.read_exact(&mut hs).await?;
    assert_eq!(hs[0], 19);
    assert_eq!(&hs[1..20], b"BitTorrent protocol");
    if hs[28..48] != info_hash {
        return Ok(());
    }
    let mut ours = vec![19u8];
    ours.extend_from_slice(b"BitTorrent protocol");
    ours.extend_from_slice(&[0; 8]);
    ours.extend_from_slice(&info_hash);
    ours.extend_from_slice(b"-TS0001-abcdefghijkl");
    s.write_all(&ours).await?;
    let pieces = content.len().div_ceil(piece_len);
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
                log.lock().unwrap().requests += 1;
                let u = |i: usize| u32::from_be_bytes(body[i..i + 4].try_into().unwrap()) as usize;
                let (index, begin, length) = (u(1), u(5), u(9));
                let start = index * piece_len + begin;
                let mut block = content[start..start + length].to_vec();
                if corrupt {
                    for b in &mut block {
                        *b ^= 0x5A;
                    }
                }
                let mut out = ((9 + length) as u32).to_be_bytes().to_vec();
                out.push(7);
                out.extend_from_slice(&(index as u32).to_be_bytes());
                out.extend_from_slice(&(begin as u32).to_be_bytes());
                out.extend_from_slice(&block);
                s.write_all(&out).await?;
            }
            _ => {}
        }
    }
}

fn hash20(hex_str: &str) -> [u8; 20] {
    hex::decode(hex_str).unwrap().try_into().unwrap()
}

/// Kaynak klasör: üç dosya (parça sınırlarını aşan boylar).
fn make_source(root: &Path) -> (PathBuf, Vec<(String, Vec<u8>)>) {
    let src = root.join("kaynak/paket");
    fs::create_dir_all(src.join("alt")).unwrap();
    let files = vec![
        ("a.bin".to_string(), data(150_001, 1)),
        ("alt/b.bin".to_string(), data(70_000, 2)),
        ("c.txt".to_string(), data(33_333, 3)),
    ];
    for (n, d) in &files {
        fs::write(src.join(n), d).unwrap();
    }
    (src, files)
}

fn concat(files: &[(String, Vec<u8>)], order: &[String]) -> Vec<u8> {
    let map: HashMap<&str, &Vec<u8>> = files.iter().map(|(n, d)| (n.as_str(), d)).collect();
    order
        .iter()
        .flat_map(|n| map[n.as_str()].iter().copied())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_from_independent_seeder_and_bans_corrupt_peer() {
    let root = tmp("seed");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let content = Arc::new(concat(&files, &order));
    assert_eq!(content.len() as u64, meta.total_size);
    let ih = hash20(&meta.info_hash);
    let (bad, bad_log) = fake_seeder(ih, content.clone(), meta.piece_length as usize, true).await;
    let (good, good_log) =
        fake_seeder(ih, content.clone(), meta.piece_length as usize, false).await;

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    // Önce bozuk eş: ilk parçalar ondan gelir, doğrulama düşer, eş engellenir.
    add_peer_when_running(&m, r.id, bad).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    add_peer_when_running(&m, r.id, good).await;
    let done = wait_for(&m, r.id, 30, "indirme", |t| t.state == TorrentState::Done).await;

    assert!(
        bad_log.lock().unwrap().requests > 0,
        "bozuk eşten de istendi"
    );
    assert!(good_log.lock().unwrap().requests > 0);
    assert_eq!(done.downloaded_bytes, meta.total_size);
    assert!(done.pieces_have.iter().all(|h| *h));
    assert!(done.error.is_none());
    for f in &done.files {
        assert!(f.owned_by_akis, "{} Akış'ın", f.rel_path);
        assert_eq!(f.completed_bytes, f.size);
        let got = fs::read(done.file_disk_path(f)).unwrap();
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(got == **want, "{} içeriği aynı", f.rel_path);
    }
    // Bitince bağlantılar bırakılır; durum kalıcı.
    let stored = m
        .list_torrents()
        .into_iter()
        .find(|t| t.id == r.id)
        .unwrap();
    assert_eq!(stored.state, TorrentState::Done);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_selected_file_is_written() {
    let root = tmp("select");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(16 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let content = Arc::new(concat(&files, &order));
    let ih = hash20(&meta.info_hash);
    let (good, good_log) = fake_seeder(ih, content, meta.piece_length as usize, false).await;
    let pick = meta
        .files
        .iter()
        .find(|f| f.rel_path == "alt/b.bin")
        .unwrap()
        .index;

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                selected_files: Some(vec![pick]),
                ..Default::default()
            },
        )
        .unwrap();
    m.run_torrent_engine();
    add_peer_when_running(&m, r.id, good).await;
    let done = wait_for(&m, r.id, 30, "seçili dosya", |t| {
        t.state == TorrentState::Done
    })
    .await;
    for f in &done.files {
        let p = done.file_disk_path(f);
        if f.index == pick {
            assert_eq!(fs::read(&p).unwrap(), files[1].1);
            assert_eq!(f.completed_bytes, f.size);
        } else {
            assert!(!p.exists(), "seçilmeyen {} diske yazılmadı", f.rel_path);
        }
    }
    // Yalnızca seçili dosyanın parçaları istendi (sınır parçaları dahil).
    let total_pieces = meta.piece_count;
    let reqs = good_log.lock().unwrap().requests;
    assert!(
        reqs < total_pieces * 2,
        "{reqs} istek, {total_pieces} parça"
    );
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// WebSeed (BEP 19): elle yazılmış Range destekli HTTP sunucusu.
// ---------------------------------------------------------------------------

/// `.torrent` köküne `url-list` ekler (info sözlüğü, dolayısıyla info hash değişmez).
fn with_url_list(bytes: &[u8], url: &str) -> Vec<u8> {
    assert_eq!(bytes[0], b'd');
    let mut out = b"d8:url-list".to_vec();
    out.extend_from_slice(format!("{}:{url}", url.len()).as_bytes());
    out.extend_from_slice(&bytes[1..]);
    out
}

/// `/ws/<ad>/<göreli yol>` adreslerini Range ile sunar; `corrupt` ise her yanıtın ilk baytı bozuk.
async fn web_seed_server(
    files: HashMap<String, Vec<u8>>,
    corrupt: bool,
) -> (SocketAddr, Arc<Mutex<usize>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let hits = Arc::new(Mutex::new(0usize));
    let (files, hits2) = (Arc::new(files), hits.clone());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let (files, hits) = (files.clone(), hits2.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let range = head.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("range")
                        .then(|| v.trim().to_string())
                });
                *hits.lock().unwrap() += 1;
                let Some(body) = files.get(&path) else {
                    let _ = s
                        .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                        .await;
                    return;
                };
                let (a, b) = range
                    .as_deref()
                    .and_then(|r| r.strip_prefix("bytes="))
                    .and_then(|r| r.split_once('-'))
                    .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
                    .unwrap();
                let mut part = body[a..=b.min(body.len() - 1)].to_vec();
                if corrupt {
                    part[0] ^= 0xFF;
                }
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\ncontent-range: bytes {a}-{}/{}\r\nconnection: close\r\n\r\n",
                    part.len(),
                    a + part.len() - 1,
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&part).await;
            });
        }
    });
    (addr, hits)
}

fn web_seed_files(name: &str, files: &[(String, Vec<u8>)]) -> HashMap<String, Vec<u8>> {
    files
        .iter()
        .map(|(n, d)| (format!("/ws/{name}/{n}"), d.clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_from_web_seed_without_peers() {
    let root = tmp("webseed");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let (ws, hits) = web_seed_server(web_seed_files(&meta.name, &files), false).await;
    let bytes = with_url_list(&bytes, &format!("http://{ws}/ws/"));

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    assert_eq!(r.web_seeds, vec![format!("http://{ws}/ws/")]);
    m.run_torrent_engine();
    let done = wait_for(&m, r.id, 30, "WebSeed indirmesi", |t| {
        t.state == TorrentState::Done
    })
    .await;
    assert!(*hits.lock().unwrap() > 0);
    assert!(done.error.is_none());
    for f in &done.files {
        let got = fs::read(done.file_disk_path(f)).unwrap();
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(got == **want, "{} içeriği aynı", f.rel_path);
    }
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrupt_web_seed_is_dropped_and_peer_finishes() {
    let root = tmp("webseed-bad");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let content = Arc::new(concat(&files, &order));
    let (ws, hits) = web_seed_server(web_seed_files(&meta.name, &files), true).await;
    let bytes = with_url_list(&bytes, &format!("http://{ws}/ws/"));
    let ih = hash20(&meta.info_hash);
    let (good, _) = fake_seeder(ih, content, meta.piece_length as usize, false).await;

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    // WebSeed bozuk veri gönderip bırakılsın, sonra sağlam eş indirmeyi bitirsin.
    let t0 = Instant::now();
    loop {
        let w = rec(&m, r.id)
            .peers
            .into_iter()
            .find(|p| p.client.starts_with("WebSeed —"));
        if w.is_some() {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "WebSeed bırakılmadı"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let after_drop = *hits.lock().unwrap();
    add_peer_when_running(&m, r.id, good).await;
    let done = wait_for(&m, r.id, 30, "eşten indirme", |t| {
        t.state == TorrentState::Done
    })
    .await;
    // Bırakıldıktan sonra en çok o an sürmekte olan istekler tamamlanır.
    assert!(*hits.lock().unwrap() <= after_drop + 6);
    for f in &done.files {
        let got = fs::read(done.file_disk_path(f)).unwrap();
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(got == **want, "{} içeriği aynı", f.rel_path);
    }
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Yerel HTTP tracker (elle yazılmış; sıkışık eş listesi döndürür).
// ---------------------------------------------------------------------------

async fn local_tracker() -> (SocketAddr, Arc<Mutex<Vec<(String, u16, String)>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let seen: Arc<Mutex<Vec<(String, u16, String)>>> = Arc::default();
    let seen2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let seen = seen2.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(k) = s.read(&mut buf[n..]).await else {
                        return;
                    };
                    if k == 0 {
                        return;
                    }
                    n += k;
                }
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let line = head.lines().next().unwrap_or("").to_string();
                let q = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let q = q.split_once('?').map(|x| x.1).unwrap_or("").to_string();
                let mut ih = String::new();
                let mut port = 0u16;
                let mut event = String::new();
                for kv in q.split('&') {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    match k {
                        "info_hash" => ih = v.to_string(),
                        "port" => port = v.parse().unwrap_or(0),
                        "event" => event = v.to_string(),
                        _ => {}
                    }
                }
                let peers: Vec<u16> = {
                    let mut g = seen.lock().unwrap();
                    if event != "stopped" && !g.iter().any(|(h, p, _)| *h == ih && *p == port) {
                        g.push((ih.clone(), port, event.clone()));
                    }
                    g.iter()
                        .filter(|(h, p, _)| *h == ih && *p != port)
                        .map(|(_, p, _)| *p)
                        .collect()
                };
                let mut compact = Vec::new();
                for p in peers {
                    compact.extend_from_slice(&[127, 0, 0, 1]);
                    compact.extend_from_slice(&p.to_be_bytes());
                }
                let mut body = format!("d8:intervali60e5:peers{}:", compact.len()).into_bytes();
                body.extend_from_slice(&compact);
                body.push(b'e');
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                resp.extend_from_slice(&body);
                let _ = s.write_all(&resp).await;
            });
        }
    });
    (addr, seen)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_akis_instances_share_via_tracker_and_magnet_metadata() {
    let root = tmp("magnet");
    let (src, files) = make_source(&root);
    let (tracker, seen) = local_tracker().await;
    let ann = format!("http://127.0.0.1:{}/announce", tracker.port());
    let (bytes, meta) = create_torrent(
        &src,
        std::slice::from_ref(&ann),
        Some(32 * 1024),
        false,
        None,
    )
    .unwrap();

    // A: kaynak dosyaların durduğu yerden paylaşır.
    let a = manager(&root.join("kaynak"), local_hooks(true), true);
    let ra = a
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                save_dir: Some(root.join("kaynak")),
                use_existing_files: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        ra.state,
        TorrentState::Seeding,
        "var olan dosyalar doğrulandı"
    );
    a.run_torrent_engine();

    // B: yalnızca magnet bağlantısıyla (üst veri A'dan gelir).
    let dl = root.join("b");
    fs::create_dir_all(&dl).unwrap();
    let b = manager(&dl, local_hooks(true), false);
    let magnet = format!(
        "magnet:?xt=urn:btih:{}&dn=paket&tr={}",
        meta.info_hash,
        percent(&ann)
    );
    let rb = b.add_magnet(&magnet, TorrentAddOptions::default()).unwrap();
    assert_eq!(rb.piece_count, 0, "üst veri henüz yok");
    b.run_torrent_engine();
    let done = wait_for(&b, rb.id, 40, "magnet indirmesi", |t| {
        t.state == TorrentState::Done
    })
    .await;
    assert_eq!(done.name, "paket");
    assert_eq!(done.files.len(), 3);
    assert_eq!(done.downloaded_bytes, meta.total_size);
    for f in &done.files {
        let got = fs::read(done.file_disk_path(f)).unwrap();
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(got == **want, "{} içeriği aynı", f.rel_path);
    }
    // A gönderdi; tracker iki eşi de gördü.
    let up = wait_for(&a, ra.id, 10, "gönderim sayacı", |t| {
        t.uploaded_bytes >= meta.total_size
    })
    .await;
    assert_eq!(up.state, TorrentState::Seeding);
    let g = seen.lock().unwrap();
    assert!(
        g.iter().filter(|(_, _, e)| e == "started").count() >= 2,
        "{g:?}"
    );
    drop(g);
    let _ = fs::remove_dir_all(&root);
}

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_peer_is_refused_without_test_hook() {
    let root = tmp("guard");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let (seed, log) = fake_seeder(
        hash20(&meta.info_hash),
        Arc::new(concat(&files, &order)),
        32 * 1024,
        false,
    )
    .await;
    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    // Dinleme 127.0.0.1'de (güvenlik duvarı sorusu çıkmasın) ama yerel eşe izin yok.
    let m = manager(&dl, local_hooks(false), false);
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    let t0 = Instant::now();
    loop {
        match m.add_torrent_peer(r.id, seed) {
            Err(e) if e.to_string().contains("izin") => break,
            _ => {}
        }
        assert!(t0.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(log.lock().unwrap().connections, 0, "yerel eşe bağlanılmadı");
    // Duraklatınca oturum durur.
    m.set_torrent_state(r.id, TorrentState::Paused).unwrap();
    assert!(m.add_torrent_peer(r.id, seed).is_err());
    let _ = fs::remove_dir_all(&root);
}

/// Yerel hız ölçümü (elle: `cargo test --release --test bt_engine -- --ignored --nocapture`).
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore]
async fn bench_local_throughput() {
    let mb: usize = std::env::var("AKIS_BT_BENCH_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(256);
    let root = tmp("bench");
    let src = root.join("kaynak");
    fs::create_dir_all(&src).unwrap();
    let file = src.join("buyuk.bin");
    fs::write(&file, data(mb * 1024 * 1024, 9)).unwrap();
    let (bytes, meta) = create_torrent(&file, &[], Some(1024 * 1024), false, None).unwrap();
    let a = manager(&src, local_hooks(true), true);
    let ra = a
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                save_dir: Some(src.clone()),
                use_existing_files: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(ra.state, TorrentState::Seeding);
    a.run_torrent_engine();
    let dl = root.join("b");
    fs::create_dir_all(&dl).unwrap();
    let b = manager(&dl, local_hooks(true), false);
    let rb = b
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    b.run_torrent_engine();
    let t0 = Instant::now();
    while a.torrent_listen_addr().is_none() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let addr = a.torrent_listen_addr().unwrap();
    add_peer_when_running(&b, rb.id, addr).await;
    let done = wait_for(&b, rb.id, 600, "hız ölçümü", |t| {
        t.state == TorrentState::Done
    })
    .await;
    let secs = t0.elapsed().as_secs_f64();
    println!(
        "{mb} MB tek eşten {secs:.2} sn: {:.1} MB/sn",
        meta.total_size as f64 / 1_048_576.0 / secs
    );
    assert_eq!(done.downloaded_bytes, meta.total_size);
    assert!(fs::read(dl.join("buyuk.bin")).unwrap() == fs::read(&file).unwrap());
    let _ = fs::remove_dir_all(&root);
}
