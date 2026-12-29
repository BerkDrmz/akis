//! Dosya bütünlüğü (B11): MD5, SHA-1, SHA-256, SHA-512, CRC32 ve sunucunun bildirdiği özetler.
//!
//! Sunucu özetleri yanıt başlıklarından kendiliğinden alınır:
//! - `Repr-Digest` (RFC 9530) ve `Digest` (RFC 3230): tüm dosyanın özeti; aralık yanıtında da geçerli.
//! - `x-goog-hash`: Google Cloud Storage, tüm nesnenin MD5'i (`crc32c` desteklenmez).
//! - `Content-MD5` ve `Content-Digest`: yanıt gövdesinin özeti; yalnızca tam (200) yanıtta dosyanınkidir.
//!
//! Uyuşmazlık indirmeyi düşürmez: dosya yayımlanır, sonuç kayıtta durur ve arayüz uyarır.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use md5::Md5;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::links::base64_decode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Algo {
    Md5,
    Sha1,
    Sha256,
    Sha512,
    Crc32,
}

impl Algo {
    pub const ALL: [Algo; 5] = [
        Algo::Md5,
        Algo::Sha1,
        Algo::Sha256,
        Algo::Sha512,
        Algo::Crc32,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Algo::Md5 => "MD5",
            Algo::Sha1 => "SHA-1",
            Algo::Sha256 => "SHA-256",
            Algo::Sha512 => "SHA-512",
            Algo::Crc32 => "CRC32",
        }
    }

    /// Özetin bayt uzunluğu.
    pub fn bytes(self) -> usize {
        match self {
            Algo::Md5 => 16,
            Algo::Sha1 => 20,
            Algo::Sha256 => 32,
            Algo::Sha512 => 64,
            Algo::Crc32 => 4,
        }
    }

    /// Başlıklardaki ad: `sha-256`, `SHA256`, `md5`, `sha` (RFC 3230'da SHA-1) …
    pub fn parse(name: &str) -> Option<Algo> {
        match name
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_'], "")
            .as_str()
        {
            "md5" => Some(Algo::Md5),
            "sha" | "sha1" => Some(Algo::Sha1),
            "sha256" => Some(Algo::Sha256),
            "sha512" => Some(Algo::Sha512),
            "crc32" => Some(Algo::Crc32),
            _ => None,
        }
    }

    /// Onaltılık metnin uzunluğundan algoritma (yapıştırılan özet için). CRC32 ile karışmasın
    /// diye 8 karakter CRC32 sayılır.
    pub fn guess(hex: &str) -> Option<Algo> {
        Algo::ALL.into_iter().find(|a| a.bytes() * 2 == hex.len())
    }
}

/// Doğrulanan bir özet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub algo: Algo,
    /// Beklenen değer (küçük harf onaltılık).
    pub expected: String,
    pub source: Source,
    pub ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Yanıt başlığından (başlığın adıyla).
    Server,
    /// Kullanıcının yapıştırdığı değer.
    User,
}

enum Hasher {
    Md5(Md5),
    /// SHA ailesi `ring` ile: işlemcinin SHA komutlarını kullanır (ARMv8/SHA-NI), `sha2`'nin
    /// yazılım hesabından birkaç kat hızlı. Büyük dosyada indirme sonrası bekleme buradan.
    Sha(ring::digest::Context),
    Crc32(crc32fast::Hasher),
}

impl Hasher {
    fn new(a: Algo) -> Self {
        match a {
            Algo::Md5 => Hasher::Md5(Md5::new()),
            Algo::Sha1 => Hasher::Sha(ring::digest::Context::new(
                &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
            )),
            Algo::Sha256 => Hasher::Sha(ring::digest::Context::new(&ring::digest::SHA256)),
            Algo::Sha512 => Hasher::Sha(ring::digest::Context::new(&ring::digest::SHA512)),
            Algo::Crc32 => Hasher::Crc32(crc32fast::Hasher::new()),
        }
    }

    fn update(&mut self, b: &[u8]) {
        match self {
            Hasher::Md5(h) => h.update(b),
            Hasher::Sha(h) => h.update(b),
            Hasher::Crc32(h) => h.update(b),
        }
    }

