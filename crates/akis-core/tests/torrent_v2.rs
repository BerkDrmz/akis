//! BitTorrent v2 (BEP 52) magnet'leri ve WebSeed, yalnızca 127.0.0.1'de. Paylaşıcı motorun kodunu
//! kullanmaz: iletiler elle çerçevelenir, özet ağacı tanımdan (yapraktan köke) hesaplanır.

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akis_core::manager::bencode::{parse_magnet, parse_torrent};
use akis_core::manager::bt_engine::BtHooks;
use akis_core::manager::bt_extra::create_bep52_torrent;
use akis_core::manager::torrent::{
    TorrentAddOptions, TorrentRecord, TorrentSettings, TorrentState,
};
use akis_core::{Manager, Store};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const BLOCK: usize = 16 * 1024;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-v2-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn data(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

fn manager(dir: &Path, seed: bool) -> Arc<Manager> {
    fs::create_dir_all(dir).unwrap();
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.set_bt_hooks(BtHooks {
        allow_loopback: true,
        listen: Some("127.0.0.1:0".parse().unwrap()),
        ..Default::default()
    });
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

async fn add_peer(m: &Manager, id: u64, a: SocketAddr) {
    let t0 = Instant::now();
    while m.add_torrent_peer(id, a).is_err() {
        assert!(t0.elapsed() < Duration::from_secs(10), "torrent başlamadı");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_done(m: &Manager, id: u64, secs: u64) -> TorrentRecord {
    let t0 = Instant::now();
    loop {
        let r = m.list_torrents().into_iter().find(|t| t.id == id).unwrap();
        if r.state == TorrentState::Done {
            return r;
        }
        assert!(
            r.state != TorrentState::Error && t0.elapsed() < Duration::from_secs(secs),
            "bitmedi: {:?} {:?}, {} parça, {}/{} bayt, {} eş",
            r.state,
            r.error,
            r.piece_count,
            r.downloaded_bytes,
            r.total_size,
            r.peers.len()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Klasör: 600 parçalık dosya (iki özet isteği + kanıt), 3 parçalık dosya ve tek parçalık dosya.
fn source(root: &Path) -> (PathBuf, HashMap<String, Vec<u8>>) {
    let dir = root.join("kaynak/film");
    fs::create_dir_all(dir.join("alt")).unwrap();
    let files = HashMap::from([
        ("a.mkv".to_string(), data(599 * BLOCK + 77, 1)),
        ("alt/b.srt".to_string(), data(2 * BLOCK + 1, 2)),
        ("c.txt".to_string(), data(900, 3)),
    ]);
    for (n, d) in &files {
        fs::write(dir.join(n), d).unwrap();
    }
    (dir, files)
}

fn assert_same(done: &TorrentRecord, files: &HashMap<String, Vec<u8>>) {
    for f in &done.files {
        let got = fs::read(done.file_disk_path(f)).unwrap();
        assert!(got == files[&f.rel_path], "{} içeriği farklı", f.rel_path);
    }
}

// ---------------------------------------------------------------------------
// Bağımsız paylaşıcı
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Hashes {
    Good,
    Corrupt,
    Reject,
}

struct Seed {
    /// Kabul edilen el sıkışma özetleri.
    ids: Vec<[u8; 20]>,
    info: Vec<u8>,
    /// Parça adres alanı (dosyalar parça sınırına hizalı).
    content: Vec<u8>,
    piece: usize,
    /// Dosya kökü → bütün katmanlar (0: yapraklar).
    trees: HashMap<[u8; 32], Vec<Vec<[u8; 32]>>>,
    mode: Hashes,
}

#[derive(Default)]
struct Log {
    hash_requests: usize,
    blocks: usize,
    /// Kabul edilen el sıkışmalar: (özet, v2 biti).
    ids: Vec<([u8; 20], bool)>,
}

/// BEP 52 tanımı: 16 KiB yapraklar, eksikler sıfır, ikinin kuvvetine doldurulmuş ağaç.
fn full_tree(d: &[u8]) -> Vec<Vec<[u8; 32]>> {
    let mut level: Vec<[u8; 32]> = d.chunks(BLOCK).map(|c| Sha256::digest(c).into()).collect();
    level.resize(level.len().next_power_of_two(), [0; 32]);
    let mut out = vec![level];
    while out.last().unwrap().len() > 1 {
        let next = out
            .last()
            .unwrap()
            .chunks(2)
            .map(|p| Sha256::digest(p.concat()).into())
            .collect();
        out.push(next);
    }
    out
}

fn raw_info(torrent: &[u8]) -> Vec<u8> {
    let i = torrent.windows(7).position(|w| w == b"4:infod").unwrap() + 6;
    // `info`, üst sözlükte son anahtar ya da ardından yalnızca `piece layers` / `url-list` gelir.
    let rest = &torrent[i..];
    let end = rest
        .windows(15)
        .position(|w| w == b"12:piece layers")
        .unwrap_or(rest.len() - 1);
    rest[..end].to_vec()
}

fn seed_for(torrent: &[u8], files: &HashMap<String, Vec<u8>>, mode: Hashes) -> Seed {
    let meta = parse_torrent(torrent).unwrap();
    let piece = meta.piece_length as usize;
    let mut content = Vec::new();
    let mut trees = HashMap::new();
    for f in &meta.files {
        content.resize(content.len().div_ceil(piece) * piece, 0);
        let d = &files[&f.rel_path];
        content.extend_from_slice(d);
        let t = full_tree(d);
        trees.insert(t.last().unwrap()[0], t);
    }
    let info = raw_info(torrent);
    let v2: [u8; 32] = Sha256::digest(&info).into();
    assert_eq!(hex::encode(v2), meta.info_hash_v2.unwrap(), "info kesiti");
    Seed {
        ids: vec![v2[..20].try_into().unwrap()],
        info,
        content,
        piece,
        trees,
        mode,
    }
}

async fn start(seed: Seed) -> (SocketAddr, Arc<Mutex<Log>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let log = Arc::new(Mutex::new(Log::default()));
    let (seed, log2) = (Arc::new(seed), log.clone());
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(serve(s, seed.clone(), log2.clone()));
        }
    });
    (addr, log)
}

fn frame(id: u8, body: &[u8]) -> Vec<u8> {
    let mut out = (1 + body.len() as u32).to_be_bytes().to_vec();
    out.push(id);
    out.extend_from_slice(body);
    out
}

async fn serve(mut s: TcpStream, seed: Arc<Seed>, log: Arc<Mutex<Log>>) -> std::io::Result<()> {
    let mut hs = [0u8; 68];
    s.read_exact(&mut hs).await?;
    let id: [u8; 20] = hs[28..48].try_into().unwrap();
    if !seed.ids.contains(&id) {
        return Ok(());
    }
    log.lock().unwrap().ids.push((id, hs[27] & 0x10 != 0));
    let mut ours = b"\x13BitTorrent protocol\0\0\0\0\0\x10\0\x10".to_vec();
    ours.extend_from_slice(&id);
    ours.extend_from_slice(b"-TS0002-abcdefghijkl");
    let ext = format!(
        "\0d1:md11:ut_metadatai9ee13:metadata_sizei{}ee",
        seed.info.len()
    );
    ours.extend(frame(20, ext.as_bytes()));
    let n = seed.content.len().div_ceil(seed.piece);
    let mut bits = vec![0u8; n.div_ceil(8)];
    (0..n).for_each(|i| bits[i / 8] |= 0x80 >> (i % 8));
    ours.extend(frame(5, &bits));
    s.write_all(&ours).await?;
    let mut their_meta = 0u8;
    loop {
        let len = s.read_u32().await? as usize;
        if len == 0 {
            continue;
        }
        let mut b = vec![0u8; len];
        s.read_exact(&mut b).await?;
        let int = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        match b[0] {
            2 => s.write_all(&frame(1, &[])).await?,
            6 => {
                log.lock().unwrap().blocks += 1;
                let at = int(1) * seed.piece + int(5);
                let mut out = b[1..9].to_vec();
                out.extend_from_slice(&seed.content[at..at + int(9)]);
                s.write_all(&frame(7, &out)).await?;
            }
            20 if b[1] == 0 => {
                let t = String::from_utf8_lossy(&b).into_owned();
                let i = t.find("11:ut_metadatai").unwrap() + 15;
                their_meta = t[i..].split('e').next().unwrap().parse().unwrap();
            }
            20 if b[1] == 9 => {
                let t = String::from_utf8_lossy(&b).into_owned();
                let i = t.find("5:piecei").unwrap() + 8;
                let k: usize = t[i..].split('e').next().unwrap().parse().unwrap();
                let part = seed.info.chunks(BLOCK).nth(k).unwrap();
                let mut out = vec![their_meta];
                out.extend_from_slice(
                    format!(
                        "d8:msg_typei1e5:piecei{k}e10:total_sizei{}ee",
                        seed.info.len()
                    )
                    .as_bytes(),
                );
                out.extend_from_slice(part);
                s.write_all(&frame(20, &out)).await?;
            }
            21 => {
                assert_eq!(b.len(), 49);
                log.lock().unwrap().hash_requests += 1;
                if seed.mode == Hashes::Reject {
                    s.write_all(&frame(23, &b[1..])).await?;
                    continue;
                }
                let root: [u8; 32] = b[1..33].try_into().unwrap();
                let (base, index, length, proof) = (int(33), int(37), int(41), int(45));
                assert!((2..=512).contains(&length) && length.is_power_of_two());
                assert_eq!(index % length, 0);
                let tree = &seed.trees[&root];
                let mut out = b[1..].to_vec();
                let mut list = tree[base][index..index + length].to_vec();
                // Kanıt katmanları: base+1'den başlayarak `proof` katman; istenen özetlerin
                // tamamını kapsadığı katmanlar atlanır.
                for layer in base + 1..=base + proof {
                    let span = length >> (layer - base);
                    if span <= 1 {
                        list.push(tree[layer][(index >> (layer - base)) ^ 1]);
                    }
                }
                if seed.mode == Hashes::Corrupt {
                    list[1][0] ^= 1;
                }
                list.iter().for_each(|h| out.extend_from_slice(h));
                s.write_all(&frame(22, &out)).await?;
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------

/// Saf v2 magnet'i: üst veri SHA-256 ile, parça katmanları dosya köküyle doğrulanır. Reddeden ve
/// bozuk özet gönderen eşler indirmeyi durdurmaz.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_magnet_fetches_piece_layers_from_an_independent_peer() {
    let root = tmp("magnet");
    let (dir, files) = source(&root);
    let torrent = create_bep52_torrent(&dir, &[], &[], BLOCK as u64, false).unwrap();
    let meta = parse_torrent(&torrent).unwrap();
    let (no, no_log) = start(seed_for(&torrent, &files, Hashes::Reject)).await;
    let (bad, bad_log) = start(seed_for(&torrent, &files, Hashes::Corrupt)).await;
    let (good, good_log) = start(seed_for(&torrent, &files, Hashes::Good)).await;

    let m = manager(&root.join("inen"), false);
    let v2 = meta.info_hash_v2.clone().unwrap();
    let r = m
        .add_magnet(
            &format!("magnet:?xt=urn:btmh:1220{v2}"),
            TorrentAddOptions::default(),
        )
        .unwrap();
    m.run_torrent_engine();
    add_peer(&m, r.id, no).await;
    add_peer(&m, r.id, bad).await;
    let t0 = Instant::now();
    while no_log.lock().unwrap().hash_requests == 0 || bad_log.lock().unwrap().hash_requests == 0 {
        assert!(t0.elapsed() < Duration::from_secs(20), "özet istenmedi");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    add_peer(&m, r.id, good).await;
    let done = wait_done(&m, r.id, 40).await;
    assert_eq!(done.name, "film");
    assert_eq!(done.info_hash_v2.as_deref(), Some(v2.as_str()));
    assert_eq!(done.downloaded_bytes, meta.total_size);
    assert_same(&done, &files);
    let g = good_log.lock().unwrap();
    assert_eq!(g.hash_requests, 3, "600 parça iki istek, 3 parça bir istek");
    assert!(g.ids.iter().all(|i| i.1), "v2 biti bildirildi");
    drop(g);
    let _ = fs::remove_dir_all(&root);
}

/// İki Akış: paylaşanın kendi ürettiği magnet, katmanlar Akış'ın yanıtıyla.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn akis_serves_piece_layers_to_akis() {
    let root = tmp("iki");
    let (dir, files) = source(&root);
    let torrent = create_bep52_torrent(&dir, &[], &[], BLOCK as u64, false).unwrap();
    let a = manager(&root.join("kaynak"), true);
    let ra = a
        .add_torrent_bytes(
            &torrent,
            TorrentAddOptions {
                save_dir: Some(root.join("kaynak")),
                use_existing_files: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(ra.state, TorrentState::Seeding);
    a.run_torrent_engine();
    let uri = ra.magnet_uri();
    assert!(
        uri.contains("urn:btmh:1220") && !uri.contains("btih"),
        "{uri}"
    );

    let b = manager(&root.join("b"), false);
    let rb = b.add_magnet(&uri, TorrentAddOptions::default()).unwrap();
    b.run_torrent_engine();
    let t0 = Instant::now();
    let addr = loop {
        if let Some(x) = a.torrent_listen_addr() {
            break x;
        }
        assert!(t0.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    add_peer(&b, rb.id, addr).await;
    let done = wait_done(&b, rb.id, 40).await;
    assert_same(&done, &files);
    let _ = fs::remove_dir_all(&root);
}

/// Melez torrentin yalnızca `btmh` taşıyan magnet'i: üst veri v2 ağından gelir, indirme v1
/// özetleriyle v1 ağında sürer; bilinen eşler taşınır.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hybrid_magnet_with_only_the_v2_hash_moves_to_the_v1_swarm() {
    let root = tmp("melez");
    let d = data(5 * BLOCK + 9, 7);
    let src = root.join("tek.bin");
    fs::write(&src, &d).unwrap();
    let files = HashMap::from([("tek.bin".to_string(), d)]);
    let torrent = create_bep52_torrent(&src, &[], &[], BLOCK as u64, true).unwrap();
    let meta = parse_torrent(&torrent).unwrap();
    let v1: [u8; 20] = hex::decode(&meta.info_hash).unwrap().try_into().unwrap();
    let mut seed = seed_for(&torrent, &files, Hashes::Good);
    seed.ids.push(v1);
    let (peer, log) = start(seed).await;

    let m = manager(&root.join("inen"), false);
    let v2 = meta.info_hash_v2.clone().unwrap();
    let magnet = format!("magnet:?xt=urn:btmh:1220{v2}");
    let r = m.add_magnet(&magnet, TorrentAddOptions::default()).unwrap();
    m.run_torrent_engine();
    add_peer(&m, r.id, peer).await;
    let done = wait_done(&m, r.id, 40).await;
    assert_eq!(done.info_hash, meta.info_hash);
    assert_same(&done, &files);
    let uri = done.magnet_uri();
    let back = parse_magnet(&uri).unwrap();
    assert_eq!(back.info_hash, meta.info_hash, "{uri}");
    assert_eq!(back.info_hash_v2, Some(v2));
    {
        let l = log.lock().unwrap();
        assert_eq!(l.hash_requests, 0, "v1 özetleri zaten üst veride");
        assert!(l.ids.contains(&(v1, false)) && l.blocks > 0);
    }
    // Aynı torrent yeniden eklenmez.
    let again = m.add_magnet(&magnet, TorrentAddOptions::default()).unwrap();
    assert_eq!(again.id, r.id);
    let _ = fs::remove_dir_all(&root);
}

/// Range destekleyen küçük dosya sunucusu: `/<ad>/<göreli yol>`.
async fn web_server(files: HashMap<String, Vec<u8>>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let files = Arc::new(files);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let files = files.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(s.read_u8().await?);
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let path = head.split(' ').nth(1).unwrap();
                let Some(body) = files.get(path) else {
                    let none =
                        "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                    return s.write_all(none.as_bytes()).await;
                };
                let range = head.split("range: bytes=").nth(1).unwrap();
                let (a, b) = range.lines().next().unwrap().split_once('-').unwrap();
                let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                let out = format!(
                    "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\ncontent-range: bytes {a}-{b}/{}\r\nconnection: close\r\n\r\n",
                    b - a + 1,
                    body.len()
                );
                s.write_all(out.as_bytes()).await?;
                s.write_all(&body[a..=b]).await
            });
        }
    });
    addr
}

/// Saf v2 torrent yalnızca web sunucusundan iner (dosyalar parça sınırından başlar).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v2_torrent_downloads_from_a_web_seed() {
    let root = tmp("web");
    let (dir, files) = source(&root);
    let torrent = create_bep52_torrent(&dir, &[], &[], 4 * BLOCK as u64, false).unwrap();
    let served = files
        .iter()
        .map(|(n, d)| (format!("/film/{n}"), d.clone()))
        .collect();
    let url = format!("http://{}/", web_server(served).await);
    let mut with_url = format!("d8:url-list{}:{url}", url.len()).into_bytes();
    with_url.extend_from_slice(&torrent[1..]);

    let m = manager(&root.join("inen"), false);
    let r = m
        .add_torrent_bytes(&with_url, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    let done = wait_done(&m, r.id, 40).await;
    assert_eq!(done.downloaded_bytes, done.total_size);
    assert_same(&done, &files);
    let _ = fs::remove_dir_all(&root);
}

/// Dolgu dosyaları (BEP 47) web sunucusunda bulunmaz: istenmez, sıfır sayılır; sunucu bırakılmaz.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pad_files_are_not_requested_from_the_web_seed() {
    let root = tmp("dolgu");
    let (a, b) = (data(BLOCK + 100, 4), data(3 * BLOCK, 5));
    let pad = BLOCK - 100;
    let mut all = a.clone();
    all.resize(all.len() + pad, 0);
    all.extend_from_slice(&b);
    let mut info = format!(
        "d5:filesld6:lengthi{}e4:pathl1:aeed4:attr1:p6:lengthi{pad}e4:pathl4:.pad5:16284eed6:lengthi{}e4:pathl1:beee4:name4:film12:piece lengthi{BLOCK}e6:pieces{}:",
        a.len(),
        b.len(),
        all.len().div_ceil(BLOCK) * 20
    )
    .into_bytes();
    for c in all.chunks(BLOCK) {
        info.extend_from_slice(&akis_core::manager::bencode::sha1_digest(c));
    }
    info.push(b'e');
    let files = HashMap::from([("a".to_string(), a), ("b".to_string(), b)]);
    let served = files
        .iter()
        .map(|(n, d)| (format!("/film/{n}"), d.clone()))
        .collect();
    let url = format!("http://{}/", web_server(served).await);
    let mut torrent = b"d4:info".to_vec();
    torrent.extend_from_slice(&info);
    torrent.extend_from_slice(format!("8:url-list{}:{url}e", url.len()).as_bytes());

    let m = manager(&root.join("inen"), false);
    let r = m
        .add_torrent_bytes(&torrent, TorrentAddOptions::default())
        .unwrap();
    m.run_torrent_engine();
    let mut done = wait_done(&m, r.id, 20).await;
    done.files.retain(|f| !f.pad);
    assert_eq!(done.files.len(), 2);
    assert_same(&done, &files);
    let _ = fs::remove_dir_all(&root);
}

/// İnternetteki gerçek eşlerden v2 magnet'i; yalnızca elle ve ortam değişkenleriyle çalışır:
/// `AKIS_REAL_MAGNET`, `AKIS_REAL_DIR` (kayıt klasörü), `AKIS_REAL_FILES` (dosya sıraları, `2,9`),
/// `AKIS_REAL_SECS` (varsayılan 90). Dosya listesi gelene kadar hız 512 KB/sn ile sınırlıdır.
/// Dosyalar bağımsız denetim için bırakılır; eş adresleri yazılmaz.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "internete çıkar; elle çalıştırılır"]
async fn real_v2_magnet_smoke() {
    use akis_core::manager::throttle::ThrottleConfig;
    let env = |k: &str| std::env::var(k).ok();
    let (Some(magnet), Some(dir)) = (env("AKIS_REAL_MAGNET"), env("AKIS_REAL_DIR")) else {
        eprintln!("AKIS_REAL_MAGNET ve AKIS_REAL_DIR verilmedi; atlandı");
        return;
    };
    let pick: Vec<usize> = env("AKIS_REAL_FILES")
        .expect("AKIS_REAL_FILES")
        .split(',')
        .map(|n| n.trim().parse().unwrap())
        .collect();
    let secs = env("AKIS_REAL_SECS").map_or(90, |s| s.parse().unwrap());
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), PathBuf::from(dir)).unwrap();
    m.set_torrent_settings(TorrentSettings {
        public_trackers: Vec::new(),
        dht_enabled: true,
        incoming_enabled: false,
        upnp_enabled: false,
        seed_after_finish: false,
        global_upload_limit_kib: Some(16),
        ..Default::default()
    })
    .unwrap();
    let limit = |bps: u64| {
        m.set_throttle_config(ThrottleConfig {
            enabled: bps > 0,
            global_bps: bps,
            ..Default::default()
        })
        .unwrap()
    };
    limit(512 * 1024);
    let id = m
        .add_magnet(&magnet, TorrentAddOptions::default())
        .unwrap()
        .id;
    m.run_torrent_engine();
    let t0 = Instant::now();
    let mut clients = std::collections::BTreeSet::new();
    let mut listed = false;
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let r = m.list_torrents().into_iter().find(|t| t.id == id).unwrap();
        for p in r.peers.iter().filter(|p| !p.transport.is_empty()) {
            clients.insert(format!("{} ({})", p.client, p.transport));
        }
        if !listed && r.piece_count > 0 {
            listed = true;
            m.set_torrent_files(id, &pick).unwrap();
            eprintln!(
                "GERCEK {:.1}s: üst veri ve katmanlar tamam, {} dosya, {} parça",
                t0.elapsed().as_secs_f32(),
                r.files.len(),
                r.piece_count
            );
            tokio::time::sleep(Duration::from_secs(4)).await;
            limit(0);
        }
        let done = r.state == TorrentState::Done;
        if done || r.state == TorrentState::Error || t0.elapsed().as_secs() >= secs {
            eprintln!(
                "GERCEK {:.1}s: {:?} {:?}, {} bayt, istemciler {clients:?}",
                t0.elapsed().as_secs_f32(),
                r.state,
                r.error,
                r.downloaded_bytes
            );
            assert!(done, "bitmedi");
            break;
        }
    }
}

/// Bu bilgisayardaki gerçek bir istemciyle (ör. libtorrent) büyük v2 dosyaları; elle çalışır.
/// İndirme: `AKIS_REAL_MAGNET`, `AKIS_REAL_DIR`, `AKIS_REAL_PEER` (`127.0.0.1:port`).
/// Paylaşma: `AKIS_REAL_TORRENT`, `AKIS_REAL_DIR` (içeriğin klasörü), `AKIS_REAL_SECS`; dinlenen
/// adres `DINLENEN` satırında yazılır.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "yanında gerçek istemci ister; elle çalıştırılır"]
async fn real_client_big_v2() {
    let env = |k: &str| std::env::var(k).ok();
    let Some(dir) = env("AKIS_REAL_DIR").map(PathBuf::from) else {
        eprintln!("AKIS_REAL_DIR verilmedi; atlandı");
        return;
    };
    let t0 = Instant::now();
    if let Some(torrent) = env("AKIS_REAL_TORRENT") {
        let m = manager(&dir, true);
        let r = m
            .add_torrent_bytes(
                &fs::read(torrent).unwrap(),
                TorrentAddOptions {
                    save_dir: Some(dir.clone()),
                    use_existing_files: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(r.state, TorrentState::Seeding);
        m.run_torrent_engine();
        while m.torrent_listen_addr().is_none() {
            assert!(t0.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        eprintln!("DINLENEN {}", m.torrent_listen_addr().unwrap());
        let secs = env("AKIS_REAL_SECS").map_or(30, |s| s.parse().unwrap());
        tokio::time::sleep(Duration::from_secs(secs)).await;
        return;
    }
    let m = manager(&dir, false);
    let magnet = env("AKIS_REAL_MAGNET").expect("AKIS_REAL_MAGNET");
    let peer = env("AKIS_REAL_PEER").expect("AKIS_REAL_PEER");
    let id = m
        .add_magnet(&magnet, TorrentAddOptions::default())
        .unwrap()
        .id;
    m.run_torrent_engine();
    add_peer(&m, id, peer.parse().unwrap()).await;
    let done = wait_done(&m, id, 60).await;
    eprintln!(
        "GERCEK {:.1}s: {} parça, {} bayt",
        t0.elapsed().as_secs_f32(),
        done.piece_count,
        done.downloaded_bytes
    );
}

/// Uydurma boyutlu torrent parça haritası için dev bellek ayırtmaz.
#[test]
fn absurd_v1_size_is_refused() {
    let t = b"d4:infod6:lengthi4611686018427387904e4:name1:a12:piece lengthi16384e6:pieces0:ee";
    let e = parse_torrent(t).unwrap_err();
    assert!(e.contains("gerçekçi"), "{e}");
}

/// Uydurma parça boyutu da (v1'de parça arabelleği, v2'de dolgu özeti) dev bellek ayırtmaz.
#[test]
fn absurd_piece_length_is_refused() {
    let v1 = "d4:infod6:lengthi1125899906842624e4:name1:a12:piece lengthi1125899906842624e\
        6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
    let v2 = "d4:infod9:file treed1:ad0:d6:lengthi2251799813685248e\
        11:pieces root32:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaeee12:meta versioni2e4:name1:a\
        12:piece lengthi1125899906842624eee";
    for t in [v1, v2] {
        let e = parse_torrent(t.as_bytes()).unwrap_err();
        assert!(e.contains("parça boyutu gerçekçi"), "{e}");
    }
}
