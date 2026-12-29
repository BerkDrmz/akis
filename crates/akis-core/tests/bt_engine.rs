//! BitTorrent motoru uçtan uca (yalnızca 127.0.0.1): bağımsız yazılmış sahte paylaşıcıdan indirme,
//! bozuk veri gönderen eş, dosya seçimi, yerel HTTP tracker üzerinden iki Akış arasında magnet
//! (üst veri BEP 9) ile indirme ve paylaşma, yerel adres koruması, WebSeed (BEP 19), port açma (NAT-PMP / PCP),
//! yalnızca uTP (BEP 29) ile iki Akış arasında aktarım ve DHT'nin uTP portunu paylaşması,
//! torrent'e özel ağ bağdaştırıcısı, yerel eş keşfi (LPD, BEP 14).

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod support;

use akis_core::manager::bt_engine::BtHooks;
use akis_core::manager::throttle::ThrottleConfig;
use akis_core::manager::torrent::{
    FilePriority, TorrentAddOptions, TorrentRecord, TorrentSettings, TorrentState, create_torrent,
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
    /// İstenen parçalar, istek sırasıyla.
    pieces: Vec<usize>,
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
                let u = |i: usize| u32::from_be_bytes(body[i..i + 4].try_into().unwrap()) as usize;
                let (index, begin, length) = (u(1), u(5), u(9));
                {
                    let mut l = log.lock().unwrap();
                    l.requests += 1;
                    l.pieces.push(index);
                }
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

/// Öncelik uçtan uca: sıradaki torrentte yüksek öncelikli son dosya ilk biter ve kayıtta kalır.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn high_priority_file_is_requested_first() {
    let f = support::fixture("bt-prio");
    let root = f.path();
    let (src, files) = make_source(root);
    let (bytes, meta) = create_torrent(&src, &[], Some(16 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let content = Arc::new(concat(&files, &order));
    let ih = hash20(&meta.info_hash);
    let (good, log) = fake_seeder(ih, content, meta.piece_length as usize, false).await;
    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                sequential: true,
                start_paused: true,
                ..Default::default()
            },
        )
        .unwrap();
    let last = meta.files.last().unwrap();
    let first = &meta.files[0];
    m.set_torrent_file_priority(r.id, &[first.index], FilePriority::Low)
        .unwrap();
    let r = m
        .set_torrent_file_priority(r.id, &[last.index], FilePriority::High)
        .unwrap();
    assert_eq!(r.files[last.index].priority, FilePriority::High);
    m.run_torrent_engine();
    m.set_torrent_state(r.id, TorrentState::Downloading)
        .unwrap();
    add_peer_when_running(&m, r.id, good).await;
    let done = wait_for(&m, r.id, 30, "indirme", |t| t.state == TorrentState::Done).await;
    for f in &done.files {
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(fs::read(done.file_disk_path(f)).unwrap() == **want);
    }
    assert_eq!(done.files[first.index].priority, FilePriority::Low);

    // İstek sırası: son dosyanın parçaları önce, yalnızca ilk dosyaya ait olanlar en son.
    let asked = log.lock().unwrap().pieces.clone();
    let start_last = (meta.total_size - last.size) / meta.piece_length;
    let only_first = first.size / meta.piece_length;
    let pos = |ok: &dyn Fn(u64) -> bool| -> Vec<usize> {
        asked
            .iter()
            .enumerate()
            .filter(|(_, p)| ok(**p as u64))
            .map(|(i, _)| i)
            .collect()
    };
    let high_end = *pos(&|p| p >= start_last).iter().max().unwrap();
    let low_start = *pos(&|p| p < only_first).iter().min().unwrap();
    assert!(high_end < low_start, "istek sırası: {asked:?}");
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

/// Hız sınırı altında, iki WebSeed'li torrentte `range` oynatıcıya kaç saniyede ulaşır?
/// `stall`: ilk sunucu istekleri kabul eder ama hiç yanıt vermez.
async fn web_seed_stream_secs(tag: &str, range: std::ops::Range<usize>, stall: bool) -> f64 {
    const MB: usize = 1024 * 1024;
    let root = tmp(tag);
    let content: Vec<u8> = (0..16 * MB).map(|i| (i / 1000 + i) as u8).collect();
    let src = root.join("film.mkv");
    fs::write(&src, &content).unwrap();
    let (bytes, meta) = create_torrent(&src, &[], Some(64 * 1024), false, None).unwrap();
    let files = HashMap::from([(format!("/ws/{}", meta.name), content.clone())]);
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = if stall {
        silent.local_addr().unwrap()
    } else {
        web_seed_server(files.clone(), false).await.0
    };
    let (b, _) = web_seed_server(files, false).await;
    let (a, b) = (format!("http://{a}/ws/"), format!("http://{b}/ws/"));
    let mut torrent = format!("d8:url-listl{}:{a}{}:{b}e", a.len(), b.len()).into_bytes();
    torrent.extend_from_slice(&bytes[1..]);

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    m.set_throttle_config(ThrottleConfig {
        enabled: true,
        global_bps: 2 * MB as u64,
        ..Default::default()
    })
    .unwrap();
    let id = m
        .add_torrent_bytes(&torrent, TorrentAddOptions::default())
        .unwrap()
        .id;
    m.torrent_watch_target(id, 0).unwrap();
    m.run_torrent_engine();
    let srv = m.start_torrent_stream_server(0).await.unwrap();
    let t0 = Instant::now();
    let got = reqwest::Client::new()
        .get(srv.stream_url(id, 0))
        .header("Range", format!("bytes={}-{}", range.start, range.end - 1))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let secs = t0.elapsed().as_secs_f64();
    assert!(got.as_ref() == &content[range], "gelen veri aynı");
    srv.stop();
    let _ = fs::remove_dir_all(&root);
    secs
}

/// Oynatıcı izlerken hız, WebSeed'lerin uzaktaki 4 MB'lık koşularına bölünmez.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn web_seeds_feed_the_player_first() {
    const MB: usize = 1024 * 1024;
    let (start, seek) = tokio::join!(
        web_seed_stream_secs("wsbas", 0..3 * MB, false),
        web_seed_stream_secs("wssar", 31 * MB / 2..31 * MB / 2 + 100_000, false),
    );
    eprintln!("ilk 3 MB {start:.1} sn, ileri sarma {seek:.1} sn");
    // Tek başına 3 MB 1,5 sn sürer; dört uzun koşuya bölününce 6 sn'ydi.
    assert!(start < 4.0, "ilk 3 MB {start:.1} sn");
    assert!(seek < 5.0, "ileri sarma {seek:.1} sn");
}

