//! BitTorrent v2 (BEP 52) özet değişimi: magnet'ten gelen üst veride bulunmayan parça
//! katmanlarını eşlerden isteme, dosyanın köküne göre doğrulama ve başkalarının isteğini
//! yanıtlama. Burada yalnızca hesap ve toplama durumu var; ağ `bt_engine.rs`'te.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::bencode::{BValue, MAX_TORRENT_BYTES, decode_bencode, encode_bencode};
use super::bt_extra::{BEP52_BLOCK_SIZE, merkle_root_from_leaves, walk_file_tree};

pub type Hash = [u8; 32];

/// Tek istekte en çok bu kadar özet (BEP 52: 512'yi aşmamalı).
const MAX_HASHES: u32 = 512;
/// Eş başına yolda bekleyen istek ve özet sınırı (binlerce küçük dosyada tek tek beklenmesin,
/// büyük dosyada yavaş eş boğulmasın).
const PER_PEER: usize = 64;
const PER_PEER_HASHES: u32 = 4 * MAX_HASHES;
/// Yanıt gelmezse istek başka eşe bırakılır.
const ASK_TIMEOUT: Duration = Duration::from_secs(10);

/// `hash request` / `hashes` / `hash reject` iletilerinin ortak başlığı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HashReq {
    pub root: Hash,
    pub base: u32,
    pub index: u32,
    pub length: u32,
    pub proof: u32,
}

impl HashReq {
    /// Başlıktan sonra gelmesi gereken kanıt özeti sayısı: ilk `log2(length) - 1` kanıt katmanı
    /// istenen özetlerden hesaplanabildiği için gönderilmez.
    fn uncles(&self) -> usize {
        (self.proof + 1).saturating_sub(self.length.trailing_zeros()) as usize
    }
}

fn parent(a: &Hash, b: &Hash) -> Hash {
    let mut h = Sha256::new();
    h.update(a);
    h.update(b);
    h.finalize().into()
}

/// Parça katmanının yaprakların kaç kat üstünde olduğu.
fn piece_base(piece_len: u64) -> u32 {
    (piece_len / BEP52_BLOCK_SIZE as u64).max(1).ilog2()
}

/// Bir dosyanın parça katmanından köke kadar bütün ağacı (paylaşırken istekleri yanıtlar).
#[derive(Debug)]
pub struct LayerTree {
    base: u32,
    /// `levels[0]` ikinin kuvvetine doldurulmuş parça katmanı, sonuncusu kök.
    levels: Vec<Vec<Hash>>,
}

impl LayerTree {
    pub fn new(layer: &[Hash], piece_len: u64) -> Self {
        let blocks = (piece_len as usize / BEP52_BLOCK_SIZE).max(1);
        let pad = merkle_root_from_leaves(vec![[0; 32]; blocks]);
        let mut first = layer.to_vec();
        first.resize(layer.len().next_power_of_two(), pad);
        let mut levels = vec![first];
        while levels[levels.len() - 1].len() > 1 {
            let (pairs, _) = levels[levels.len() - 1].as_chunks::<2>();
            levels.push(pairs.iter().map(|[a, b]| parent(a, b)).collect());
        }
        Self {
            base: piece_base(piece_len),
            levels,
        }
    }

    pub fn root(&self) -> Hash {
        self.levels[self.levels.len() - 1][0]
    }

    /// İsteğin yanıtı: istenen özetler, ardından köke doğru kanıtlar. Parça katmanı dışındaki
    /// ya da ağacın dışına taşan istek yanıtlanmaz (`None`: reddedilir).
    /// BEP 52 en az iki özet der; libtorrent sondaki tek parçanın özetini tek başına istediği ve
    /// kendisi de yanıtladığı için tek özet kabul edilir.
    pub fn answer(&self, r: &HashReq) -> Option<Vec<Hash>> {
        let height = self.levels.len() as u32 - 1;
        if r.base != self.base
            || !(1..=MAX_HASHES).contains(&r.length)
            || !r.length.is_power_of_two()
            || !r.index.is_multiple_of(r.length)
            || r.proof >= height.max(1)
        {
            return None;
        }
        let (a, n) = (r.index as usize, r.length as usize);
        let mut out = self.levels[0].get(a..a.checked_add(n)?)?.to_vec();
        let skip = r.length.trailing_zeros() as usize;
        let mut at = a >> skip;
        for level in self.levels.iter().skip(skip).take(r.uncles()) {
            out.push(*level.get(at ^ 1)?);
            at >>= 1;
        }
        Some(out)
    }
}

