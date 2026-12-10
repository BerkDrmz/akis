//! ZIP önizleme (A06): sunucudaki arşivin içindekiler listesini aralık istekleriyle okur,
//! yalnızca seçilen dosyaları indirip açar ve her birini arşivdeki CRC-32 ile doğrular.
//! Arşivin tamamı indirilmez; sunucunun aralık isteğini desteklemesi gerekir.
//!
//! Desteklenen: saklanmış (0) ve deflate (8) sıkıştırma, ZIP64. Şifreli girdiler ve
//! çok parçalı arşivler listelenir ama açılmaz. Arşivdeki klasör yolu dosya adına
//! taşınmaz: her dosya seçilen klasöre kendi adıyla (güvenli ada çevrilip) yazılır.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use futures_util::StreamExt;
use reqwest::{StatusCode, header};
use serde::Serialize;

use crate::download::{
    DownloadError, DownloadOptions, apply_headers, check_scheme, claim_part, net_error, or_cancel,
    total_from_headers,
};
use crate::{name, storage};

/// Sondan okunan parça: dizin sonu kaydı (22 bayt) + en uzun yorum (65 535) + ZIP64 bulucu.
const TAIL: u64 = 22 + 65_535 + 20;
/// İçindekiler listesi bundan büyükse okunmaz.
const MAX_DIRECTORY: u64 = 64 << 20;
const MAX_ENTRIES: usize = 200_000;

const EOCD: u32 = 0x0605_4b50;
const EOCD64: u32 = 0x0606_4b50;
const LOCATOR64: u32 = 0x0706_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

/// Arşivdeki bir girdi.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ZipEntry {
    /// Listedeki sırası; açarken bununla seçilir.
    pub index: usize,
    /// Arşiv içindeki tam yolu (`klasör/dosya.txt`).
    pub path: String,
    /// Açılmış boyut.
    pub size: u64,
    /// Sıkıştırılmış boyut (indirilecek bayt).
    pub compressed: u64,
    pub crc32: u32,
    pub dir: bool,
    pub encrypted: bool,
    /// Bu sürüm açabilir mi (klasör değil, şifresiz, saklanmış ya da deflate).
    pub supported: bool,
    #[serde(skip)]
    method: u16,
    #[serde(skip)]
    offset: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZipListing {
    /// Yönlendirmelerden sonraki adres.
    pub url: String,
    /// Arşivin boyutu.
    pub size: u64,
    pub entries: Vec<ZipEntry>,
}

/// Açılıp yayımlanan dosya.
#[derive(Debug, Clone, Serialize)]
pub struct Extracted {
    pub index: usize,
    pub path: PathBuf,
    pub size: u64,
}

fn refused(msg: impl Into<String>) -> DownloadError {
    DownloadError::Refused(msg.into())
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

struct Remote {
    http: reqwest::Client,
    url: reqwest::Url,
    headers: Vec<(String, String)>,
}

impl Remote {
    /// `[start, end]` aralığını ister; sunucu 206 ve aynı başlangıçla yanıtlamalı.
    async fn range(&self, start: u64, end: u64) -> Result<reqwest::Response, DownloadError> {
        let resp = apply_headers(self.http.get(self.url.clone()), &self.headers)
            .header(header::RANGE, format!("bytes={start}-{end}"))
            .send()
            .await?;
        match resp.status() {
            StatusCode::PARTIAL_CONTENT => {}
            StatusCode::OK => {
                return Err(refused(
                    "sunucu aralık isteğini desteklemiyor; arşivin içi önizlenemez",
                ));
            }
            s => return Err(DownloadError::Status(s.as_u16())),
        }
        let first = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split('-').next())
            .and_then(|v| v.trim().parse::<u64>().ok());
        if first != Some(start) {
            return Err(DownloadError::BadRange);
        }
        Ok(resp)
    }

    /// Küçük bir aralığı belleğe okur (en çok `end - start + 1` bayt).
    async fn read(&self, start: u64, end: u64) -> Result<Vec<u8>, DownloadError> {
        let want = (end - start + 1) as usize;
        let mut stream = self.range(start, end).await?.bytes_stream();
        let mut out = Vec::with_capacity(want.min(1 << 20));
        while let Some(chunk) = stream.next().await {
            out.extend_from_slice(&chunk?);
            if out.len() > want {
                return Err(DownloadError::BadRange);
            }
        }
        if out.len() != want {
            return Err(DownloadError::BadRange);
        }
        Ok(out)
    }
}