/// Yanıt vermeyen WebSeed'in tuttuğu parçalar sona kalmaz; oynatıcı kısa bekleyip sürer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent_web_seed_does_not_freeze_the_player() {
    let secs = web_seed_stream_secs("wssus", 0..5 * 1024 * 1024, true).await;
    eprintln!("ilk 5 MB {secs:.1} sn");
    assert!(secs < 25.0, "ilk 5 MB {secs:.1} sn");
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

/// TCP tamamen kapalıyken iki Akış yalnızca uTP ile konuşur: magnet üst verisi ve bütün
/// parçalar uTP'den gelir. DHT, uTP ile aynı UDP portunda yanıt verir.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_akis_instances_share_over_utp_only() {
    let root = tmp("utp");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let utp_hooks = || BtHooks {
        tcp_disabled: true,
        dht_bootstrap: Some(Vec::new()),
        ..local_hooks(true)
    };

    let a = manager(&root.join("kaynak"), utp_hooks(), true);
    let mut cfg = a.torrent_settings();
    cfg.dht_enabled = true;
    a.set_torrent_settings(cfg).unwrap();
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
    assert_eq!(ra.state, TorrentState::Seeding);
    a.run_torrent_engine();
    let t0 = Instant::now();
    let utp_a = loop {
        if let Some(x) = a.torrent_utp_addr() {
            break x;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "uTP soketi açılmadı"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(
        a.torrent_listen_addr().is_none(),
        "TCP dinleyicisi açılmamalı"
    );

    let dl = root.join("b");
    fs::create_dir_all(&dl).unwrap();
    let b = manager(&dl, utp_hooks(), false);
    let magnet = format!("magnet:?xt=urn:btih:{}&dn=paket", meta.info_hash);
    let rb = b.add_magnet(&magnet, TorrentAddOptions::default()).unwrap();
    b.run_torrent_engine();
    add_peer_when_running(&b, rb.id, utp_a).await;
    let done = wait_for(&b, rb.id, 40, "uTP üstünden magnet indirmesi", |t| {
        t.state == TorrentState::Done
    })
    .await;
    assert_eq!(done.downloaded_bytes, meta.total_size);
    for f in &done.files {
        let got = fs::read(done.file_disk_path(f)).unwrap();
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(got == **want, "{} içeriği aynı", f.rel_path);
    }
    assert!(b.torrent_listen_addr().is_none());

    // DHT aynı UDP portunu paylaşır: uTP portuna gelen KRPC ping yanıtlanır.
    let ping = b"d1:ad2:id20:abcdefghij0123456789e1:q4:ping1:t2:aa1:y1:qe";
    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut reply = None;
    for _ in 0..40 {
        udp.send_to(ping, utp_a).await.unwrap();
        let mut buf = [0u8; 512];
        if let Ok(Ok((n, _))) =
            tokio::time::timeout(Duration::from_millis(250), udp.recv_from(&mut buf)).await
        {
            reply = Some(buf[..n].to_vec());
            break;
        }
    }
    let reply = reply.expect("DHT uTP portunda yanıt vermedi");
    assert!(
        reply.windows(6).any(|w| w == b"1:y1:r"),
        "{}",
        String::from_utf8_lossy(&reply)
    );
    let _ = fs::remove_dir_all(&root);
}

/// İki Akış: A kaynak, B indirir; B'nin torrent ayarında bağdaştırıcı `iface`.
async fn adapter_case(name: &str, iface: &str) -> (TorrentRecord, TorrentRecord, bool, PathBuf) {
    let root = tmp(name);
    let (src, _) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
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
    a.run_torrent_engine();
    let t0 = Instant::now();
    let la = loop {
        if let Some(x) = a.torrent_listen_addr() {
            break x;
        }
        assert!(t0.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let dl = root.join("b");
    fs::create_dir_all(&dl).unwrap();
    let b = manager(&dl, local_hooks(true), false);
    let mut cfg = b.torrent_settings();
    cfg.bind_interface = Some(iface.into());
    b.set_torrent_settings(cfg).unwrap();
    let rb = b
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    b.run_torrent_engine();
    add_peer_when_running(&b, rb.id, la).await;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(4) && rec(&b, rb.id).state != TorrentState::Done {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(rec(&b, rb.id).total_size, meta.total_size);
    let listening = b.torrent_listen_addr().is_some();
    (rec(&a, ra.id), rec(&b, rb.id), listening, root)
}

/// Torrent'e özel bağdaştırıcı: var olan bağdaştırıcıdan (geri döngü) indirme sürer;
/// olmayan bir bağdaştırıcı seçiliyse hiçbir şey başka yoldan akmaz.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrent_adapter_rule_binds_or_blocks() {
    let lo = if cfg!(target_os = "macos") {
        "lo0"
    } else {
        "lo"
    };
    let (_, b, listening, root) = adapter_case("bagdas-var", lo).await;
    assert_eq!(
        b.state,
        TorrentState::Done,
        "{lo} üstünden indirilmeli: {:?}",
        b.error
    );
    assert!(listening, "dinleyici {lo} bağdaştırıcısında açılmalı");
    let _ = fs::remove_dir_all(&root);

    let (a, b, listening, root) = adapter_case("bagdas-yok", "akisyok0").await;
    assert!(!listening, "olmayan bağdaştırıcıda dinlenmemeli");
    assert_eq!(
        b.downloaded_bytes, 0,
        "olmayan bağdaştırıcıyla veri gelmemeli"
    );
    assert_eq!(a.uploaded_bytes, 0);
    assert!(
        b.peers.iter().all(|p| p.transport.is_empty()),
        "bağlı eş olmamalı"
    );
    let _ = fs::remove_dir_all(&root);
}

/// Yerel eş keşfi (BEP 14): tracker ve DHT yokken iki Akış birbirini yalnızca LPD
/// duyurusuyla bulur. Duyuru kapalıyken (yalnızca dinlerken) kimse kimseyi bulmaz.
/// Gerçekte duyuru 239.192.152.143:6771'e gider; testte iki geri döngü portu çaprazlanır.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_peer_discovery_finds_lan_peer_only_when_announcing() {
    let root = tmp("lpd");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let free = || {
        std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
    };
    let (pa, pb) = (free(), free());
    let lpd = |bind, target| BtHooks {
        lpd_bind: Some(bind),
        lpd_target: Some(target),
        ..local_hooks(true)
    };
    let setup = |m: &Manager, announce: bool| {
        let mut cfg = m.torrent_settings();
        cfg.local_peer_discovery = true;
        cfg.announce_local_network = announce;
        m.set_torrent_settings(cfg).unwrap();
    };

    let a = manager(&root.join("kaynak"), lpd(pa, pb), true);
    setup(&a, false);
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
    a.run_torrent_engine();
    let dl = root.join("b");
    fs::create_dir_all(&dl).unwrap();
    let b = manager(&dl, lpd(pb, pa), false);
    setup(&b, false);
    let rb = b
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    b.run_torrent_engine();

    tokio::time::sleep(Duration::from_secs(5)).await;
    let r = rec(&b, rb.id);
    assert_eq!(r.downloaded_bytes, 0, "duyuru kapalıyken eş bulunmamalı");
    assert!(r.peers.is_empty(), "{:?}", r.peers.len());

    // A duyurmaya başlar: B onu duyar, bağlanır ve indirir.
    setup(&a, true);
    let done = wait_for(&b, rb.id, 30, "LPD ile bulunan eşten indirme", |t| {
        t.state == TorrentState::Done
    })
    .await;
    assert_eq!(done.downloaded_bytes, meta.total_size);
    for f in &done.files {
        let got = fs::read(done.file_disk_path(f)).unwrap();
        let want = &files.iter().find(|(n, _)| *n == f.rel_path).unwrap().1;
        assert!(got == **want, "{} içeriği aynı", f.rel_path);
    }
    assert!(rec(&a, ra.id).uploaded_bytes >= meta.total_size);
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

// ---------------------------------------------------------------------------
// Port açma (NAT-PMP / PCP): elle yazılmış sahte ağ geçidi.
// ---------------------------------------------------------------------------

/// (protokol, işlem/proto, iç port, istenen dış port, ömür, PCP nonce)
type NatLog = Arc<Mutex<Vec<(&'static str, u8, u16, u16, u32, Vec<u8>)>>>;

/// `pcp_only`: NAT-PMP isteğine "desteklenmeyen sürüm" der, yalnızca PCP eşler. Verilen dış port
/// her zaman iç port ^ 1024 (taşmaz; yönlendiricinin başka port vermesi).
async fn fake_nat_gateway(pcp_only: bool) -> (SocketAddr, NatLog) {
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = sock.local_addr().unwrap();
    let log: NatLog = Arc::new(Mutex::new(Vec::new()));
    let log2 = log.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 256];
        loop {
            let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                return;
            };
            let b = &buf[..n];
            let reply: Vec<u8> = if b.len() >= 2 && b[0] == 0 {
                let op = b[1];
                if op == 0 {
                    vec![0, 128, 0, 0, 0, 0, 0, 9, 203, 0, 113, 7]
                } else if pcp_only {
                    let mut r = vec![0u8; 16];
                    r[1] = 128 + op;
                    r[3] = 1; // desteklenmeyen sürüm
                    r
                } else {
                    let internal = u16::from_be_bytes([b[4], b[5]]);
                    let want = u16::from_be_bytes([b[6], b[7]]);
                    let life = u32::from_be_bytes([b[8], b[9], b[10], b[11]]);
                    log2.lock()
                        .unwrap()
                        .push(("NAT-PMP", op, internal, want, life, Vec::new()));
                    let ext = if life == 0 { 0 } else { internal ^ 1024 };
                    let mut r = vec![0, 128 + op, 0, 0, 0, 0, 0, 9];
                    r.extend_from_slice(&internal.to_be_bytes());
                    r.extend_from_slice(&ext.to_be_bytes());
                    r.extend_from_slice(&life.to_be_bytes());
                    r
                }
            } else if b.len() >= 60 && b[0] == 2 && b[1] == 1 {
                let life = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
                let internal = u16::from_be_bytes([b[40], b[41]]);
                let want = u16::from_be_bytes([b[42], b[43]]);
                log2.lock()
                    .unwrap()
                    .push(("PCP", b[36], internal, want, life, b[24..36].to_vec()));
                let mut r = b[..60].to_vec();
                r[1] = 0x81;
                r[2] = 0;
                r[3] = 0;
                r[8..24].fill(0);
                r[42..44].copy_from_slice(&(internal ^ 1024).to_be_bytes());
                r[44..60].fill(0);
                r[54] = 0xFF;
                r[55] = 0xFF;
                r[56..60].copy_from_slice(&[203, 0, 113, 9]);
                r
            } else {
                continue;
            };
            let _ = sock.send_to(&reply, from).await;
        }
    });
    (addr, log)
}

