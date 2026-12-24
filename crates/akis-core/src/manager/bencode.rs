//! BitTorrent Bencode, SHA-1, `.torrent` ayrıştırıcı/oluşturucu, Magnet ve IP engel listesi (K01, K06, K07).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

use super::cnl::is_public_ip;
use super::extract::safe_entry_path;

/// K06: Web'den okunan `.torrent` dosyası en fazla 10 MB olabilir.
pub const MAX_TORRENT_BYTES: usize = 10 * 1024 * 1024;
/// Parça bellekte toplanır, v2'de dolgu özeti de boyuna göre hesaplanır: uydurma parça boyutu
/// belleği bitirip uygulamayı düşürmesin. Gerçek torrentlerde en çok birkaç on MB'tır.
const MAX_PIECE_LENGTH: u64 = 512 * 1024 * 1024;
const MAX_BENCODE_DEPTH: usize = 64;
/// K06: İstemci adı yalnızca ana sürümü gösterir.
pub const CLIENT_USER_AGENT: &str = "Akis/0";

// ============================================================================
// SHA-1 (BitTorrent v1 info_hash & parça doğrulama için)
// ============================================================================

pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    // İşlemcinin SHA komutlarıyla (ring); parça doğrulaması indirme hızını kısmasın.
    let d = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, data);
    let mut out = [0u8; 20];
    out.copy_from_slice(d.as_ref());
    out
}

// ============================================================================
// Bencode ayrıştırıcı ve kodlayıcı (derinlik ve boyut korumalı)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BValue {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<BValue>),
    Dict(BTreeMap<Vec<u8>, BValue>),
}