async fn open(opts: &DownloadOptions) -> Result<(Remote, u64), DownloadError> {
    let url = check_scheme(&opts.url, opts.allow_insecure_http)?;
    let http = opts
        .network
        .client_with(opts.allow_insecure_http, &opts.trusted_certs, None)
        .map_err(net_error)?;
    let mut remote = Remote {
        http,
        url,
        headers: opts.headers.clone(),
    };
    let resp = remote.range(0, 0).await?;
    let size = total_from_headers(resp.headers())
        .ok_or_else(|| refused("sunucu arşivin boyutunu bildirmedi"))?;
    // Sonraki istekler yönlendirmesiz son adrese gider.
    remote.url = resp.url().clone();
    Ok((remote, size))
}

/// Sunucudaki arşivin içindekiler listesini okur (iki üç küçük istek).
pub async fn list(opts: &DownloadOptions) -> Result<ZipListing, DownloadError> {
    let (remote, size) = open(opts).await?;
    let entries = directory(&remote, size).await?;
    Ok(ZipListing {
        url: remote.url.to_string(),
        size,
        entries,
    })
}

async fn directory(remote: &Remote, size: u64) -> Result<Vec<ZipEntry>, DownloadError> {
    const NOT_ZIP: &str = "dosya ZIP arşivi değil ya da sonu eksik";
    if size < 22 {
        return Err(refused(NOT_ZIP));
    }
    let tail_start = size.saturating_sub(TAIL);
    let tail = remote.read(tail_start, size - 1).await?;
    let at = (0..=tail.len() - 22)
        .rev()
        .find(|&i| {
            u32_at(&tail, i) == EOCD && i + 22 + u16_at(&tail, i + 20) as usize == tail.len()
        })
        .ok_or_else(|| refused(NOT_ZIP))?;
    let e = &tail[at..];
    let (mut disk, mut count, mut cd_size, mut cd_off) = (
        u16_at(e, 4) as u64 | u16_at(e, 6) as u64,
        u16_at(e, 10) as u64,
        u32_at(e, 12) as u64,
        u32_at(e, 16) as u64,
    );
    // ZIP64: değerlerden biri taşmışsa asıl kayıt bulucunun gösterdiği yerdedir.
    if (count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF)
        && at >= 20
        && u32_at(&tail, at - 20) == LOCATOR64
    {
        let rec = u64_at(&tail, at - 20 + 8);
        if rec + 56 > size {
            return Err(refused(NOT_ZIP));
        }
        let z = remote.read(rec, rec + 55).await?;
        if u32_at(&z, 0) != EOCD64 {
            return Err(refused(NOT_ZIP));
        }
        disk = u32_at(&z, 16) as u64 | u32_at(&z, 20) as u64;
        count = u64_at(&z, 32);
        cd_size = u64_at(&z, 40);
        cd_off = u64_at(&z, 48);
    }
    if disk != 0 {
        return Err(refused("çok parçalı ZIP arşivleri önizlenemez"));
    }
    if cd_size > MAX_DIRECTORY || count as usize > MAX_ENTRIES {
        return Err(refused("arşivin içindekiler listesi çok büyük"));
    }
    if cd_off + cd_size > size {
        return Err(refused(NOT_ZIP));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    // Liste sondan okunan parçanın içindeyse yeniden istenmez.
    let cd = if cd_off >= tail_start {
        let a = (cd_off - tail_start) as usize;
        tail[a..a + cd_size as usize].to_vec()
    } else {
        remote.read(cd_off, cd_off + cd_size - 1).await?
    };
    parse_directory(&cd, count as usize, cd_off)
}

fn parse_directory(cd: &[u8], count: usize, limit: u64) -> Result<Vec<ZipEntry>, DownloadError> {
    let bad = || refused("arşivin içindekiler listesi bozuk");
    let mut out = Vec::with_capacity(count);
    let mut i = 0;
    while out.len() < count {
        if i + 46 > cd.len() || u32_at(cd, i) != CENTRAL {
            return Err(bad());
        }
        let flags = u16_at(cd, i + 8);
        let method = u16_at(cd, i + 10);
        let crc32 = u32_at(cd, i + 16);
        let mut compressed = u32_at(cd, i + 20) as u64;
        let mut size = u32_at(cd, i + 24) as u64;
        let (n, x, c) = (
            u16_at(cd, i + 28) as usize,
            u16_at(cd, i + 30) as usize,
            u16_at(cd, i + 32) as usize,
        );
        let mut offset = u32_at(cd, i + 42) as u64;
        let end = i + 46 + n + x + c;
        if end > cd.len() {
            return Err(bad());
        }
        let raw = &cd[i + 46..i + 46 + n];
        // Bayrak 11: UTF-8. Değilse eski kod sayfası; ASCII dışı baytlar yaklaşık çevrilir.
        let path = String::from_utf8_lossy(raw).into_owned();
        // ZIP64 ek alanı: yalnızca taşan değerler, bu sırayla.
        let mut extra = &cd[i + 46 + n..i + 46 + n + x];
        while extra.len() >= 4 {
            let (id, len) = (u16_at(extra, 0), u16_at(extra, 2) as usize);
            if extra.len() < 4 + len {
                break;
            }
            if id == 0x0001 {
                let mut f = &extra[4..4 + len];
                for v in [&mut size, &mut compressed, &mut offset] {
                    if *v == 0xFFFF_FFFF && f.len() >= 8 {
                        *v = u64_at(f, 0);
                        f = &f[8..];
                    }
                }
            }
            extra = &extra[4 + len..];
        }
        if offset >= limit {
            return Err(bad());
        }
        let dir = path.ends_with('/') || path.ends_with('\\');
        let encrypted = flags & 1 != 0;
        out.push(ZipEntry {
            index: out.len(),
            path,
            size,
            compressed,
            crc32,
            dir,
            encrypted,
            supported: !dir && !encrypted && matches!(method, 0 | 8),
            method,
            offset,
        });
        i = end;
    }
    Ok(out)
}

/// Açılan baytları geçici dosyaya yazar; CRC'yi hesaplar, bildirilen boyutu aşarsa durur
/// (sıkıştırma bombasına karşı).
struct Sink<'a> {
    part: &'a storage::PartFile,
    written: u64,
    limit: u64,
    crc: crc32fast::Hasher,
}

