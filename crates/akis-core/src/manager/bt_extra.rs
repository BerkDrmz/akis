//! BitTorrent v2 & hybrid (BEP 52 Merkle ağaçları ve `file tree`),
//! HTTP WebSeed (BEP 19 `url-list`) ve NAT-PMP (RFC 6886) / PCP (RFC 6887) port eşleme (§13 #17).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::net::UdpSocket;

use super::bencode::{
    BValue, decode_bencode, encode_bencode, sha1_digest, validate_torrent_rel_path,
};

/// BEP 52 temel blok boyutu: 16 KiB.
pub const BEP52_BLOCK_SIZE: usize = 16 * 1024;

const PATH_SEGMENT_ENCODE: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'?')
    .add(b'{')
    .add(b'}');

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TorrentVersion {
    V1,
    V2,
    Hybrid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bep52File {
    pub rel_path: String,
    pub size: u64,
    pub pieces_root_hex: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Bep52Torrent {
    pub version: TorrentVersion,
    pub name: String,
    pub info_hash_v1: Option<String>,
    pub info_hash_v2: Option<String>,
    pub piece_length: u64,
    pub total_size: u64,
    pub files: Vec<Bep52File>,
    #[serde(skip)]
    pub piece_layers: HashMap<[u8; 32], Vec<[u8; 32]>>,
    pub webseeds: Vec<String>,
    pub trackers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bep52VerifyReport {
    pub root_valid: bool,
    pub verified_pieces: usize,
    pub total_pieces: usize,
    pub corrupted_pieces: Vec<usize>,
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let d = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

pub(crate) fn merkle_root_from_leaves(mut layer: Vec<[u8; 32]>) -> [u8; 32] {
    if layer.is_empty() {
        return [0u8; 32];
    }
    let pow2 = layer.len().next_power_of_two();
    layer.resize(pow2, [0u8; 32]);
    while layer.len() > 1 {
        let mut next = Vec::with_capacity(layer.len() / 2);
        for pair in layer.as_chunks::<2>().0 {
            let mut h = Sha256::new();
            h.update(pair[0]);
            h.update(pair[1]);
            let d = h.finalize();
            let mut node = [0u8; 32];
            node.copy_from_slice(&d);
            next.push(node);
        }
        layer = next;
    }
    layer[0]
}

/// BEP 52: Dosya verisinden 16 KiB yapraklı SHA-256 Merkle kökünü hesaplar.
pub fn merkle_root_bep52(data: &[u8]) -> [u8; 32] {
    if data.is_empty() {
        return [0u8; 32];
    }
    let leaves: Vec<[u8; 32]> = data.chunks(BEP52_BLOCK_SIZE).map(sha256_bytes).collect();
    merkle_root_from_leaves(leaves)
}

/// BEP 52: tek parçanın katman özeti (16 KiB yaprakları parça genişliğine sıfırla doldurulur).
pub fn piece_hash_v2(data: &[u8], piece_length: usize) -> [u8; 32] {
    let bpp = (piece_length / BEP52_BLOCK_SIZE).max(1);
    let mut leaves: Vec<[u8; 32]> = data.chunks(BEP52_BLOCK_SIZE).map(sha256_bytes).collect();
    leaves.resize(bpp.max(leaves.len()), [0u8; 32]);
    merkle_root_from_leaves(leaves)
}

/// BEP 52: parça katmanından dosyanın `pieces root`'u (katman, sıfır yapraklı parça ağacının
/// köküyle ikinin kuvvetine doldurulur).
pub fn root_from_piece_layer(layer: &[[u8; 32]], piece_length: usize) -> [u8; 32] {
    let bpp = (piece_length / BEP52_BLOCK_SIZE).max(1);
    let pad = merkle_root_from_leaves(vec![[0u8; 32]; bpp]);
    let mut nodes = layer.to_vec();
    nodes.resize(layer.len().next_power_of_two().max(1), pad);
    while nodes.len() > 1 {
        nodes = nodes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| {
                let mut h = Sha256::new();
                h.update(p[0]);
                h.update(p[1]);
                h.finalize().into()
            })
            .collect();
    }
    nodes[0]
}

/// BEP 52: `piece_length` boyutlu her parça için 16 KiB alt-ağaç köklerini (`piece layers`) hesaplar.
pub fn compute_piece_layer(data: &[u8], piece_length: usize) -> Vec<[u8; 32]> {
    if data.is_empty() || piece_length < BEP52_BLOCK_SIZE {
        return Vec::new();
    }
    let blocks_per_piece = (piece_length / BEP52_BLOCK_SIZE).max(1);
    let mut leaves: Vec<[u8; 32]> = data.chunks(BEP52_BLOCK_SIZE).map(sha256_bytes).collect();
    let padded_pieces = leaves.len().div_ceil(blocks_per_piece);
    leaves.resize(padded_pieces * blocks_per_piece, [0u8; 32]);
    leaves
        .chunks_exact(blocks_per_piece)
        .map(|chunk| merkle_root_from_leaves(chunk.to_vec()))
        .collect()
}

/// Tek bir dosya veya klasörden geçerli bir BEP 52 v2 (veya `hybrid = true` ile v1+v2 hybrid)
/// `.torrent` ikilisi oluşturur; BEP 19 `url-list` webseed'lerini de gömer.
pub fn create_bep52_torrent(
    source: &Path,
    trackers: &[String],
    webseeds: &[String],
    piece_length: u64,
    hybrid: bool,
) -> Result<Vec<u8>, String> {
    if source.is_dir() {
        if hybrid || !webseeds.is_empty() {
            return Err("Klasörden yalnızca saf v2 (WebSeed'siz) oluşturulabilir.".into());
        }
        return create_bep52_dir_torrent(source, trackers, piece_length);
    }
    if !source.is_file() {
        return Err("BEP 52 kaynağı bulunamadı.".into());
    }
    let piece_len = piece_length.max(BEP52_BLOCK_SIZE as u64);
    if !piece_len.is_power_of_two() {
        return Err("BEP 52 parça boyutu 2'nin kuvveti (>= 16 KiB) olmalıdır.".into());
    }
    let data = fs::read(source).map_err(|e| format!("Kaynak dosya okunamadı: {e}"))?;
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Geçersiz dosya adı")?
        .to_string();

    let root = merkle_root_bep52(&data);
    let layer = compute_piece_layer(&data, piece_len as usize);

    // BEP 52 `file tree`: { <name>: { "": { "length": N, "pieces root": <32B> } } }
    let mut leaf_meta = BTreeMap::new();
    leaf_meta.insert(b"length".to_vec(), BValue::Int(data.len() as i64));
    if !data.is_empty() {
        leaf_meta.insert(b"pieces root".to_vec(), BValue::Bytes(root.to_vec()));
    }
    let mut empty_entry = BTreeMap::new();
    empty_entry.insert(Vec::new(), BValue::Dict(leaf_meta));
    let mut file_tree = BTreeMap::new();
    file_tree.insert(name.as_bytes().to_vec(), BValue::Dict(empty_entry));

    let mut info = BTreeMap::new();
    info.insert(b"file tree".to_vec(), BValue::Dict(file_tree));
    info.insert(b"meta version".to_vec(), BValue::Int(2));
    info.insert(b"name".to_vec(), BValue::Bytes(name.as_bytes().to_vec()));
    info.insert(b"piece length".to_vec(), BValue::Int(piece_len as i64));

    if hybrid {
        info.insert(b"length".to_vec(), BValue::Int(data.len() as i64));
        let mut v1_pieces = Vec::new();
        for chunk in data.chunks(piece_len as usize) {
            v1_pieces.extend_from_slice(&sha1_digest(chunk));
        }
        info.insert(b"pieces".to_vec(), BValue::Bytes(v1_pieces));
    }

    let mut top = BTreeMap::new();
    if let Some(first) = trackers.first() {
        top.insert(
            b"announce".to_vec(),
            BValue::Bytes(first.as_bytes().to_vec()),
        );
    }
    if trackers.len() > 1 {
        let tiers: Vec<BValue> = trackers
            .iter()
            .map(|t| BValue::List(vec![BValue::Bytes(t.as_bytes().to_vec())]))
            .collect();
        top.insert(b"announce-list".to_vec(), BValue::List(tiers));
    }
    if !webseeds.is_empty() {
        let ws: Vec<BValue> = webseeds
            .iter()
            .map(|u| BValue::Bytes(u.as_bytes().to_vec()))
            .collect();
        top.insert(b"url-list".to_vec(), BValue::List(ws));
    }
    top.insert(b"info".to_vec(), BValue::Dict(info));

    // Parça katmanı dosya boyutu > piece_len olduğunda eklenir (BEP 52).
    if data.len() as u64 > piece_len {
        let mut concat = Vec::with_capacity(layer.len() * 32);
        for h in &layer {
            concat.extend_from_slice(h);
        }
        let mut layers_dict = BTreeMap::new();
        layers_dict.insert(root.to_vec(), BValue::Bytes(concat));
        top.insert(b"piece layers".to_vec(), BValue::Dict(layers_dict));
    }

    Ok(encode_bencode(&BValue::Dict(top)))
}

/// Klasörden saf v2 `.torrent` (dosyalar `file tree` sırasıyla, her biri parça sınırından).
fn create_bep52_dir_torrent(
    source: &Path,
    trackers: &[String],
    piece_length: u64,
) -> Result<Vec<u8>, String> {
    let piece_len = piece_length.max(BEP52_BLOCK_SIZE as u64);
    if !piece_len.is_power_of_two() {
        return Err("BEP 52 parça boyutu 2'nin kuvveti (>= 16 KiB) olmalıdır.".into());
    }
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Geçersiz klasör adı")?
        .to_string();
    fn collect(
        dir: &Path,
        base: &Path,
        out: &mut Vec<(Vec<String>, PathBuf)>,
    ) -> Result<(), String> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                collect(&p, base, out)?;
            } else if p.is_file() {
                let rel = p.strip_prefix(base).map_err(|e| e.to_string())?;
                let segs = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push((segs, p));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    collect(source, source, &mut files)?;
    let mut tree: BTreeMap<Vec<u8>, BValue> = BTreeMap::new();
    let mut layers = BTreeMap::new();
    for (segs, path) in &files {
        let data = fs::read(path).map_err(|e| format!("Kaynak dosya okunamadı: {e}"))?;
        let mut leaf = BTreeMap::new();
        leaf.insert(b"length".to_vec(), BValue::Int(data.len() as i64));
        if !data.is_empty() {
            let root = merkle_root_bep52(&data);
            leaf.insert(b"pieces root".to_vec(), BValue::Bytes(root.to_vec()));
            if data.len() as u64 > piece_len {
                let layer: Vec<u8> = compute_piece_layer(&data, piece_len as usize).concat();
                layers.insert(root.to_vec(), BValue::Bytes(layer));
            }
        }
        let mut node = &mut tree;
        for seg in segs {
            let e = node
                .entry(seg.as_bytes().to_vec())
                .or_insert_with(|| BValue::Dict(BTreeMap::new()));
            let BValue::Dict(d) = e else {
                return Err("file tree çakışması".into());
            };
            node = d;
        }
        node.insert(Vec::new(), BValue::Dict(leaf));
    }
    let mut info = BTreeMap::new();
    info.insert(b"file tree".to_vec(), BValue::Dict(tree));
    info.insert(b"meta version".to_vec(), BValue::Int(2));
    info.insert(b"name".to_vec(), BValue::Bytes(name.into_bytes()));
    info.insert(b"piece length".to_vec(), BValue::Int(piece_len as i64));
    let mut top = BTreeMap::new();
    if let Some(first) = trackers.first() {
        top.insert(
            b"announce".to_vec(),
            BValue::Bytes(first.as_bytes().to_vec()),
        );
    }
    top.insert(b"info".to_vec(), BValue::Dict(info));
    if !layers.is_empty() {
        top.insert(b"piece layers".to_vec(), BValue::Dict(layers));
    }
    Ok(encode_bencode(&BValue::Dict(top)))
}

pub(crate) fn walk_file_tree(
    node: &BTreeMap<Vec<u8>, BValue>,
    prefix: &mut Vec<String>,
    out: &mut Vec<Bep52File>,
) -> Result<(), String> {
    for (k, v) in node {
        let Some(sub) = v.as_dict() else { continue };
        if k.is_empty() {
            let size = sub
                .get(b"length".as_slice())
                .and_then(BValue::as_i64)
                .and_then(|n| u64::try_from(n).ok())
                .ok_or("BEP 52 file tree yaprağında `length` eksik")?;
            let pieces_root_hex = sub
                .get(b"pieces root".as_slice())
                .and_then(BValue::as_bytes)
                .filter(|b| b.len() == 32)
                .map(hex::encode);
            let rel_path = validate_torrent_rel_path(prefix)?;
            out.push(Bep52File {
                rel_path,
                size,
                pieces_root_hex,
            });
        } else {
            prefix.push(String::from_utf8_lossy(k).into_owned());
            walk_file_tree(sub, prefix, out)?;
            prefix.pop();
        }
    }
    Ok(())
}

/// BEP 52 v2, hybrid veya v1 `.torrent` baytlarını ayrıştırır (`file tree`, `piece layers`, `url-list`).
pub fn parse_bep52_torrent(raw: &[u8]) -> Result<Bep52Torrent, String> {
    let root = decode_bencode(raw)?;
    let info = root.get("info").ok_or("Torrent içinde `info` yok")?;
    let info_encoded = encode_bencode(info);

    let has_v2 = info.get("meta version").and_then(BValue::as_i64) == Some(2)
        && info.get("file tree").is_some();
    let has_v1 = info.get("pieces").is_some();

    let version = match (has_v1, has_v2) {
        (true, true) => TorrentVersion::Hybrid,
        (false, true) => TorrentVersion::V2,
        _ => TorrentVersion::V1,
    };

    let info_hash_v1 = has_v1.then(|| hex::encode(sha1_digest(&info_encoded)));
    let info_hash_v2 = has_v2.then(|| hex::encode(sha256_bytes(&info_encoded)));

    let name = info
        .get("name")
        .and_then(BValue::as_str)
        .unwrap_or_else(|| "torrent".into());
    let piece_length = info
        .get("piece length")
        .and_then(BValue::as_i64)
        .ok_or("`piece length` eksik")? as u64;

    let mut files = Vec::new();
    if let Some(ft) = info.get("file tree").and_then(BValue::as_dict) {
        let mut prefix = Vec::new();
        walk_file_tree(ft, &mut prefix, &mut files)?;
    } else if let Some(len) = info.get("length").and_then(BValue::as_i64) {
        files.push(Bep52File {
            rel_path: validate_torrent_rel_path(std::slice::from_ref(&name))?,
            size: len as u64,
            pieces_root_hex: None,
        });
    }
    let total_size = files.iter().map(|f| f.size).sum();

    let mut piece_layers = HashMap::new();
    if let Some(pl) = root.get("piece layers").and_then(BValue::as_dict) {
        for (k, v) in pl {
            if k.len() == 32
                && let Some(bytes) = v.as_bytes()
                && bytes.len() % 32 == 0
            {
                let mut key = [0u8; 32];
                key.copy_from_slice(k);
                let mut hashes = Vec::with_capacity(bytes.len() / 32);
                for chunk in bytes.as_chunks::<32>().0 {
                    hashes.push(*chunk);
                }
                piece_layers.insert(key, hashes);
            }
        }
    }

    let mut webseeds = Vec::new();
    if let Some(ul) = root.get("url-list") {
        if let Some(single) = ul.as_str() {
            if single.starts_with("http://") || single.starts_with("https://") {
                webseeds.push(single);
            }
        } else if let Some(list) = ul.as_list() {
            for item in list {
                if let Some(u) = item.as_str()
                    && (u.starts_with("http://") || u.starts_with("https://"))
                {
                    webseeds.push(u);
                }
            }
        }
    }

    let mut trackers = Vec::new();
    if let Some(a) = root.get("announce").and_then(BValue::as_str) {
        trackers.push(a);
    }
    if let Some(tiers) = root.get("announce-list").and_then(BValue::as_list) {
        for tier in tiers {
            if let Some(urls) = tier.as_list() {
                for u in urls {
                    if let Some(s) = u.as_str()
                        && !trackers.contains(&s)
                    {
                        trackers.push(s);
                    }
                }
            }
        }
    }

    Ok(Bep52Torrent {
        version,
        name,
        info_hash_v1,
        info_hash_v2,
        piece_length,
        total_size,
        files,
        piece_layers,
        webseeds,
        trackers,
    })
}

/// Diskteki dosyayı BEP 52 Merkle kökü ve (varsa) parça katmanına göre doğrular.
pub fn verify_bep52_file(
    path: &Path,
    expected_root: &[u8; 32],
    piece_length: usize,
    piece_layer: Option<&[[u8; 32]]>,
) -> Result<Bep52VerifyReport, String> {
    let mut data = Vec::new();
    File::open(path)
        .map_err(|e| format!("Dosya açılamadı: {e}"))?
        .read_to_end(&mut data)
        .map_err(|e| format!("Dosya okunamadı: {e}"))?;

    let actual_root = merkle_root_bep52(&data);
    let root_valid = actual_root == *expected_root;

    let mut corrupted = Vec::new();
    let mut total = 1usize;
    let mut verified = usize::from(root_valid);

    if let Some(expected_layer) = piece_layer {
        let actual_layer = compute_piece_layer(&data, piece_length);
        total = expected_layer.len();
        verified = 0;
        for (idx, exp) in expected_layer.iter().enumerate() {
            if actual_layer.get(idx) == Some(exp) {
                verified += 1;
            } else {
                corrupted.push(idx);
            }
        }
    }

    Ok(Bep52VerifyReport {
        root_valid,
        verified_pieces: verified,
        total_pieces: total,
        corrupted_pieces: corrupted,
    })
}

// ============================================================================
// BEP 19 HTTP WebSeed (`url-list`)
// ============================================================================

/// BEP 19 kurallarına göre `url-list` girdilerini hedef dosya HTTP(S) adreslerine çözer.
pub fn resolve_webseed_urls(
    url_list: &[String],
    torrent_name: &str,
    file_rel_path: &str,
    is_multi_file: bool,
) -> Vec<String> {
    let enc_path = |p: &str| -> String {
        p.split('/')
            .filter(|s| !s.is_empty())
            .map(|seg| utf8_percent_encode(seg, PATH_SEGMENT_ENCODE).to_string())
            .collect::<Vec<_>>()
            .join("/")
    };
    let mut out = Vec::new();
    for raw in url_list {
        let base = raw.trim();
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            continue;
        }
        let resolved = if is_multi_file {
            let root = if base.ends_with('/') {
                base.to_string()
            } else {
                format!("{base}/")
            };
            format!(
                "{root}{}/{}",
                enc_path(torrent_name),
                enc_path(file_rel_path)
            )
        } else if base.ends_with('/') {
            format!("{base}{}", enc_path(file_rel_path))
        } else {
            base.to_string()
        };
        if !out.contains(&resolved) {
            out.push(resolved);
        }
    }
    out
}

/// BEP 19 webseed sunucusundan belirli bir bayt aralığını (`Range: bytes=start-end`) indirir.
pub async fn fetch_webseed_range(
    client: &reqwest::Client,
    url: &str,
    start: u64,
    end_inclusive: u64,
) -> Result<Vec<u8>, String> {
    if end_inclusive < start {
        return Err("Geçersiz WebSeed bayt aralığı.".into());
    }
    let resp = client
        .get(url)
        .header("Range", format!("bytes={start}-{end_inclusive}"))
        .send()
        .await
        .map_err(|e| format!("WebSeed isteği başarısız: {e}"))?;
    let status = resp.status();
    if status != reqwest::StatusCode::PARTIAL_CONTENT && status != reqwest::StatusCode::OK {
        return Err(format!("WebSeed HTTP {status} döndü"));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("WebSeed gövdesi okunamadı: {e}"))?;
    if status == reqwest::StatusCode::OK {
        let s = start as usize;
        let e = (end_inclusive as usize + 1).min(bytes.len());
        if s >= bytes.len() {
            return Err("WebSeed tam gövdesi istenen aralığı içermiyor.".into());
        }
        return Ok(bytes[s..e].to_vec());
    }
    Ok(bytes.to_vec())
}

// ============================================================================
// RFC 6886 NAT-PMP ve RFC 6887 PCP Port Eşleme
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortProto {
    Udp,
    Tcp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortMappingResult {
    pub protocol: String,
    pub proto: PortProto,
    pub internal_port: u16,
    pub external_port: u16,
    pub lifetime_secs: u32,
    pub external_ip: Option<IpAddr>,
}

/// RFC 6886 NAT-PMP genel IP sorgusu (2 bayt).
pub fn encode_natpmp_public_addr_req() -> [u8; 2] {
    [0, 0]
}

/// RFC 6886 NAT-PMP genel IP yanıtı (12 bayt).
pub fn decode_natpmp_public_addr_resp(buf: &[u8]) -> Result<Ipv4Addr, String> {
    if buf.len() < 12 || buf[0] != 0 || buf[1] != 128 {
        return Err("Geçersiz NAT-PMP genel IP yanıtı.".into());
    }
    let result = u16::from_be_bytes([buf[2], buf[3]]);
    if result != 0 {
        return Err(format!("NAT-PMP hata kodu: {result}"));
    }
    Ok(Ipv4Addr::new(buf[8], buf[9], buf[10], buf[11]))
}

/// RFC 6886 NAT-PMP port eşleme isteği (12 bayt).
pub fn encode_natpmp_map_req(
    proto: PortProto,
    internal_port: u16,
    external_port: u16,
    lifetime_secs: u32,
) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0] = 0; // sürüm
    out[1] = match proto {
        PortProto::Udp => 1,
        PortProto::Tcp => 2,
    };
    out[4..6].copy_from_slice(&internal_port.to_be_bytes());
    out[6..8].copy_from_slice(&external_port.to_be_bytes());
    out[8..12].copy_from_slice(&lifetime_secs.to_be_bytes());
    out
}

/// RFC 6886 NAT-PMP port eşleme yanıtı (16 bayt).
pub fn decode_natpmp_map_resp(buf: &[u8]) -> Result<PortMappingResult, String> {
    if buf.len() < 16 || buf[0] != 0 {
        return Err("Geçersiz NAT-PMP eşleme yanıtı.".into());
    }
    let proto = match buf[1] {
        129 => PortProto::Udp,
        130 => PortProto::Tcp,
        op => return Err(format!("Bilinmeyen NAT-PMP işlem kodu: {op}")),
    };
    let result = u16::from_be_bytes([buf[2], buf[3]]);
    if result != 0 {
        return Err(format!("NAT-PMP port eşleme reddedildi (kod {result})."));
    }
    let internal_port = u16::from_be_bytes([buf[8], buf[9]]);
    let external_port = u16::from_be_bytes([buf[10], buf[11]]);
    let lifetime_secs = u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]);
    Ok(PortMappingResult {
        protocol: "NAT-PMP".into(),
        proto,
        internal_port,
        external_port,
        lifetime_secs,
        external_ip: None,
    })
}