impl BValue {
    pub fn as_dict(&self) -> Option<&BTreeMap<Vec<u8>, BValue>> {
        match self {
            BValue::Dict(d) => Some(d),
            _ => None,
        }
    }
    pub fn as_list(&self) -> Option<&[BValue]> {
        match self {
            BValue::List(l) => Some(l),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            BValue::Bytes(b) => Some(b),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<String> {
        self.as_bytes()
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            BValue::Int(n) => Some(*n),
            _ => None,
        }
    }
    pub fn get(&self, key: &str) -> Option<&BValue> {
        self.as_dict()?.get(key.as_bytes())
    }
}

pub fn decode_bencode(data: &[u8]) -> Result<BValue, String> {
    if data.len() > MAX_TORRENT_BYTES {
        return Err("Torrent dosyası 10 MB üst sınırını aşıyor.".into());
    }
    let mut pos = 0usize;
    let val = parse_bval(data, &mut pos, 0)?;
    Ok(val)
}

/// Baştaki tek bencode değerini çözer ve kullandığı bayt sayısını döndürür (ardından ham veri
/// gelen uzantı iletileri için, BEP 9).
pub fn decode_bencode_prefix(data: &[u8]) -> Result<(BValue, usize), String> {
    let mut pos = 0usize;
    let val = parse_bval(data, &mut pos, 0)?;
    Ok((val, pos))
}

fn parse_bval(data: &[u8], pos: &mut usize, depth: usize) -> Result<BValue, String> {
    if depth > MAX_BENCODE_DEPTH {
        return Err("Bencode derinlik sınırı aşıldı.".into());
    }
    let &b = data.get(*pos).ok_or("Bencode beklenmedik son")?;
    match b {
        b'i' => {
            *pos += 1;
            let end = data[*pos..]
                .iter()
                .position(|&x| x == b'e')
                .ok_or("Bencode tamsayı sonu yok")?;
            let s = std::str::from_utf8(&data[*pos..*pos + end]).map_err(|_| "geçersiz sayı")?;
            let n = s.parse::<i64>().map_err(|_| "geçersiz tamsayı")?;
            *pos += end + 1;
            Ok(BValue::Int(n))
        }
        b'l' => {
            *pos += 1;
            let mut list = Vec::new();
            while *pos < data.len() && data[*pos] != b'e' {
                list.push(parse_bval(data, pos, depth + 1)?);
            }
            if data.get(*pos) != Some(&b'e') {
                return Err("Bencode liste sonu yok".into());
            }
            *pos += 1;
            Ok(BValue::List(list))
        }
        b'd' => {
            *pos += 1;
            let mut map = BTreeMap::new();
            while *pos < data.len() && data[*pos] != b'e' {
                let BValue::Bytes(k) = parse_bval(data, pos, depth + 1)? else {
                    return Err("Bencode sözlük anahtarı bayt olmalı".into());
                };
                let v = parse_bval(data, pos, depth + 1)?;
                map.insert(k, v);
            }
            if data.get(*pos) != Some(&b'e') {
                return Err("Bencode sözlük sonu yok".into());
            }
            *pos += 1;
            Ok(BValue::Dict(map))
        }
        b'0'..=b'9' => {
            let colon = data[*pos..]
                .iter()
                .position(|&x| x == b':')
                .ok_or("Bencode uzunluk ayracı yok")?;
            let len_str =
                std::str::from_utf8(&data[*pos..*pos + colon]).map_err(|_| "geçersiz uzunluk")?;
            let len: usize = len_str.parse().map_err(|_| "geçersiz bayt uzunluğu")?;
            *pos += colon + 1;
            if *pos + len > data.len() {
                return Err("Bencode bayt dizisi kesik".into());
            }
            let slice = data[*pos..*pos + len].to_vec();
            *pos += len;
            Ok(BValue::Bytes(slice))
        }
        _ => Err(format!("Bilinmeyen Bencode belirteci: {b}")),
    }
}

pub fn encode_bencode(val: &BValue) -> Vec<u8> {
    let mut out = Vec::new();
    encode_bval(val, &mut out);
    out
}

fn encode_bval(val: &BValue, out: &mut Vec<u8>) {
    match val {
        BValue::Int(n) => {
            out.push(b'i');
            out.extend_from_slice(n.to_string().as_bytes());
            out.push(b'e');
        }
        BValue::Bytes(b) => {
            out.extend_from_slice(b.len().to_string().as_bytes());
            out.push(b':');
            out.extend_from_slice(b);
        }
        BValue::List(l) => {
            out.push(b'l');
            for item in l {
                encode_bval(item, out);
            }
            out.push(b'e');
        }
        BValue::Dict(d) => {
            out.push(b'd');
            for (k, v) in d {
                out.extend_from_slice(k.len().to_string().as_bytes());
                out.push(b':');
                out.extend_from_slice(k);
                encode_bval(v, out);
            }
            out.push(b'e');
        }
    }
}

/// Ham `.torrent` içindeki `info` sözlüğünün tam bayt aralığını çıkarır (kesin info_hash için).
pub(crate) fn extract_raw_info_slice(data: &[u8]) -> Result<&[u8], String> {
    if data.first() != Some(&b'd') {
        return Err("Torrent kökü sözlük olmalı".into());
    }
    let mut pos = 1usize;
    while pos < data.len() && data[pos] != b'e' {
        let BValue::Bytes(k) = parse_bval(data, &mut pos, 1)? else {
            return Err("Bencode anahtarı bozuk".into());
        };
        let val_start = pos;
        let _ = parse_bval(data, &mut pos, 1)?;
        if k.as_slice() == b"info" {
            return Ok(&data[val_start..pos]);
        }
    }
    Err("Torrent içinde `info` sözlüğü bulunamadı".into())
}

// ============================================================================
// Torrent & Magnet modelleri
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentMetaFile {
    pub index: usize,
    pub rel_path: String,
    pub size: u64,
    /// BEP 47 dolgu dosyası (`attr` içinde `p`): yalnızca hizalama içindir, diske yazılmaz.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pad: bool,
}

/// Saf v2 (BEP 52) parça özeti: parça katmanı girdisi ya da (dosya bir parçadan küçükse)
/// dosyanın `pieces root`'u.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V2Piece {
    /// SHA-256 (hex).
    pub hash: String,
    /// `true`: özet dosyanın tüm Merkle köküdür.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_file: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentMeta {
    pub info_hash: String,
    pub info_hash_v2: Option<String>,
    pub name: String,
    pub total_size: u64,
    pub piece_length: u64,
    pub piece_count: usize,
    #[serde(skip)]
    pub piece_hashes: Vec<[u8; 20]>,
    pub files: Vec<TorrentMetaFile>,
    pub trackers: Vec<String>,
    pub private: bool,
    pub comment: Option<String>,
    pub is_multi_file: bool,
    /// BEP 19 `url-list`: parçaların HTTP(S) aynaları (WebSeed).
    #[serde(default)]
    pub web_seeds: Vec<String>,
    /// Saf v2: parça başına özet (dosyalar parça sınırından başlar). Bir dosyanın parça katmanı
    /// eksikse (magnet'ten gelen üst veri) boştur.
    #[serde(default)]
    pub v2_pieces: Vec<V2Piece>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MagnetLink {
    pub info_hash: String,
    pub info_hash_v2: Option<String>,
    pub name: Option<String>,
    pub trackers: Vec<String>,
    pub exact_length: Option<u64>,
    /// BEP 19 `ws`: WebSeed adresleri.
    #[serde(default)]
    pub web_seeds: Vec<String>,
}

/// K06/K08: Torrent içinden gelen adların güvenli disk yoluna çevrilip çevrilemeyeceğini denetler.
pub fn validate_torrent_rel_path(segments: &[String]) -> Result<String, String> {
    if segments.is_empty() {
        return Err("Boş torrent dosya yolu reddedildi.".into());
    }
    let mut cleaned = Vec::with_capacity(segments.len());
    for seg in segments {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains('\0') {
            return Err(format!("Güvensiz torrent dosya yolu reddedildi: {seg}"));
        }
        if seg.contains('/') || seg.contains('\\') {
            return Err(format!("Torrent yol segmentinde bölü işareti var: {seg}"));
        }
        // Kontrol karakterleri varsa veya temizlenemiyorsa reddet (K06)
        if seg.chars().any(|c| (c as u32) < 0x20 || c == '\x7f') {
            return Err("Torrent dosya adında denetim karakteri var; reddedildi.".into());
        }
        // K08: diskte tutulamayan karakterleri (`:`, `*`, `?`, `"`, `<`, `>`, `|`) güvenle değiştir.
        let safe_seg: String = seg
            .chars()
            .map(|c| match c {
                ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                other => other,
            })
            .collect();
        let trimmed = safe_seg.trim().trim_end_matches('.');
        if trimmed.is_empty() {
            return Err("Torrent dosya adı güvenli biçimde yazılamıyor.".into());
        }
        cleaned.push(trimmed.to_string());
    }
    let joined = cleaned.join("/");
    let _ = safe_entry_path(&joined)?;
    Ok(joined)
}

/// `.torrent` dosyasını çözümler (10 MB sınır + K06 güvenli dosya adı denetimi).
pub fn parse_torrent(bytes: &[u8]) -> Result<TorrentMeta, String> {
    if bytes.len() > MAX_TORRENT_BYTES {
        return Err("Torrent dosyası 10 MB üst sınırından büyük; reddedildi.".into());
    }
    let root = decode_bencode(bytes)?;
    let info_raw = extract_raw_info_slice(bytes)?;
    let mut info_hash = hex::encode(sha1_digest(info_raw));
    let info = root.get("info").ok_or("info alanı eksik")?;
    let info_hash_v2 = if info.get("meta version").and_then(|v| v.as_i64()) == Some(2) {
        Some(hex::encode(Sha256::digest(info_raw)))
    } else {
        None
    };

    let raw_name = info
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("Torrent adı eksik")?;
    let name = validate_torrent_rel_path(&[raw_name])?;
    let piece_length = info
        .get("piece length")
        .and_then(|v| v.as_i64())
        .and_then(|n| u64::try_from(n).ok())
        .filter(|&n| n > 0)
        .ok_or("Geçersiz parça boyutu")?;
    if piece_length > MAX_PIECE_LENGTH {
        return Err("Torrentin parça boyutu gerçekçi değil; reddedildi.".into());
    }

    let pieces_bytes = info.get("pieces").and_then(|v| v.as_bytes()).unwrap_or(&[]);
    if !pieces_bytes.len().is_multiple_of(20) {
        return Err("Torrent `pieces` dizisi 20 baytın katı değil.".into());
    }
    let (hash_chunks, _) = pieces_bytes.as_chunks::<20>();
    let piece_hashes: Vec<[u8; 20]> = hash_chunks.to_vec();

    let mut files = Vec::new();
    let mut total_size = 0u64;
    let mut is_multi_file = info.get("files").is_some();
    // Saf v2 (BEP 52): `files` / `length` yok, dosyalar `file tree` içinde. Melez torrent'te
    // v1 listesi zaten var ve aynı dosyaları anlatır.
    let v2_tree = info
        .get("file tree")
        .and_then(BValue::as_dict)
        .filter(|_| info.get("files").is_none() && info.get("length").is_none());
    let mut v2_pieces = Vec::new();
    if let Some(tree) = v2_tree {
        let mut out = Vec::new();
        crate::manager::bt_extra::walk_file_tree(tree, &mut Vec::new(), &mut out)?;
        if out.is_empty() {
            return Err("Torrent `file tree` içinde dosya yok.".into());
        }
        if pieces_bytes.is_empty() {
            v2_pieces = v2_piece_list(&root, &out, piece_length)?;
        }
        is_multi_file = !(out.len() == 1 && out[0].rel_path == name);
        for (idx, f) in out.into_iter().enumerate() {
            total_size = total_size.saturating_add(f.size);
            files.push(TorrentMetaFile {
                index: idx,
                rel_path: f.rel_path,
                size: f.size,
                pad: false,
            });
        }
        // Saf v2'de eşler torrent'i SHA-256 özetinin ilk 20 baytıyla tanır (magnet `btmh` ile
        // aynı); v1 SHA-1'i hiçbir yerde geçmez, göstermek yanıltır.
        if pieces_bytes.is_empty()
            && let Some(v2) = &info_hash_v2
        {
            info_hash = v2[..40].to_string();
        }
    } else if let Some(flist) = info.get("files").and_then(|v| v.as_list()) {
        for (idx, f) in flist.iter().enumerate() {
            let len = f
                .get("length")
                .and_then(|v| v.as_i64())
                .and_then(|n| u64::try_from(n).ok())
                .ok_or("Dosya boyutu eksik")?;
            let segs: Vec<String> = f
                .get("path")
                .and_then(|v| v.as_list())
                .ok_or("Dosya yolu eksik")?
                .iter()
                .filter_map(|p| p.as_str())
                .collect();
            let rel = validate_torrent_rel_path(&segs)?;
            let pad = f
                .get("attr")
                .and_then(|v| v.as_bytes())
                .is_some_and(|a| a.contains(&b'p'));
            total_size = total_size.saturating_add(len);
            files.push(TorrentMetaFile {
                index: idx,
                rel_path: rel,
                size: len,
                pad,
            });
        }
    } else {
        let len = info
            .get("length")
            .and_then(|v| v.as_i64())
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0);
        total_size = len;
        files.push(TorrentMetaFile {
            index: 0,
            rel_path: name.clone(),
            size: len,
            pad: false,
        });
    }