impl Write for Sink<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written + buf.len() as u64 > self.limit {
            return Err(io::Error::other(
                "girdi arşivde bildirilen boyuttan büyük açılıyor",
            ));
        }
        self.part.write_at(buf, self.written)?;
        self.crc.update(buf);
        self.written += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

enum Out<'a, 'b> {
    Raw(&'a mut Sink<'b>),
    Inflate(flate2::write::DeflateDecoder<&'a mut Sink<'b>>),
}

/// Seçilen girdileri `dir` klasörüne açar. `progress(index, açılan bayt)`. `cancel` kurulursa
/// yarımdaki dosya silinir ve [`DownloadError::Paused`] döner; bitenler yerinde kalır.
pub async fn extract(
    opts: &DownloadOptions,
    indices: &[usize],
    dir: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(usize, u64) + Sync),
) -> Result<Vec<Extracted>, DownloadError> {
    let (remote, size) = open(opts).await?;
    let entries = directory(&remote, size).await?;
    let mut out = Vec::new();
    for &i in indices {
        let e = entries
            .get(i)
            .ok_or_else(|| refused("arşivde böyle bir girdi yok"))?;
        if !e.supported {
            return Err(refused(format!("{}: bu girdi açılamıyor", e.path)));
        }
        let path = entry(&remote, size, e, dir, (opts, cancel), progress).await?;
        out.push(Extracted {
            index: i,
            path,
            size: e.size,
        });
    }
    Ok(out)
}