fn ip_to_pcp_bytes(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V6(v6) => v6.octets(),
        IpAddr::V4(v4) => v4.to_ipv6_mapped().octets(),
    }
}

fn pcp_bytes_to_ip(raw: &[u8]) -> IpAddr {
    let mut b = [0u8; 16];
    b.copy_from_slice(&raw[..16]);
    let v6 = Ipv6Addr::from(b);
    match v6.to_ipv4_mapped() {
        Some(v4) => IpAddr::V4(v4),
        None => IpAddr::V6(v6),
    }
}

/// RFC 6887 PCP MAP isteği (24 bayt başlık + 36 bayt MAP gövdesi = 60 bayt).
pub fn encode_pcp_map_req(
    client_ip: IpAddr,
    proto: PortProto,
    internal_port: u16,
    external_port: u16,
    lifetime_secs: u32,
    nonce: [u8; 12],
) -> [u8; 60] {
    let mut out = [0u8; 60];
    out[0] = 2; // PCP sürüm 2
    out[1] = 1; // R=0, Opcode=MAP (1)
    out[4..8].copy_from_slice(&lifetime_secs.to_be_bytes());
    out[8..24].copy_from_slice(&ip_to_pcp_bytes(client_ip));
    // MAP gövdesi (offset 24..60)
    out[24..36].copy_from_slice(&nonce);
    out[36] = match proto {
        PortProto::Tcp => 6,
        PortProto::Udp => 17,
    };
    out[40..42].copy_from_slice(&internal_port.to_be_bytes());
    out[42..44].copy_from_slice(&external_port.to_be_bytes());
    // Önerilen harici IP: ::ffff:0.0.0.0 (sunucu atasın)
    out[44..60].copy_from_slice(&ip_to_pcp_bytes(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
    out
}

/// RFC 6887 PCP MAP yanıtı (60 bayt).
pub fn decode_pcp_map_resp(
    buf: &[u8],
    expected_nonce: Option<[u8; 12]>,
) -> Result<PortMappingResult, String> {
    if buf.len() < 60 || buf[0] != 2 || buf[1] != 0x81 {
        return Err("Geçersiz PCP MAP yanıtı.".into());
    }
    let result = buf[3];
    if result != 0 {
        return Err(format!("PCP MAP hatası (kod {result})."));
    }
    if let Some(exp) = expected_nonce
        && buf[24..36] != exp
    {
        return Err("PCP yanıt nonce değeri uyuşmuyor.".into());
    }
    let lifetime_secs = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    let proto = match buf[36] {
        6 => PortProto::Tcp,
        17 => PortProto::Udp,
        p => return Err(format!("Desteklenmeyen PCP protokol numarası: {p}")),
    };
    let internal_port = u16::from_be_bytes([buf[40], buf[41]]);
    let external_port = u16::from_be_bytes([buf[42], buf[43]]);
    let external_ip = pcp_bytes_to_ip(&buf[44..60]);
    Ok(PortMappingResult {
        protocol: "PCP".into(),
        proto,
        internal_port,
        external_port,
        lifetime_secs,
        external_ip: Some(external_ip),
    })
}

/// Canlı UDP üzerinden NAT-PMP port eşleme isteği gönderir (varsayılan ağ geçidi kapısı 5351).
pub async fn request_natpmp_mapping(
    gateway: SocketAddr,
    proto: PortProto,
    internal_port: u16,
    external_port: u16,
    lifetime_secs: u32,
    timeout: Duration,
) -> Result<PortMappingResult, String> {
    let bind_addr = if gateway.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind_addr)
        .await
        .map_err(|e| format!("UDP soketi açılamadı: {e}"))?;
    let req = encode_natpmp_map_req(proto, internal_port, external_port, lifetime_secs);
    sock.send_to(&req, gateway)
        .await
        .map_err(|e| format!("NAT-PMP paketi gönderilemedi: {e}"))?;
    let mut buf = [0u8; 64];
    let (n, _) = tokio::time::timeout(timeout, sock.recv_from(&mut buf))
        .await
        .map_err(|_| "NAT-PMP ağ geçidi zaman aşımına uğradı.".to_string())?
        .map_err(|e| format!("NAT-PMP yanıtı alınamadı: {e}"))?;
    decode_natpmp_map_resp(&buf[..n])
}

/// Canlı UDP üzerinden RFC 6887 PCP MAP port eşleme isteği gönderir.
pub async fn request_pcp_mapping(
    gateway: SocketAddr,
    client_ip: IpAddr,
    proto: PortProto,
    internal_port: u16,
    external_port: u16,
    lifetime_secs: u32,
    timeout: Duration,
) -> Result<PortMappingResult, String> {
    let bind_addr = if gateway.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind_addr)
        .await
        .map_err(|e| format!("UDP soketi açılamadı: {e}"))?;
    let mut nonce = [0u8; 12];
    let rng = ring::rand::SystemRandom::new();
    let _ = ring::rand::SecureRandom::fill(&rng, &mut nonce);
    let req = encode_pcp_map_req(
        client_ip,
        proto,
        internal_port,
        external_port,
        lifetime_secs,
        nonce,
    );
    sock.send_to(&req, gateway)
        .await
        .map_err(|e| format!("PCP paketi gönderilemedi: {e}"))?;
    let mut buf = [0u8; 128];
    let (n, _) = tokio::time::timeout(timeout, sock.recv_from(&mut buf))
        .await
        .map_err(|_| "PCP ağ geçidi zaman aşımına uğradı.".to_string())?
        .map_err(|e| format!("PCP yanıtı alınamadı: {e}"))?;
    decode_pcp_map_resp(&buf[..n], Some(nonce))
}