    let mut trackers = Vec::new();
    if let Some(a) = root.get("announce").and_then(|v| v.as_str())
        && !a.trim().is_empty()
    {
        trackers.push(a.trim().to_string());
    }
    if let Some(tiers) = root.get("announce-list").and_then(|v| v.as_list()) {
        for tier in tiers {
            if let Some(urls) = tier.as_list() {
                for u in urls {
                    if let Some(s) = u.as_str() {
                        let t = s.trim().to_string();
                        if !t.is_empty() && !trackers.contains(&t) {
                            trackers.push(t);
                        }
                    }
                }
            }
        }
    }

    let private = info.get("private").and_then(|v| v.as_i64()) == Some(1);
    let comment = root.get("comment").and_then(|v| v.as_str());
    let mut web_seeds = Vec::new();
    match root.get("url-list") {
        Some(BValue::List(l)) => {
            for u in l {
                if let Some(u) = u.as_str() {
                    push_web_seed(&mut web_seeds, &u);
                }
            }
        }
        Some(v) => {
            if let Some(u) = v.as_str() {
                push_web_seed(&mut web_seeds, &u);
            }
        }
        None => {}
    }
    let piece_count: u64 = if !piece_hashes.is_empty() {
        piece_hashes.len() as u64
    } else if v2_tree.is_some() {
        // Saf v2: her dosya kendi parçalarıyla (parça sınırından başlar).
        files
            .iter()
            .map(|f| f.size.div_ceil(piece_length))
            .fold(0, u64::saturating_add)
    } else {
        total_size.div_ceil(piece_length)
    };
    // Her parçanın en az 20 baytlık özeti olur: uydurma boyutlu torrent, parça haritası için
    // gigabaytlarca bellek ayırtıp uygulamayı düşürmesin.
    if piece_count > MAX_TORRENT_BYTES as u64 / 20 {
        return Err("Torrentin parça sayısı gerçekçi değil; reddedildi.".into());
    }
    let piece_count = piece_count as usize;