async fn entry(
    remote: &Remote,
    size: u64,
    e: &ZipEntry,
    dir: &Path,
    (opts, cancel): (&DownloadOptions, &AtomicBool),
    progress: &(dyn Fn(usize, u64) + Sync),
) -> Result<PathBuf, DownloadError> {
    let local = or_cancel(cancel, remote.read(e.offset, (e.offset + 29).min(size - 1)))
        .await
        .ok_or(DownloadError::Paused)??;
    if local.len() < 30 || u32_at(&local, 0) != LOCAL {
        return Err(refused("arşivde girdinin başı bulunamadı"));
    }
    let start = e.offset + 30 + u16_at(&local, 26) as u64 + u16_at(&local, 28) as u64;
    if start + e.compressed > size {
        return Err(refused("arşivdeki girdi dosyanın dışına taşıyor"));
    }
    let wanted = name::sanitize(&e.path).unwrap_or_else(|| "dosya".into());
    let (name, part) = claim_part(dir, &wanted)?;
    part.set_len(0)?;
    // Vazgeçilirse de yarım dosya silinsin diye durdurma bu bloğun içinde.
    let work = async {
        let mut sink = Sink {
            part: &part,
            written: 0,
            limit: e.size,
            crc: crc32fast::Hasher::new(),
        };
        if e.compressed > 0 {
            let mut stream = remote
                .range(start, start + e.compressed - 1)
                .await?
                .bytes_stream();
            let mut got = 0u64;
            let mut out = if e.method == 8 {
                Out::Inflate(flate2::write::DeflateDecoder::new(&mut sink))
            } else {
                Out::Raw(&mut sink)
            };
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                got += chunk.len() as u64;
                if got > e.compressed {
                    return Err(DownloadError::BadRange);
                }
                match &mut out {
                    Out::Inflate(d) => d.write_all(&chunk)?,
                    Out::Raw(s) => s.write_all(&chunk)?,
                }
                progress(e.index, got);
            }
            if got != e.compressed {
                return Err(DownloadError::BadRange);
            }
            if let Out::Inflate(d) = out {
                d.finish()?;
            }
        }
        let crc = sink.crc.clone().finalize();
        if sink.written != e.size || crc != e.crc32 {
            return Err(refused(format!(
                "{}: CRC-32 uyuşmuyor (beklenen {:08x}, gelen {crc:08x}); dosya bozuk indi",
                e.path, e.crc32
            )));
        }
        part.sync()?;
        let finish = storage::Finish {
            origin: opts.mark_origin.then_some(remote.url.as_str()),
            time: None,
        };
        Ok(storage::publish(part.path(), dir, &name, &finish)?)
    };
    let result = or_cancel(cancel, work)
        .await
        .unwrap_or(Err(DownloadError::Paused));
    if result.is_err() {
        let _ = std::fs::remove_file(part.path());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip64_extra_replaces_only_overflowing_values() {
        let mut cd = Vec::new();
        let name = b"a/b.bin";
        let extra: Vec<u8> = [1u16.to_le_bytes(), 16u16.to_le_bytes()]
            .concat()
            .into_iter()
            .chain(5_000_000_000u64.to_le_bytes())
            .chain(4_000_000_000u64.to_le_bytes())
            .collect();
        cd.extend(CENTRAL.to_le_bytes());
        cd.extend([0u8; 4]); // sürümler
        cd.extend(0u16.to_le_bytes()); // bayrak
        cd.extend(8u16.to_le_bytes()); // deflate
        cd.extend([0u8; 4]); // saat, tarih
        cd.extend(0xDEAD_BEEFu32.to_le_bytes());
        cd.extend(0xFFFF_FFFFu32.to_le_bytes()); // sıkıştırılmış → ek alanda
        cd.extend(0xFFFF_FFFFu32.to_le_bytes()); // açık → ek alanda
        cd.extend((name.len() as u16).to_le_bytes());
        cd.extend((extra.len() as u16).to_le_bytes());
        cd.extend([0u8; 10]); // yorum, disk, öznitelikler
        cd.extend(7u32.to_le_bytes()); // konum
        cd.extend(name);
        cd.extend(&extra);
        let e = parse_directory(&cd, 1, 100).unwrap();
        assert_eq!(e[0].path, "a/b.bin");
        assert_eq!(
            (e[0].size, e[0].compressed, e[0].offset),
            (5_000_000_000, 4_000_000_000, 7)
        );
        assert!(e[0].supported);
        assert!(parse_directory(&cd, 2, 100).is_err());
    }
}