/// Eşin yanıtı dosyanın köküne ulaşıyor mu? (`height`: parça katmanından köke kat sayısı.)
fn proves(r: &HashReq, hashes: &[Hash], height: u32) -> bool {
    let n = r.length as usize;
    if hashes.len() != n + r.uncles()
        || r.length.trailing_zeros() as usize + r.uncles() != height as usize
    {
        return false;
    }
    let mut node = merkle_root_from_leaves(hashes[..n].to_vec());
    let mut at = r.index / r.length;
    for u in &hashes[n..] {
        node = if at & 1 == 0 {
            parent(&node, u)
        } else {
            parent(u, &node)
        };
        at >>= 1;
    }
    node == r.root
}

#[derive(Debug)]
struct Chunk {
    req: HashReq,
    height: u32,
    got: Option<Vec<Hash>>,
}

#[derive(Debug)]
struct FileLayer {
    root: Hash,
    /// Katmandaki gerçek (dolgu olmayan) özet sayısı.
    count: usize,
    chunks: std::ops::Range<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// Bu eşten böyle bir şey istenmemişti; yok sayılır.
    Unasked,
    /// Kökle uyuşmuyor: eş bozuk veri gönderdi.
    Bad,
    Stored,
    /// Bütün katmanlar tamam.
    Complete,
}

/// Magnet'ten gelen saf v2 üst verisinin eksik parça katmanlarını toplar.
#[derive(Debug)]
pub struct LayerFetch {
    info: Vec<u8>,
    files: Vec<FileLayer>,
    chunks: Vec<Chunk>,
    /// (dosya kökü, ilk özet) → parça sırası.
    by_key: HashMap<(Hash, u32), usize>,
    /// Bundan önceki parçaların hepsi geldi.
    cursor: usize,
    left: usize,
    /// Parça sırası → (istenen eş, ne zaman).
    asked: HashMap<usize, (u64, Instant)>,
}