    Ok(TorrentMeta {
        info_hash,
        info_hash_v2,
        name,
        total_size,
        piece_length,
        piece_count,
        piece_hashes,
        files,
        trackers,
        private,
        comment,
        is_multi_file,
        web_seeds,
        v2_pieces,
    })
}

/// Saf v2 parça listesi: dosya sırasıyla, bir parçadan büyük dosyalar için `piece layers`
/// (kökle tutarlılığı denetlenir), küçük dosyalar için `pieces root`. Katman eksikse boş liste.
fn v2_piece_list(
    root: &BValue,
    files: &[crate::manager::bt_extra::Bep52File],
    piece_length: u64,
) -> Result<Vec<V2Piece>, String> {
    use crate::manager::bt_extra::root_from_piece_layer;
    if !piece_length.is_power_of_two() || piece_length < 16 * 1024 {
        return Err("v2 torrent parça boyutu 2'nin kuvveti ve en az 16 KiB olmalı.".into());
    }
    let layers = root.get("piece layers").and_then(BValue::as_dict);
    let mut out = Vec::new();
    for f in files {
        if f.size == 0 {
            continue;
        }
        let root_hex = f
            .pieces_root_hex
            .as_deref()
            .ok_or("v2 torrentte dosyanın `pieces root`'u yok.")?;
        if f.size <= piece_length {
            out.push(V2Piece {
                hash: root_hex.to_string(),
                whole_file: true,
            });
            continue;
        }
        let root_bytes = hex::decode(root_hex).map_err(|e| e.to_string())?;
        let Some(layer) = layers
            .and_then(|l| l.get(root_bytes.as_slice()))
            .and_then(BValue::as_bytes)
        else {
            return Ok(Vec::new());
        };
        let want = f.size.div_ceil(piece_length) as usize;
        let (hashes, rest) = layer.as_chunks::<32>();
        if !rest.is_empty() || hashes.len() != want {
            return Err("v2 torrentte parça katmanı dosya boyutuyla uyuşmuyor.".into());
        }
        if root_from_piece_layer(hashes, piece_length as usize)[..] != root_bytes[..] {
            return Err("v2 torrentte parça katmanı dosyanın köküyle uyuşmuyor.".into());
        }
        out.extend(hashes.iter().map(|h| V2Piece {
            hash: hex::encode(h),
            whole_file: false,
        }));
    }
    Ok(out)
}