async fn port_mapping_case(pcp_only: bool) {
    let root = tmp(if pcp_only { "pcp" } else { "natpmp" });
    let (src, _files) = make_source(&root);
    let (tracker, seen) = local_tracker().await;
    let ann = format!("http://127.0.0.1:{}/announce", tracker.port());
    let (bytes, _) = create_torrent(
        &src,
        std::slice::from_ref(&ann),
        Some(32 * 1024),
        false,
        None,
    )
    .unwrap();
    let (gw, log) = fake_nat_gateway(pcp_only).await;

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(
        &dl,
        BtHooks {
            nat_gateway: Some(gw),
            ..local_hooks(true)
        },
        false,
    );
    let mut cfg = m.torrent_settings();
    cfg.incoming_enabled = true;
    cfg.upnp_enabled = true;
    m.set_torrent_settings(cfg.clone()).unwrap();
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    let t0 = Instant::now();
    let st = loop {
        let st = m.torrent_port_mapping();
        if st.active && st.udp {
            break st;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(15),
            "port açılmadı: {st:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let listen = m.torrent_listen_addr().unwrap().port();
    assert_eq!(st.internal_port, listen);
    assert_eq!(st.external_port, Some(listen ^ 1024));
    assert_eq!(st.gateway.as_deref(), Some("127.0.0.1"));
    let (proto, ip) = if pcp_only {
        ("PCP", "203.0.113.9")
    } else {
        ("NAT-PMP", "203.0.113.7")
    };
    assert_eq!(st.protocol.as_deref(), Some(proto));
    assert_eq!(st.external_ip.as_deref(), Some(ip));
    {
        let l = log.lock().unwrap();
        assert!(l.iter().all(|e| e.0 == proto && e.2 == listen));
        assert!(l.iter().any(|e| e.4 == 7200), "{l:?}");
    }
    // Yönlendiricinin verdiği dış port tracker'a duyurulur.
    m.reannounce_torrent(r.id).await.unwrap();
    let t0 = Instant::now();
    while !seen.lock().unwrap().iter().any(|e| e.1 == listen ^ 1024) {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "dış port duyurulmadı: {:?}",
            seen.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Ayar kapanınca eşlemeler silinir (ömür 0); PCP'de aynı nonce ile.
    cfg.upnp_enabled = false;
    m.set_torrent_settings(cfg).unwrap();
    let t0 = Instant::now();
    loop {
        let l = log.lock().unwrap().clone();
        let deleted = l.iter().filter(|e| e.4 == 0).count();
        if deleted >= 2 {
            if pcp_only {
                for d in l.iter().filter(|e| e.4 == 0) {
                    assert!(
                        l.iter().any(|e| e.4 == 7200 && e.1 == d.1 && e.5 == d.5),
                        "silme isteği eşlemenin nonce'unu taşır"
                    );
                }
            }
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "eşleme silinmedi: {l:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!m.torrent_port_mapping().enabled);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn natpmp_maps_and_announces_external_port() {
    port_mapping_case(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pcp_is_used_when_natpmp_is_unsupported() {
    port_mapping_case(true).await;
}

// ---------------------------------------------------------------------------
// Port açma (UPnP IGD): NAT-PMP / PCP yok; elle yazılmış SSDP + HTTP/SOAP yönlendirici.
// ---------------------------------------------------------------------------

/// (eylem, protokol, dış port, süre, iç adres)
type UpnpLog = Arc<Mutex<Vec<(String, String, u16, u32, String)>>>;

fn xml_tag(s: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    s.find(&open)
        .and_then(|i| {
            let rest = &s[i + open.len()..];
            rest.find('<').map(|j| rest[..j].to_string())
        })
        .unwrap_or_default()
}

/// Yönlendirici süreli eşleme istemez (725); iç porta eşit dış TCP portu doludur (718).
async fn fake_upnp_router() -> (SocketAddr, UpnpLog) {
    const ST: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";
    let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http.local_addr().unwrap().port();
    let log: UpnpLog = Arc::new(Mutex::new(Vec::new()));
    let log2 = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = http.accept().await else {
                return;
            };
            let log = log2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let (head, body) = loop {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    let s = String::from_utf8_lossy(&buf).to_string();
                    if let Some(i) = s.find("\r\n\r\n") {
                        let head = s[..i].to_string();
                        let len = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if buf.len() >= i + 4 + len {
                            break (head, s[i + 4..].to_string());
                        }
                    }
                };
                let (status, resp) = if head.starts_with("GET /desc.xml") {
                    (
                        200,
                        format!(
                            "<?xml version=\"1.0\"?><root><device><deviceList><device><deviceList><device><serviceList>\
                             <service><serviceType>{ST}</serviceType><controlURL>/ctl/IPConn</controlURL></service>\
                             </serviceList></device></deviceList></device></deviceList></device></root>"
                        ),
                    )
                } else if head.starts_with("POST /ctl/IPConn") {
                    let action = head
                        .lines()
                        .find_map(|l| {
                            l.strip_prefix("SOAPAction: ")
                                .or(l.strip_prefix("soapaction: "))
                        })
                        .and_then(|v| v.trim_matches('"').split('#').nth(1).map(str::to_string))
                        .unwrap_or_default();
                    let proto = xml_tag(&body, "NewProtocol");
                    let ext: u16 = xml_tag(&body, "NewExternalPort").parse().unwrap_or(0);
                    let lease: u32 = xml_tag(&body, "NewLeaseDuration").parse().unwrap_or(0);
                    let client = xml_tag(&body, "NewInternalClient");
                    let internal: u16 = xml_tag(&body, "NewInternalPort").parse().unwrap_or(0);
                    log.lock()
                        .unwrap()
                        .push((action.clone(), proto.clone(), ext, lease, client));
                    let fault = |code: u16| {
                        format!(
                            "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>{code}</errorCode>\
                             </UPnPError></detail></s:Fault></s:Body></s:Envelope>"
                        )
                    };
                    match action.as_str() {
                        "AddPortMapping" if lease != 0 => (500, fault(725)),
                        "AddPortMapping" if proto == "TCP" && ext == internal => (500, fault(718)),
                        "GetExternalIPAddress" => (
                            200,
                            format!(
                                "<s:Envelope><s:Body><u:GetExternalIPAddressResponse xmlns:u=\"{ST}\">\
                                 <NewExternalIPAddress>203.0.113.11</NewExternalIPAddress>\
                                 </u:GetExternalIPAddressResponse></s:Body></s:Envelope>"
                            ),
                        ),
                        _ => (200, "<s:Envelope><s:Body/></s:Envelope>".to_string()),
                    }
                } else {
                    (404, String::new())
                };
                let out = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                    resp.len()
                );
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    let ssdp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let ssdp_addr = ssdp.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        loop {
            let Ok((n, from)) = ssdp.recv_from(&mut buf).await else {
                return;
            };
            if !String::from_utf8_lossy(&buf[..n]).starts_with("M-SEARCH") {
                continue;
            }
            let r = format!(
                "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nLOCATION: http://127.0.0.1:{http_port}/desc.xml\r\nST: {ST}\r\n\r\n"
            );
            let _ = ssdp.send_to(r.as_bytes(), from).await;
        }
    });
    (ssdp_addr, log)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upnp_is_used_when_natpmp_and_pcp_are_missing() {
    let root = tmp("upnp");
    let (src, _files) = make_source(&root);
    let (tracker, seen) = local_tracker().await;
    let ann = format!("http://127.0.0.1:{}/announce", tracker.port());
    let (bytes, _) = create_torrent(
        &src,
        std::slice::from_ref(&ann),
        Some(32 * 1024),
        false,
        None,
    )
    .unwrap();
    // NAT-PMP / PCP: kapalı UDP portu (istek reddedilir).
    let dead = {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.local_addr().unwrap()
    };
    let (ssdp, log) = fake_upnp_router().await;

    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(
        &dl,
        BtHooks {
            nat_gateway: Some(dead),
            ssdp_target: Some(ssdp),
            ..local_hooks(true)
        },
        false,
    );
    let mut cfg = m.torrent_settings();
    cfg.incoming_enabled = true;
    cfg.upnp_enabled = true;
    m.set_torrent_settings(cfg.clone()).unwrap();
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    let t0 = Instant::now();
    let st = loop {
        let st = m.torrent_port_mapping();
        if st.active && st.udp {
            break st;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "port açılmadı: {st:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let listen = m.torrent_listen_addr().unwrap().port();
    // 718 yüzünden bir sonraki port; 725 yüzünden süresiz eşleme.
    assert_eq!(st.protocol.as_deref(), Some("UPnP"));
    assert_eq!(st.internal_port, listen);
    assert_eq!(st.external_port, Some(listen + 1));
    assert_eq!(st.external_ip.as_deref(), Some("203.0.113.11"));
    {
        let l = log.lock().unwrap();
        let adds: Vec<_> = l.iter().filter(|e| e.0 == "AddPortMapping").collect();
        assert!(
            adds.iter().any(|e| e.3 == 7200),
            "önce süreli denenir: {l:?}"
        );
        assert!(
            adds.iter()
                .any(|e| e.1 == "TCP" && e.2 == listen + 1 && e.3 == 0)
        );
        assert!(
            adds.iter()
                .any(|e| e.1 == "UDP" && e.2 == listen + 1 && e.3 == 0)
        );
        assert!(adds.iter().all(|e| e.4 == "127.0.0.1"), "{l:?}");
    }
    m.reannounce_torrent(r.id).await.unwrap();
    let t0 = Instant::now();
    while !seen.lock().unwrap().iter().any(|e| e.1 == listen + 1) {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "dış port duyurulmadı: {:?}",
            seen.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    cfg.upnp_enabled = false;
    m.set_torrent_settings(cfg).unwrap();
    let t0 = Instant::now();
    loop {
        let l = log.lock().unwrap().clone();
        let dels: Vec<_> = l.iter().filter(|e| e.0 == "DeletePortMapping").collect();
        if dels.len() >= 2 {
            assert!(dels.iter().all(|e| e.2 == listen + 1), "{l:?}");
            assert!(dels.iter().any(|e| e.1 == "TCP") && dels.iter().any(|e| e.1 == "UDP"));
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "eşleme silinmedi: {l:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = fs::remove_dir_all(&root);
}

/// Bozuk ve dürüst eş aynı anda: karışık parçalar düşse de dürüst eş engellenmez (akıllı
/// engelleme), indirme biter.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn honest_peer_survives_mixed_corrupt_pieces() {
    let root = tmp("smartban");
    let (src, files) = make_source(&root);
    let (bytes, meta) = create_torrent(&src, &[], Some(32 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let content = Arc::new(concat(&files, &order));
    let ih = hash20(&meta.info_hash);
    let (bad, bad_log) = fake_seeder(ih, content.clone(), meta.piece_length as usize, true).await;
    let (good, good_log) = fake_seeder(ih, content, meta.piece_length as usize, false).await;
    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    add_peer_when_running(&m, r.id, bad).await;
    add_peer_when_running(&m, r.id, good).await;
    let done = wait_for(&m, r.id, 30, "indirme", |t| t.state == TorrentState::Done).await;
    assert!(bad_log.lock().unwrap().requests > 0);
    assert!(good_log.lock().unwrap().requests > 0);
    assert_eq!(done.downloaded_bytes, meta.total_size);
    let _ = fs::remove_dir_all(&root);
}

/// Saf v2 (BEP 52) torrent: dosyalar parça sınırından başlar, parçalar SHA-256 Merkle
/// özetiyle (büyük dosyada parça katmanı, küçük dosyada dosya kökü) doğrulanır.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_pure_v2_torrent_and_rechecks() {
    use akis_core::manager::bencode::parse_torrent;
    use akis_core::manager::bt_extra::create_bep52_torrent;
    let root = tmp("v2");
    let (src, files) = make_source(&root);
    let pl = 64 * 1024usize;
    let bytes = create_bep52_torrent(&src, &[], &[], pl as u64, false).unwrap();
    let meta = parse_torrent(&bytes).unwrap();
    assert!(meta.piece_hashes.is_empty(), "saf v2");
    // a.bin 3 parça, alt/b.bin 2, c.txt (< parça) 1: dosya kökü.
    assert_eq!(meta.piece_count, 6);
    assert_eq!(meta.v2_pieces.len(), 6);
    assert_eq!(meta.v2_pieces.iter().filter(|p| p.whole_file).count(), 1);
    // Eşin gördüğü adres alanı: her dosya parça sınırına hizalı.
    let map: HashMap<&str, &Vec<u8>> = files.iter().map(|(n, d)| (n.as_str(), d)).collect();
    let mut content = Vec::new();
    for (i, f) in meta.files.iter().enumerate() {
        content.extend_from_slice(map[f.rel_path.as_str()]);
        if i + 1 < meta.files.len() {
            content.resize(content.len().div_ceil(pl) * pl, 0);
        }
    }
    let ih = hash20(&meta.info_hash);
    assert_eq!(
        meta.info_hash,
        meta.info_hash_v2.as_deref().unwrap()[..40],
        "eşler SHA-256'nın ilk 20 baytıyla tanır"
    );
    let (good, good_log) = fake_seeder(ih, Arc::new(content), pl, false).await;
    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    add_peer_when_running(&m, r.id, good).await;
    let done = wait_for(&m, r.id, 30, "v2 indirme", |t| {
        t.state == TorrentState::Done
    })
    .await;
    assert!(good_log.lock().unwrap().requests > 0);
    assert_eq!(done.downloaded_bytes, meta.total_size);
    for f in &done.files {
        assert_eq!(f.completed_bytes, f.size, "{}", f.rel_path);
        let got = fs::read(done.file_disk_path(f)).unwrap();
        assert!(
            got == *map[f.rel_path.as_str()],
            "{} içeriği aynı",
            f.rel_path
        );
    }
    // Yeniden denetleme v2 özetleriyle: bozulan dosyanın parçası düşer.
    let b = done
        .files
        .iter()
        .find(|f| f.rel_path == "alt/b.bin")
        .unwrap();
    let path = done.file_disk_path(b);
    let mut d = fs::read(&path).unwrap();
    d[10] ^= 0xFF;
    fs::write(&path, d).unwrap();
    let again = m.recheck_torrent(r.id).unwrap();
    assert_eq!(
        again.pieces_have.iter().filter(|h| !**h).count(),
        1,
        "{:?}",
        again.pieces_have
    );
    assert_eq!(again.downloaded_bytes, meta.total_size - pl as u64);
    let _ = fs::remove_dir_all(&root);
}

/// BEP 47 dolgu dosyası olan (melez torrentlerdeki gibi) torrent: dolgu diske yazılmaz,
/// paylaşan taraf dolgu baytlarını sıfır okur, var olan dosyaların denetimi dolguyla geçer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pad_files_are_never_written_and_are_served_as_zeros() {
    use akis_core::manager::bencode::{BValue, encode_bencode};
    use std::collections::BTreeMap;
    let root = tmp("pad");
    let src = root.join("kaynak/paket");
    fs::create_dir_all(&src).unwrap();
    let pl = 32 * 1024usize;
    let (a, b) = (data(40_000, 7), data(30_000, 8));
    fs::write(src.join("a.bin"), &a).unwrap();
    fs::write(src.join("b.bin"), &b).unwrap();
    let pad_len = 2 * pl - a.len();
    let mut content = a.clone();
    content.resize(2 * pl, 0);
    content.extend_from_slice(&b);
    let pieces: Vec<u8> = content
        .chunks(pl)
        .flat_map(akis_core::manager::bencode::sha1_digest)
        .collect();
    let bs = |s: &str| BValue::Bytes(s.as_bytes().to_vec());
    let file = |len: usize, path: &[&str], attr: Option<&str>| {
        let mut d = BTreeMap::new();
        d.insert(b"length".to_vec(), BValue::Int(len as i64));
        d.insert(
            b"path".to_vec(),
            BValue::List(path.iter().map(|p| bs(p)).collect()),
        );
        if let Some(a) = attr {
            d.insert(b"attr".to_vec(), bs(a));
        }
        BValue::Dict(d)
    };
    let pad_name = pad_len.to_string();
    let mut info = BTreeMap::new();
    info.insert(
        b"files".to_vec(),
        BValue::List(vec![
            file(a.len(), &["a.bin"], None),
            file(pad_len, &[".pad", &pad_name], Some("p")),
            file(b.len(), &["b.bin"], None),
        ]),
    );
    info.insert(b"name".to_vec(), bs("paket"));
    info.insert(b"piece length".to_vec(), BValue::Int(pl as i64));
    info.insert(b"pieces".to_vec(), BValue::Bytes(pieces));
    let (tracker, _seen) = local_tracker().await;
    let mut top = BTreeMap::new();
    top.insert(
        b"announce".to_vec(),
        bs(&format!("http://127.0.0.1:{}/announce", tracker.port())),
    );
    top.insert(b"info".to_vec(), BValue::Dict(info));
    let bytes = encode_bencode(&BValue::Dict(top));

    // A: kaynaktan paylaşır; dolgu diskte yokken denetim geçer.
    let sa = manager(&root.join("kaynak"), local_hooks(true), true);
    let ra = sa
        .add_torrent_bytes(
            &bytes,
            TorrentAddOptions {
                save_dir: Some(root.join("kaynak")),
                use_existing_files: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(ra.state, TorrentState::Seeding, "{:?}", ra.pieces_have);
    let pad = ra.files.iter().find(|f| f.pad).expect("dolgu işaretli");
    assert!(!pad.selected);
    sa.run_torrent_engine();

    // B: indirir; dolgu dosyası oluşmaz.
    let dl = root.join("b");
    fs::create_dir_all(&dl).unwrap();
    let mb = manager(&dl, local_hooks(true), false);
    let rb = mb
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    // Seçimde dolgu istense de seçilmez.
    let all: Vec<usize> = rb.files.iter().map(|f| f.index).collect();
    let rb = mb.set_torrent_files(rb.id, &all).unwrap();
    assert!(rb.files.iter().all(|f| f.selected != f.pad));
    mb.run_torrent_engine();
    let done = wait_for(&mb, rb.id, 30, "dolgulu indirme", |t| {
        t.state == TorrentState::Done
    })
    .await;
    assert!(!dl.join("paket/.pad").exists(), "dolgu klasörü yazılmadı");
    for (name, want) in [("a.bin", &a), ("b.bin", &b)] {
        let f = done.files.iter().find(|f| f.rel_path == name).unwrap();
        assert!(fs::read(done.file_disk_path(f)).unwrap() == *want, "{name}");
    }
    let again = mb.recheck_torrent(rb.id).unwrap();
    assert!(again.pieces_have.iter().all(|h| *h));
    let _ = fs::remove_dir_all(&root);
}

/// İnternetteki gerçek eşlerle deneme; yalnızca elle ve ortam değişkenleriyle çalışır:
/// `AKIS_REAL_TORRENT` (.torrent yolu ya da magnet), `AKIS_REAL_DIR` (kayıt klasörü), `AKIS_REAL_MODE`
/// (`utp`: TCP tamamen kapalı; `both`: ikisi yarışır), `AKIS_REAL_SECS` (varsayılan 60).
/// 50 MB inince ya da süre dolunca torrent dosyalarıyla silinir. Eş adresleri yazılmaz.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "internete çıkar; elle çalıştırılır"]
async fn real_peers_smoke() {
    let (Ok(torrent), Ok(dir)) = (
        std::env::var("AKIS_REAL_TORRENT"),
        std::env::var("AKIS_REAL_DIR"),
    ) else {
        eprintln!("AKIS_REAL_TORRENT ve AKIS_REAL_DIR verilmedi; atlandı");
        return;
    };
    let utp_only = std::env::var("AKIS_REAL_MODE").as_deref() == Ok("utp");
    let secs: u64 = std::env::var("AKIS_REAL_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let dir = PathBuf::from(dir);
    let store = Arc::new(Store::in_memory().unwrap());
    let m = Manager::new(store, dir.clone()).unwrap();
    m.set_bt_hooks(BtHooks {
        tcp_disabled: utp_only,
        ..Default::default()
    });
    m.set_torrent_settings(TorrentSettings {
        public_trackers: Vec::new(),
        // DHT uTP ile aynı UDP soketini kullanır; tracker erişilemezse eşleri o bulur.
        dht_enabled: true,
        incoming_enabled: false,
        upnp_enabled: false,
        utp_enabled: true,
        seed_after_finish: false,
        global_upload_limit_kib: Some(16),
        ..Default::default()
    })
    .unwrap();
    let opts = TorrentAddOptions {
        save_dir: Some(dir.clone()),
        ..Default::default()
    };
    // `magnet:` verilirse üst veri de eşlerden gelir (WebSeed adresleri .torrent'te kalır).
    let r = if torrent.starts_with("magnet:") {
        m.add_magnet(&torrent, opts).unwrap()
    } else {
        m.add_torrent_bytes(&fs::read(&torrent).unwrap(), opts)
            .unwrap()
    };
    m.run_torrent_engine();
    let t0 = Instant::now();
    let mut best = (0usize, 0usize);
    let mut clients = std::collections::BTreeSet::new();
    let mut last_print = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let t = rec(&m, r.id);
        let utp = t.peers.iter().filter(|p| p.transport == "uTP").count();
        let tcp = t.peers.iter().filter(|p| p.transport == "TCP").count();
        if utp + tcp > best.0 + best.1 {
            best = (utp, tcp);
        }
        for p in t.peers.iter().filter(|p| !p.transport.is_empty()) {
            clients.insert(format!(
                "{} ({})",
                p.client.split_whitespace().next().unwrap_or("?"),
                p.transport
            ));
        }
        let done = t.downloaded_bytes >= 50 * 1_000_000 || t0.elapsed().as_secs() >= secs;
        if last_print.elapsed() >= Duration::from_secs(5) || done {
            last_print = Instant::now();
            let down: u64 = t.peers.iter().map(|p| p.down_bps).sum();
            eprintln!(
                "GERCEK {:>3}s  {:>6.1} MB  {:>7.1} KB/s  bağlı uTP {utp} TCP {tcp}  hata {:?}",
                t0.elapsed().as_secs(),
                t.downloaded_bytes as f64 / 1e6,
                down as f64 / 1024.0,
                t.error
            );
        }
        if done {
            for tr in &t.trackers {
                eprintln!(
                    "GERCEK tracker: {} · tohum {:?} · eş {} · hata {:?}",
                    tr.status, tr.seeders, tr.peers, tr.last_error
                );
            }
            if utp_only && t.downloaded_bytes == 0 {
                utp_probe(&t).await;
            }
            eprintln!("GERCEK en çok eş: uTP {} TCP {}", best.0, best.1);
            eprintln!("GERCEK istemciler: {clients:?}");
            if utp_only {
                assert!(
                    t.downloaded_bytes > 0,
                    "uTP ile gerçek eşlerden veri gelmedi"
                );
            }
            break;
        }
    }
    m.delete_torrent(r.id, true).unwrap();
}

/// Teşhis: tracker'ın verdiği eşlere motor dışında doğrudan uTP ile bağlanır; sonuç türlerini sayar.
async fn utp_probe(t: &TorrentRecord) {
    use akis_core::manager::bt_utp::UtpSocket;
    let addrs: Vec<SocketAddr> = t
        .peers
        .iter()
        .filter_map(|p| format!("{}:{}", p.ip, p.port).parse().ok())
        .filter(|a: &SocketAddr| a.is_ipv4())
        .take(30)
        .collect();
    let sock = UtpSocket::bind("0.0.0.0:0".parse().unwrap()).await.unwrap();
    let mut tasks = Vec::new();
    for a in addrs {
        let sock = sock.clone();
        tasks.push(tokio::spawn(async move {
            match tokio::time::timeout(Duration::from_secs(8), sock.connect(a)).await {
                Err(_) => "zaman aşımı".to_string(),
                Ok(Err(e)) => format!("hata: {e}"),
                Ok(Ok(_)) => "bağlandı".to_string(),
            }
        }));
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for t in tasks {
        *counts.entry(t.await.unwrap()).or_default() += 1;
    }
    eprintln!("GERCEK doğrudan uTP denemesi: {counts:?}");
}

/// Listedeki eşlerin çoğu yanıt vermiyor: her biri 10 sn yer tutar, sağlam eş sırada beklememeli.
/// Yeni eklenen torrent motorun saniyelik turunu da beklemez.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dead_peers_do_not_hold_back_the_good_one() {
    let f = support::fixture("bt-olu");
    let root = f.path();
    let (src, files) = make_source(root);
    let (bytes, meta) = create_torrent(&src, &[], Some(16 * 1024), false, None).unwrap();
    let order: Vec<String> = meta.files.iter().map(|f| f.rel_path.clone()).collect();
    let content = Arc::new(concat(&files, &order));
    let ih = hash20(&meta.info_hash);
    let (good, _) = fake_seeder(ih, content, meta.piece_length as usize, false).await;
    let mut silent = Vec::new();
    for _ in 0..30 {
        silent.push(TcpListener::bind("127.0.0.1:0").await.unwrap());
    }
    let dl = root.join("indirilen");
    fs::create_dir_all(&dl).unwrap();
    let m = manager(&dl, local_hooks(true), false);
    m.run_torrent_engine();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let t0 = Instant::now();
    let r = m
        .add_torrent_bytes(&bytes, TorrentAddOptions::default())
        .unwrap();
    add_peer_when_running(&m, r.id, silent[0].local_addr().unwrap()).await;
    assert!(
        t0.elapsed() < Duration::from_millis(600),
        "{:?}",
        t0.elapsed()
    );
    for l in &silent[1..] {
        m.add_torrent_peer(r.id, l.local_addr().unwrap()).unwrap();
    }
    m.add_torrent_peer(r.id, good).unwrap();
    // Aynı anda 8 eş denenirken sağlam olana ancak ~30 sn sonra sıra geliyordu.
    wait_for(&m, r.id, 16, "ölü eşlerin arkasındaki eş", |t| {
        t.state == TorrentState::Done
    })
    .await;
}