impl LayerFetch {
    /// Katman gerektiren (bir parçadan büyük) dosyaların listesi. Hiçbiri yoksa `None`.
    pub fn new(info: Vec<u8>) -> Result<Option<Self>, String> {
        let v = decode_bencode(&info)?;
        let piece_len = v
            .get("piece length")
            .and_then(BValue::as_i64)
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| n.is_power_of_two() && *n >= BEP52_BLOCK_SIZE as u64)
            .ok_or("Geçersiz parça boyutu")?;
        let tree = v
            .get("file tree")
            .and_then(BValue::as_dict)
            .ok_or("Torrent `file tree` eksik")?;
        let mut list = Vec::new();
        walk_file_tree(tree, &mut Vec::new(), &mut list)?;
        let base = piece_base(piece_len);
        let (mut files, mut chunks): (Vec<FileLayer>, Vec<Chunk>) = (Vec::new(), Vec::new());
        let mut total = 0u64;
        let mut seen = HashSet::new();
        for f in list.iter().filter(|f| f.size > piece_len) {
            let root: Hash = f
                .pieces_root_hex
                .as_deref()
                .and_then(|h| hex::decode(h).ok())
                .and_then(|b| b.try_into().ok())
                .ok_or("v2 torrentte dosyanın `pieces root`'u yok.")?;
            // İçeriği aynı dosyaların katmanı da aynıdır.
            if !seen.insert(root) {
                continue;
            }
            let count = f.size.div_ceil(piece_len);
            total = total.saturating_add(count);
            if total.saturating_mul(32) > MAX_TORRENT_BYTES as u64 {
                return Err("Torrentin parça özetleri 10 MB üst sınırından büyük.".into());
            }
            let width = (count as u32).next_power_of_two();
            let height = width.trailing_zeros();
            let length = width.min(MAX_HASHES);
            let first = chunks.len();
            // Tümüyle dolgu olan bölümler istenmez.
            for index in (0..count as u32).step_by(length as usize) {
                chunks.push(Chunk {
                    req: HashReq {
                        root,
                        base,
                        index,
                        length,
                        proof: height - 1,
                    },
                    height,
                    got: None,
                });
            }
            files.push(FileLayer {
                root,
                count: count as usize,
                chunks: first..chunks.len(),
            });
        }
        Ok((!files.is_empty()).then(|| Self {
            info,
            files,
            by_key: chunks
                .iter()
                .enumerate()
                .map(|(i, c)| ((c.req.root, c.req.index), i))
                .collect(),
            cursor: 0,
            left: chunks.len(),
            chunks,
            asked: HashMap::new(),
        }))
    }

    /// Bu eşe gönderilecek yeni istekler. İkinci değer: eş eski isteğini yanıtsız bıraktı.
    pub fn next_requests(&mut self, peer: u64, now: Instant) -> (Vec<HashReq>, bool) {
        let before = self.asked.len();
        self.asked
            .retain(|_, (k, t)| *k != peer || now.duration_since(*t) < ASK_TIMEOUT);
        if self.asked.len() < before {
            return (Vec::new(), true);
        }
        let (mut reqs, mut waiting) = (0, 0);
        for (i, _) in self.asked.iter().filter(|(_, a)| a.0 == peer) {
            reqs += 1;
            waiting += self.chunks[*i].req.length;
        }
        while self
            .chunks
            .get(self.cursor)
            .is_some_and(|c| c.got.is_some())
        {
            self.cursor += 1;
        }
        let mut out = Vec::new();
        for (i, c) in self.chunks.iter().enumerate().skip(self.cursor) {
            if reqs >= PER_PEER || waiting >= PER_PEER_HASHES {
                break;
            }
            let busy = self
                .asked
                .get(&i)
                .is_some_and(|(_, t)| now.duration_since(*t) < ASK_TIMEOUT);
            if c.got.is_none() && !busy {
                self.asked.insert(i, (peer, now));
                out.push(c.req);
                reqs += 1;
                waiting += c.req.length;
            }
        }
        (out, false)
    }

    fn take_asked(&mut self, peer: u64, r: &HashReq) -> Option<usize> {
        let i = *self.by_key.get(&(r.root, r.index))?;
        self.asked
            .get(&i)
            .filter(|a| a.0 == peer && self.chunks[i].req == *r)?;
        self.asked.remove(&i);
        Some(i)
    }

    /// Eş isteği reddetti (ya da gitti): başkasından istenebilir.
    pub fn rejected(&mut self, peer: u64, r: &HashReq) -> bool {
        self.take_asked(peer, r).is_some()
    }

    pub fn forget_peer(&mut self, peer: u64) {
        self.asked.retain(|_, a| a.0 != peer);
    }

    pub fn on_hashes(&mut self, peer: u64, r: &HashReq, mut hashes: Vec<Hash>) -> Answer {
        let Some(i) = self.take_asked(peer, r) else {
            return Answer::Unasked;
        };
        let c = &mut self.chunks[i];
        if !proves(&c.req, &hashes, c.height) {
            return Answer::Bad;
        }
        hashes.truncate(c.req.length as usize);
        if c.got.replace(hashes).is_none() {
            self.left -= 1;
        }
        if self.left == 0 {
            Answer::Complete
        } else {
            Answer::Stored
        }
    }

    /// Üst veri ve toplanan katmanlardan `.torrent` baytları; ham `info` da döner.
    pub fn into_torrent(self) -> (Vec<u8>, Vec<u8>) {
        let mut layers = BTreeMap::new();
        for f in &self.files {
            let mut bytes = Vec::with_capacity(f.count * 32);
            for h in self.chunks[f.chunks.clone()]
                .iter()
                .filter_map(|c| c.got.as_ref())
                .flatten()
                .take(f.count)
            {
                bytes.extend_from_slice(h);
            }
            layers.insert(f.root.to_vec(), BValue::Bytes(bytes));
        }
        let mut out = b"d4:info".to_vec();
        out.extend_from_slice(&self.info);
        out.extend_from_slice(b"12:piece layers");
        out.extend_from_slice(&encode_bencode(&BValue::Dict(layers)));
        out.push(b'e');
        (out, self.info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::bt_extra::root_from_piece_layer;

    const PL: u64 = 32 * 1024;

    fn layer(n: usize) -> Vec<Hash> {
        (0..n)
            .map(|i| Sha256::digest((i as u32).to_be_bytes()).into())
            .collect()
    }

    fn info(count: usize, root: Hash) -> Vec<u8> {
        let size = (count as u64 - 1) * PL + 5;
        let mut b = format!("d9:file treed1:ad0:d6:lengthi{size}e11:pieces root32:").into_bytes();
        b.extend_from_slice(&root);
        b.extend_from_slice(
            format!("eee12:meta versioni2e4:name1:a12:piece lengthi{PL}ee").as_bytes(),
        );
        b
    }

    #[test]
    fn tree_root_matches_the_other_implementation() {
        for n in [2, 3, 5, 8, 600] {
            let l = layer(n);
            assert_eq!(
                LayerTree::new(&l, PL).root(),
                root_from_piece_layer(&l, PL as usize)
            );
        }
    }

    #[test]
    fn layers_are_collected_and_every_chunk_is_proven() {
        for n in [2, 3, 511, 512, 513, 1025, 3000] {
            let l = layer(n);
            let tree = LayerTree::new(&l, PL);
            let mut f = LayerFetch::new(info(n, tree.root())).unwrap().unwrap();
            let now = Instant::now();
            let mut last = Answer::Stored;
            while last != Answer::Complete {
                let (reqs, _) = f.next_requests(1, now);
                assert!(!reqs.is_empty(), "{n} özet: istek bitti ama katman eksik");
                for r in reqs {
                    last = f.on_hashes(1, &r, tree.answer(&r).unwrap());
                    assert!(matches!(last, Answer::Stored | Answer::Complete), "{n}");
                }
            }
            let (torrent, _) = f.into_torrent();
            let m = crate::manager::bencode::parse_torrent(&torrent).unwrap();
            let got: Vec<String> = m.v2_pieces.into_iter().map(|p| p.hash).collect();
            assert_eq!(got, l.iter().map(hex::encode).collect::<Vec<_>>());
        }
    }

    #[test]
    fn wrong_hash_or_wrong_proof_is_refused() {
        let l = layer(1025);
        let tree = LayerTree::new(&l, PL);
        for bad_at in [0, 511, 512] {
            let mut f = LayerFetch::new(info(1025, tree.root())).unwrap().unwrap();
            let r = f.next_requests(1, Instant::now()).0[0];
            let mut h = tree.answer(&r).unwrap();
            assert_eq!(h.len(), 512 + 2, "2048 genişlikte iki kanıt özeti");
            h[bad_at][0] ^= 1;
            assert_eq!(f.on_hashes(1, &r, h), Answer::Bad);
        }
        // Eksik kanıt ve istenmemiş yanıt.
        let mut f = LayerFetch::new(info(1025, tree.root())).unwrap().unwrap();
        let r = f.next_requests(1, Instant::now()).0[0];
        let mut h = tree.answer(&r).unwrap();
        assert_eq!(f.on_hashes(2, &r, h.clone()), Answer::Unasked);
        h.pop();
        assert_eq!(f.on_hashes(1, &r, h), Answer::Bad);
    }

    #[test]
    fn silent_or_refusing_peer_leaves_the_request_to_others() {
        let l = layer(3);
        let tree = LayerTree::new(&l, PL);
        let mut f = LayerFetch::new(info(3, tree.root())).unwrap().unwrap();
        let t0 = Instant::now();
        let r = f.next_requests(1, t0).0[0];
        assert!(f.next_requests(2, t0).0.is_empty(), "zaten soruldu");
        let late = t0 + ASK_TIMEOUT;
        assert_eq!(f.next_requests(1, late), (Vec::new(), true));
        assert_eq!(f.next_requests(2, late).0, vec![r]);
        assert!(f.rejected(2, &r));
        assert_eq!(f.next_requests(3, late).0, vec![r]);
        f.forget_peer(3);
        assert_eq!(f.next_requests(4, late).0, vec![r]);
    }

    #[test]
    fn out_of_range_requests_are_refused() {
        let tree = LayerTree::new(&layer(1025), PL);
        let ok = HashReq {
            root: tree.root(),
            base: 1,
            index: 512,
            length: 512,
            proof: 10,
        };
        assert!(tree.answer(&ok).is_some());
        for bad in [
            HashReq { base: 0, ..ok },
            HashReq { index: 2048, ..ok },
            HashReq { index: 3, ..ok },
            HashReq {
                length: 1024,
                index: 0,
                ..ok
            },
            HashReq {
                length: 3,
                index: 0,
                ..ok
            },
            HashReq {
                length: 0,
                index: 0,
                ..ok
            },
            HashReq { proof: 11, ..ok },
            HashReq {
                proof: u32::MAX,
                ..ok
            },
        ] {
            assert!(tree.answer(&bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn absurd_sizes_are_refused_before_allocating() {
        let mut b = b"d9:file treed1:ad0:d6:lengthi4611686018427387904e11:pieces root32:".to_vec();
        b.extend_from_slice(&[7; 32]);
        b.extend_from_slice(b"eee12:meta versioni2e4:name1:a12:piece lengthi16384ee");
        assert!(LayerFetch::new(b.clone()).is_err());
        let mut t = b"d4:info".to_vec();
        t.extend_from_slice(&b);
        t.push(b'e');
        assert!(crate::manager::bencode::parse_torrent(&t).is_err());
    }

    /// libtorrent (qBittorrent) parça sayısı 512'nin katından bir fazlaysa son özeti tek başına
    /// ister ve reddedilince durmadan yineler; kanıt, komşu özetten başlar.
    #[test]
    fn single_hash_request_is_answered_with_its_sibling_first() {
        for (n, index) in [(2, 1), (513, 512), (4097, 4096), (4097, 3)] {
            let l = layer(n);
            let tree = LayerTree::new(&l, PL);
            let height = tree.levels.len() as u32 - 1;
            let r = HashReq {
                root: tree.root(),
                base: tree.base,
                index,
                length: 1,
                proof: height - 1,
            };
            let h = tree.answer(&r).expect("tek özetlik istek yanıtlanmalı");
            assert_eq!(h.len(), 1 + height as usize);
            assert_eq!(h[0], l[index as usize]);
            assert!(proves(&r, &h, height), "{n} özet, sıra {index}");
        }
    }
}