    fn finish(self) -> String {
        match self {
            Hasher::Md5(h) => hex::encode(h.finalize()),
            Hasher::Sha(h) => hex::encode(h.finish()),
            Hasher::Crc32(h) => format!("{:08x}", h.finalize()),
        }
    }
}

/// Yeni bir indirmede sadece yazması biten, kesintisiz aralığı sırayla oku.
/// İlerideki segmentleri bellekte tutmaz. Özet, tam dosya boyutuna gelince hazırdır.
pub(crate) struct PrefixHash {
    file: File,
    pos: u64,
    hash: Hasher,
    buf: Vec<u8>,
}

impl PrefixHash {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: File::open(path)?,
            pos: 0,
            hash: Hasher::new(Algo::Sha256),
            buf: vec![0; 1 << 20],
        })
    }

    pub(crate) fn advance(&mut self, end: u64) -> io::Result<()> {
        while self.pos < end {
            let n = (end - self.pos).min(self.buf.len() as u64) as usize;
            self.file.read_exact(&mut self.buf[..n])?;
            self.hash.update(&self.buf[..n]);
            self.pos += n as u64;
        }
        Ok(())
    }

    pub(crate) fn finish(mut self, size: u64) -> io::Result<Vec<(Algo, String)>> {
        if self.pos > size || self.file.metadata()?.len() != size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "dosya boyutu değişti",
            ));
        }
        // Son dilim zaten ayrılmış tampona sığıyorsa yeni bir okuma
        // iş parçacığı açmadan aynı dosya imlecinden tamamla.
        if size - self.pos <= self.buf.len() as u64 {
            self.advance(size)?;
            return Ok(vec![(Algo::Sha256, self.hash.finish())]);
        }
        // Son eksik segment kapanınca ardında büyük bir hazır alan kalabilir.
        // Aynı imleçten, okuma ile hesabı örtüştüren normal yolla devam et.
        drop(self.buf);
        hash_open(self.file, vec![Algo::Sha256], vec![self.hash], None)
    }
}

/// Dosyayı bir kez okuyup istenen özetleri hesaplar (küçük harf onaltılık, istenen sırayla).
/// `stop` true olunca `Interrupted` hatasıyla bırakır.
pub fn hash_file(
    path: &Path,
    algos: &[Algo],
    stop: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<Vec<(Algo, String)>> {
    let mut list: Vec<Algo> = Vec::new();
    for a in algos {
        if !list.contains(a) {
            list.push(*a);
        }
    }
    let mut hs: Vec<_> = list.iter().map(|a| Hasher::new(*a)).collect();
    let mut f = File::open(path)?;
    // Tek okuma tamponuna sığan dosyada paralel okuyucu kazandırmaz.
    // Boyutu yalnızca yol seçmek için kullan, sonuna kadar oku.
    if f.metadata()?.len() <= 1 << 20 {
        let mut buf = vec![0; 64 << 10];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "durduruldu"));
            }
            for h in &mut hs {
                h.update(&buf[..n]);
            }
        }
        return Ok(list
            .into_iter()
            .zip(hs.into_iter().map(Hasher::finish))
            .collect());
    }
    hash_open(f, list, hs, stop)
}

fn hash_open(
    mut f: File,
    list: Vec<Algo>,
    mut hs: Vec<Hasher>,
    stop: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<Vec<(Algo, String)>> {
    let stopped = || stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
    // Okuma ayrı iş parçacığında: disk okurken özet hesaplanır (iki iş üst üste biner).
    // Arabellekler iki kanal arasında döner; bellek en fazla 3 MB.
    let (full_tx, full_rx) = std::sync::mpsc::sync_channel::<(Vec<u8>, usize)>(2);
    let (free_tx, free_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    for _ in 0..3 {
        free_tx.send(vec![0u8; 1 << 20]).ok();
    }
    std::thread::scope(|sc| -> io::Result<()> {
        let reader = sc.spawn(move || -> io::Result<()> {
            while let Ok(mut buf) = free_rx.recv() {
                let n = f.read(&mut buf)?;
                if full_tx.send((buf, n)).is_err() || n == 0 {
                    break;
                }
            }
            Ok(())
        });
        let mut result = Ok(());
        for (buf, n) in full_rx.iter() {
            if n == 0 {
                break;
            }
            if stopped() {
                result = Err(io::Error::new(io::ErrorKind::Interrupted, "durduruldu"));
                break;
            }
            for h in &mut hs {
                h.update(&buf[..n]);
            }
            let _ = free_tx.send(buf);
        }
        // Okuyucu kanal kapanınca çıkar (erken bırakışta da).
        drop(free_tx);
        drop(full_rx);
        let read = reader
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("özet okuyucusu durdu")));
        result.and(read)
    })?;
    Ok(list
        .into_iter()
        .zip(hs.into_iter().map(Hasher::finish))
        .collect())
}