/// En çok bu kadar WebSeed adresi saklanır (kötü niyetli torrent binlerce adres koyamasın).
pub const MAX_WEB_SEEDS: usize = 8;

/// Yalnızca `http(s)://` WebSeed adreslerini, tekrarsız ve sınırlı sayıda ekler.
pub fn push_web_seed(out: &mut Vec<String>, raw: &str) {
    let u = raw.trim();
    let lower = u.to_ascii_lowercase();
    if (lower.starts_with("http://") || lower.starts_with("https://"))
        && u.len() <= 2048
        && out.len() < MAX_WEB_SEEDS
        && !out.iter().any(|x| x == u)
    {
        out.push(u.to_string());
    }
}

/// Magnet URI çözümler (`btih` hex/base32 + `btmh` v2).
pub fn parse_magnet(raw: &str) -> Result<MagnetLink, String> {
    let trimmed = raw.trim();
    if !trimmed.to_ascii_lowercase().starts_with("magnet:?") {
        return Err("Geçerli bir magnet:? bağlantısı değil.".into());
    }
    let u = Url::parse(trimmed).map_err(|_| "Magnet bağlantısı ayrıştırılamadı.")?;
    let mut btih = None;
    let mut btmh = None;
    let mut name = None;
    let mut trackers = Vec::new();
    let mut exact_length = None;
    let mut web_seeds = Vec::new();

    for (k, v) in u.query_pairs() {
        match k.as_ref() {
            "xt" => {
                let low = v.to_ascii_lowercase();
                if let Some(h) = low.strip_prefix("urn:btih:") {
                    if h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
                        btih = Some(h.to_string());
                    } else if h.len() == 32
                        && let Some(dec) = decode_base32(h)
                        && dec.len() == 20
                    {
                        btih = Some(hex::encode(dec));
                    }
                } else if let Some(h) = low.strip_prefix("urn:btmh:1220")
                    && h.len() == 64
                    && h.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    btmh = Some(h.to_string());
                }
            }
            "dn" if !v.trim().is_empty() => name = Some(v.into_owned()),
            "tr" if !v.trim().is_empty() => {
                let tr = v.trim().to_string();
                if !trackers.contains(&tr) {
                    trackers.push(tr);
                }
            }
            "xl" => exact_length = v.parse::<u64>().ok(),
            "ws" => push_web_seed(&mut web_seeds, &v),
            _ => {}
        }
    }

    let info_hash = btih
        .or_else(|| btmh.as_ref().map(|h| h[..40].to_string()))
        .ok_or("Magnet bağlantısında geçerli info hash (btih/btmh) yok.")?;
    Ok(MagnetLink {
        info_hash,
        info_hash_v2: btmh,
        name,
        trackers,
        exact_length,
        web_seeds,
    })
}

fn decode_base32(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0u8;
    for ch in s.bytes() {
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a',
            b'2'..=b'7' => ch - b'2' + 26,
            b'=' => continue,
            _ => return None,
        };
        buf = (buf << 5) | (val as u32);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// K03: Torrent için standart `magnet:?` bağlantısı üretir.
pub fn build_magnet_uri(info_hash: &str, name: &str, trackers: &[String]) -> String {
    build_magnet_uri_v2(info_hash, None, name, trackers)
}

/// BEP 52 magnet'i: saf v2'de yalnızca `btmh` (SHA-256), melezde `btih` ve `btmh` birlikte.
/// Saf v2'nin kısaltılmış özetini `btih` diye yazmak başka istemcilerde açılmayan bağlantı üretir.
pub fn build_magnet_uri_v2(
    info_hash: &str,
    info_hash_v2: Option<&str>,
    name: &str,
    trackers: &[String],
) -> String {
    let mut out = match info_hash_v2 {
        Some(v2) if v2.starts_with(info_hash) => format!("magnet:?xt=urn:btmh:1220{v2}"),
        Some(v2) => format!("magnet:?xt=urn:btih:{info_hash}&xt=urn:btmh:1220{v2}"),
        None => format!("magnet:?xt=urn:btih:{info_hash}"),
    };
    if !name.trim().is_empty() {
        out.push_str("&dn=");
        out.push_str(
            &percent_encoding::utf8_percent_encode(name.trim(), percent_encoding::NON_ALPHANUMERIC)
                .to_string(),
        );
    }
    for tr in trackers {
        if !tr.trim().is_empty() {
            out.push_str("&tr=");
            out.push_str(
                &percent_encoding::utf8_percent_encode(
                    tr.trim(),
                    percent_encoding::NON_ALPHANUMERIC,
                )
                .to_string(),
            );
        }
    }
    out
}

/// K07: Dosya veya klasörden geçerli BitTorrent v1 `.torrent` baytları üretir.
pub fn create_torrent(
    source: &Path,
    trackers: &[String],
    piece_length_opt: Option<u64>,
    private: bool,
    comment: Option<&str>,
) -> Result<(Vec<u8>, TorrentMeta), String> {
    if !source.exists() {
        return Err("Kaynak dosya veya klasör bulunamadı.".into());
    }
    let root_name = source
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .ok_or("Kaynak adı alınamadı.")?;

    let mut file_paths: Vec<(Vec<String>, PathBuf, u64)> = Vec::new();
    let mut total_size = 0u64;
    if source.is_file() {
        let len = fs::metadata(source).map_err(|e| e.to_string())?.len();
        total_size = len;
        file_paths.push((vec![root_name.clone()], source.to_path_buf(), len));
    } else {
        collect_dir_files(source, source, &mut file_paths)?;
        file_paths.sort_by(|a, b| a.0.cmp(&b.0));
        if file_paths.is_empty() {
            return Err("Klasörde .torrent'e eklenecek dosya yok.".into());
        }
        for (_, _, sz) in &file_paths {
            total_size = total_size.saturating_add(*sz);
        }
    }

    // Geçersiz boyut sessizce değiştirilmez; kullanıcı istediği şeyin olmadığını bilmeli.
    let piece_length = match piece_length_opt {
        Some(p) if (16 * 1024..=64 * 1024 * 1024).contains(&p) && p.is_power_of_two() => p,
        Some(p) => {
            return Err(format!(
                "Parça boyutu {} KiB olamaz: 16 KiB ile 64 MiB arasında 2'nin kuvveti olmalı (16, 32, 64, … 65536).",
                p / 1024
            ));
        }
        None => auto_piece_length(total_size),
    };

    // Parça SHA-1 özetlerini sırayla hesapla (dosyalar arası sürekli akış)
    let mut pieces = Vec::new();
    let mut piece_buf = Vec::with_capacity(piece_length as usize);
    let mut chunk = [0u8; 64 * 1024];
    for (_, path, _) in &file_paths {
        let mut f = File::open(path).map_err(|e| e.to_string())?;
        loop {
            let n = f.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let mut off = 0usize;
            while off < n {
                let need = (piece_length as usize) - piece_buf.len();
                let take = need.min(n - off);
                piece_buf.extend_from_slice(&chunk[off..off + take]);
                off += take;
                if piece_buf.len() == piece_length as usize {
                    pieces.extend_from_slice(&sha1_digest(&piece_buf));
                    piece_buf.clear();
                }
            }
        }
    }
    if !piece_buf.is_empty() {
        pieces.extend_from_slice(&sha1_digest(&piece_buf));
    }

    let mut info = BTreeMap::new();
    info.insert(
        b"name".to_vec(),
        BValue::Bytes(root_name.as_bytes().to_vec()),
    );
    info.insert(b"piece length".to_vec(), BValue::Int(piece_length as i64));
    info.insert(b"pieces".to_vec(), BValue::Bytes(pieces));
    if private {
        info.insert(b"private".to_vec(), BValue::Int(1));
    }
    if source.is_file() {
        info.insert(b"length".to_vec(), BValue::Int(total_size as i64));
    } else {
        let mut flist = Vec::new();
        for (segs, _, sz) in &file_paths {
            let mut fd = BTreeMap::new();
            fd.insert(b"length".to_vec(), BValue::Int(*sz as i64));
            fd.insert(
                b"path".to_vec(),
                BValue::List(
                    segs.iter()
                        .map(|s| BValue::Bytes(s.as_bytes().to_vec()))
                        .collect(),
                ),
            );
            flist.push(BValue::Dict(fd));
        }
        info.insert(b"files".to_vec(), BValue::List(flist));
    }

    let mut root = BTreeMap::new();
    root.insert(
        b"created by".to_vec(),
        BValue::Bytes(CLIENT_USER_AGENT.as_bytes().to_vec()),
    );
    root.insert(
        b"creation date".to_vec(),
        BValue::Int(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        ),
    );
    if let Some(c) = comment.map(str::trim).filter(|s| !s.is_empty()) {
        root.insert(b"comment".to_vec(), BValue::Bytes(c.as_bytes().to_vec()));
    }
    if let Some(first) = trackers.first() {
        root.insert(
            b"announce".to_vec(),
            BValue::Bytes(first.as_bytes().to_vec()),
        );
    }
    if trackers.len() > 1 {
        let tiers = trackers
            .iter()
            .map(|t| BValue::List(vec![BValue::Bytes(t.as_bytes().to_vec())]))
            .collect();
        root.insert(b"announce-list".to_vec(), BValue::List(tiers));
    }
    root.insert(b"info".to_vec(), BValue::Dict(info));

    let bytes = encode_bencode(&BValue::Dict(root));
    let meta = parse_torrent(&bytes)?;
    Ok((bytes, meta))
}

fn auto_piece_length(total: u64) -> u64 {
    let mut p = 16 * 1024u64;
    while p < 16 * 1024 * 1024 && total / p > 1500 {
        p *= 2;
    }
    p
}

fn collect_dir_files(
    base: &Path,
    dir: &Path,
    out: &mut Vec<(Vec<String>, PathBuf, u64)>,
) -> Result<(), String> {
    for ent in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let p = ent.path();
        let meta = fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_dir_files(base, &p, out)?;
        } else if meta.is_file() {
            let rel = p.strip_prefix(base).map_err(|e| e.to_string())?;
            let segs: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push((segs, p, meta.len()));
        }
    }
    Ok(())
}