/// Onaltılık (büyük/küçük harf, boşluk veya `:` ayırıcılı) ya da base64 özeti küçük harf
/// onaltılığa çevirir. Uzunluk algoritmaya uymazsa `None`.
pub fn normalize(algo: Algo, value: &str) -> Option<String> {
    let v = value.trim().trim_matches(|c| c == '"' || c == ':');
    let hex: String = v
        .chars()
        .filter(|c| !matches!(c, ' ' | ':' | '-'))
        .collect();
    if hex.len() == algo.bytes() * 2 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(hex.to_ascii_lowercase());
    }
    base64_decode(v)
        .filter(|b| b.len() == algo.bytes())
        .map(hex::encode)
}

/// Yapıştırılan özetten algoritma ve değer (onaltılık uzunluğuna göre).
pub fn parse_user(value: &str) -> Option<(Algo, String)> {
    let hex: String = value
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | ':' | '-'))
        .collect();
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let a = Algo::guess(&hex)?;
    Some((a, hex.to_ascii_lowercase()))
}

/// Yanıt başlıklarındaki dosya özetleri. `full_body`: yanıt tüm dosyayı taşıyor (200).
/// Aynı algoritmadan ilk bulunan alınır.
pub fn server_digests(h: &reqwest::header::HeaderMap, full_body: bool) -> Vec<(Algo, String)> {
    let mut out: Vec<(Algo, String)> = Vec::new();
    let mut push = |a: Algo, v: &str| {
        if !out.iter().any(|(x, _)| *x == a)
            && let Some(hex) = normalize(a, v)
        {
            out.push((a, hex));
        }
    };
    let values = |name: &str| -> Vec<String> {
        h.get_all(name)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(',').map(|s| s.trim().to_string()))
            .collect()
    };
    let mut dict = |name: &str| {
        for item in values(name) {
            if let Some((k, v)) = item.split_once('=')
                && let Some(a) = Algo::parse(k)
            {
                push(a, v);
            }
        }
    };
    dict("repr-digest");
    dict("digest");
    dict("x-goog-hash");
    if full_body {
        dict("content-digest");
        for v in values("content-md5") {
            push(Algo::Md5, &v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    #[test]
    fn hashes_known_values_in_one_pass() {
        let fixture = crate::test_support::fixture("sum");
        let p = fixture.path().join("veri.bin");
        std::fs::write(&p, b"abc").unwrap();
        let r = hash_file(&p, &Algo::ALL, None).unwrap();
        let get = |a| r.iter().find(|(x, _)| *x == a).unwrap().1.clone();
        assert_eq!(get(Algo::Md5), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(get(Algo::Sha1), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            get(Algo::Sha256),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(get(Algo::Sha512).starts_with("ddaf35a193617aba"));
        assert_eq!(get(Algo::Crc32), "352441c2");
    }

    /// Okuma iş parçacığı ve dönen arabellekler: birkaç arabellek dolusu, tam katı olmayan boyut.
    #[test]
    fn large_file_matches_reference_and_stops() {
        use sha2::{Sha256, Sha512};
        let fixture = crate::test_support::fixture("sum-big");
        let p = fixture.path().join("veri.bin");
        let body: Vec<u8> = (0..(7 << 20) + 12_345u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        std::fs::write(&p, &body).unwrap();
        let r = hash_file(&p, &[Algo::Sha256, Algo::Sha512, Algo::Md5], None).unwrap();
        assert_eq!(r[0].1, hex::encode(Sha256::digest(&body)));
        assert_eq!(r[1].1, hex::encode(Sha512::digest(&body)));
        assert_eq!(r[2].1, hex::encode(Md5::digest(&body)));
        let mut prefix = PrefixHash::open(&p).unwrap();
        prefix.advance(20_017).unwrap();
        prefix.advance(3 << 20).unwrap();
        prefix.advance(3 << 20).unwrap();
        assert_eq!(prefix.finish(body.len() as u64).unwrap()[0], r[0]);
        let short = PrefixHash::open(&p).unwrap();
        assert!(short.finish(body.len() as u64 - 1).is_err());
        let stop = std::sync::atomic::AtomicBool::new(true);
        let e = hash_file(&p, &[Algo::Sha256], Some(&stop)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn short_files_and_final_prefix_buffer_match_the_whole_file() {
        let fixture = crate::test_support::fixture("sum-boundary");
        let p = fixture.path().join("veri.bin");
        let mib = 1 << 20;
        let body: Vec<_> = (0..=mib).map(|i| (i % 251) as u8).collect();
        for n in [0, 1, 56_748, 65_537, mib, mib + 1] {
            std::fs::write(&p, &body[..n]).unwrap();
            let sum = hash_file(&p, &[Algo::Sha256, Algo::Sha256], None).unwrap();
            assert_eq!(
                sum,
                [(Algo::Sha256, hex::encode(sha2::Sha256::digest(&body[..n])))]
            );
            for pos in [0, n.min(1), n] {
                let mut prefix = PrefixHash::open(&p).unwrap();
                prefix.advance(pos as u64).unwrap();
                assert_eq!(prefix.finish(n as u64).unwrap(), sum);
            }
        }
        std::fs::write(&p, b"short").unwrap();
        let stop = std::sync::atomic::AtomicBool::new(true);
        assert_eq!(
            hash_file(&p, &[Algo::Sha256], Some(&stop))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn reads_server_digest_headers() {
        let mut h = HeaderMap::new();
        // "abc" özetleri, base64.
        h.insert(
            "repr-digest",
            HeaderValue::from_static("sha-256=:ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=:"),
        );
        h.append(
            "digest",
            HeaderValue::from_static("MD5=kAFQmDzST7DWlj99KOF/cg==, unknown=x"),
        );
        h.append("x-goog-hash", HeaderValue::from_static("crc32c=n03x6A=="));
        h.append(
            "x-goog-hash",
            HeaderValue::from_static("md5=AAAAAAAAAAAAAAAAAAAAAA=="),
        );
        h.insert(
            "content-md5",
            HeaderValue::from_static("AAAAAAAAAAAAAAAAAAAAAA=="),
        );
        let d = server_digests(&h, false);
        assert_eq!(
            d,
            [
                (
                    Algo::Sha256,
                    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()
                ),
                (Algo::Md5, "900150983cd24fb0d6963f7d28e17f72".into()),
            ]
        );

        // Aralık yanıtında Content-MD5 parçanındır; yalnızca tam yanıtta alınır.
        let mut h = HeaderMap::new();
        h.insert(
            "content-md5",
            HeaderValue::from_static("kAFQmDzST7DWlj99KOF/cg=="),
        );
        assert!(server_digests(&h, false).is_empty());
        assert_eq!(server_digests(&h, true)[0].0, Algo::Md5);
    }

    #[test]
    fn normalizes_pasted_values() {
        assert_eq!(
            parse_user(" 90:01:50:98:3C:D2:4F:B0:D6:96:3F:7D:28:E1:7F:72 "),
            Some((Algo::Md5, "900150983cd24fb0d6963f7d28e17f72".into()))
        );
        assert_eq!(
            parse_user("352441C2"),
            Some((Algo::Crc32, "352441c2".into()))
        );
        assert_eq!(parse_user("xyz"), None);
        assert_eq!(parse_user("abcd"), None);
        assert_eq!(
            normalize(Algo::Md5, "kAFQmDzST7DWlj99KOF/cg"),
            Some("900150983cd24fb0d6963f7d28e17f72".into())
        );
        assert_eq!(Algo::parse("SHA-512"), Some(Algo::Sha512));
        assert_eq!(Algo::parse("crc32c"), None);
    }
}