// ============================================================================
// K06 Güvenlik: IP Blocklist (P2P / CIDR) & SSRF koruması
// ============================================================================

#[derive(Debug, Default, Clone)]
pub struct IpBlocklist {
    v4: Vec<(u32, u32)>,
    v6: Vec<(u128, u128)>,
}

impl IpBlocklist {
    pub fn parse(text: &str) -> Self {
        let mut bl = Self::default();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            // P2P biçimi: `Açıklama:1.2.3.0-1.2.3.255`
            let spec = match line.rsplit_once(':') {
                Some((_, rhs)) if rhs.contains('-') => rhs.trim(),
                _ => line,
            };
            if let Some((a, b)) = spec.split_once('-') {
                if let (Ok(ip1), Ok(ip2)) =
                    (a.trim().parse::<Ipv4Addr>(), b.trim().parse::<Ipv4Addr>())
                {
                    let s = u32::from(ip1);
                    let e = u32::from(ip2);
                    if s <= e {
                        bl.v4.push((s, e));
                    }
                } else if let (Ok(ip1), Ok(ip2)) =
                    (a.trim().parse::<Ipv6Addr>(), b.trim().parse::<Ipv6Addr>())
                {
                    let s = u128::from(ip1);
                    let e = u128::from(ip2);
                    if s <= e {
                        bl.v6.push((s, e));
                    }
                }
            } else if let Some((addr, prefix)) = spec.split_once('/') {
                if let (Ok(ip), Ok(p)) = (
                    addr.trim().parse::<Ipv4Addr>(),
                    prefix.trim().parse::<u32>(),
                ) && p <= 32
                {
                    let mask = if p == 0 { 0 } else { !0u32 << (32 - p) };
                    let start = u32::from(ip) & mask;
                    let end = start | !mask;
                    bl.v4.push((start, end));
                } else if let (Ok(ip), Ok(p)) = (
                    addr.trim().parse::<Ipv6Addr>(),
                    prefix.trim().parse::<u32>(),
                ) && p <= 128
                {
                    let mask = if p == 0 { 0 } else { !0u128 << (128 - p) };
                    let start = u128::from(ip) & mask;
                    let end = start | !mask;
                    bl.v6.push((start, end));
                }
            } else if let Ok(ip) = spec.parse::<Ipv4Addr>() {
                let n = u32::from(ip);
                bl.v4.push((n, n));
            } else if let Ok(ip) = spec.parse::<Ipv6Addr>() {
                let n = u128::from(ip);
                bl.v6.push((n, n));
            }
        }
        bl.v4 = merge_u32_ranges(bl.v4);
        bl.v6 = merge_u128_ranges(bl.v6);
        bl
    }

    pub fn is_blocked(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => {
                let n = u32::from(v4);
                let idx = self.v4.partition_point(|&(_, end)| end < n);
                self.v4.get(idx).is_some_and(|&(s, e)| n >= s && n <= e)
            }
            IpAddr::V6(v6) => {
                if let Some(m) = v6.to_ipv4_mapped() {
                    return self.is_blocked(IpAddr::V4(m));
                }
                let n = u128::from(v6);
                let idx = self.v6.partition_point(|&(_, end)| end < n);
                self.v6.get(idx).is_some_and(|&(s, e)| n >= s && n <= e)
            }
        }
    }

    pub fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn merge_u32_ranges(mut v: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    v.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (s, e) in v {
        if let Some(last) = out.last_mut()
            && s <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(e);
        } else {
            out.push((s, e));
        }
    }
    out
}

fn merge_u128_ranges(mut v: Vec<(u128, u128)>) -> Vec<(u128, u128)> {
    v.sort_unstable();
    let mut out: Vec<(u128, u128)> = Vec::new();
    for (s, e) in v {
        if let Some(last) = out.last_mut()
            && s <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(e);
        } else {
            out.push((s, e));
        }
    }
    out
}

/// K06: SSRF koruması — yerel ağdaki / kendi makinedeki eş ve tracker'lara bağlanmayı engeller
/// (yerel eş keşfi açık değilse) ve IP blocklist'e uyar.
pub fn is_allowed_peer(ip: IpAddr, blocklist: &IpBlocklist, allow_local: bool) -> bool {
    if blocklist.is_blocked(ip) {
        return false;
    }
    if allow_local {
        return !ip.is_loopback() && !ip.is_unspecified();
    }
    is_public_ip(ip)
}

pub fn is_allowed_tracker_url(raw: &str) -> bool {
    let Ok(u) = Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(u.scheme(), "http" | "https" | "udp") {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".internal")
    {
        return false;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return is_public_ip(ip);
    }
    h.contains('.')
}
