//! AppImage ve büyük ikili güncellemeler için blok farkı (zsync tarzı delta) motoru (P06).
//!
//! Eski dosyadaki değişmeyen blokları yerelden kopyalar, yalnızca yeni/değişen blokları
//! birleştirilmiş HTTP `Range` istekleriyle indirir ve tamamlanan dosyanın SHA-256 özetini doğrular.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

pub const DEFAULT_ZSYNC_BLOCK_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZsyncManifest {
    pub version: String,
    pub filename: String,
    pub url: String,
    pub total_size: u64,
    pub block_size: usize,
    pub sha256: String,
    pub block_hashes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeltaRange {
    pub first_block: usize,
    pub block_count: usize,
    pub start_byte: u64,
    pub end_byte_inclusive: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeltaPlan {
    pub total_blocks: usize,
    pub reused_blocks: HashMap<usize, u64>,
    pub missing_ranges: Vec<DeltaRange>,
    pub download_bytes: u64,
    pub reused_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeltaApplyReport {
    pub total_size: u64,
    pub downloaded_bytes: u64,
    pub reused_bytes: u64,
    pub saved_pct: f64,
    pub http_requests: usize,
    pub sha256: String,
}

/// Bir dosyadan blok özeti tabanlı delta manifesti üretir.
pub fn build_zsync_manifest(
    path: &Path,
    version: &str,
    url: &str,
    block_size: usize,
) -> Result<ZsyncManifest, String> {
    let bsize = block_size.max(4096);
    let mut f = File::open(path).map_err(|e| format!("Dosya açılamadı: {e}"))?;
    let total_size = f
        .metadata()
        .map_err(|e| format!("Dosya boyutu okunamadı: {e}"))?
        .len();
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("update.bin")
        .to_string();

    let mut full_hasher = Sha256::new();
    let mut block_hashes = Vec::new();
    let mut buf = vec![0u8; bsize];
    loop {
        let mut read_n = 0usize;
        while read_n < bsize {
            let n = f
                .read(&mut buf[read_n..bsize])
                .map_err(|e| format!("Dosya okunamadı: {e}"))?;
            if n == 0 {
                break;
            }
            read_n += n;
        }
        if read_n == 0 {
            break;
        }
        full_hasher.update(&buf[..read_n]);
        block_hashes.push(hex::encode(Sha256::digest(&buf[..read_n])));
    }

    Ok(ZsyncManifest {
        version: version.into(),
        filename,
        url: url.into(),
        total_size,
        block_size: bsize,
        sha256: hex::encode(full_hasher.finalize()),
        block_hashes,
    })
}

/// Eski yerel dosyayla yeni manifesti karşılaştırıp yeniden kullanılacak ve indirilecek aralıkları planlar.
pub fn plan_delta(old_path: &Path, manifest: &ZsyncManifest) -> Result<DeltaPlan, String> {
    if manifest.block_size == 0 || manifest.block_hashes.is_empty() {
        return Err("Geçersiz delta manifesti.".into());
    }
    let mut old_index: HashMap<String, u64> = HashMap::new();
    if old_path.is_file() {
        let mut f = File::open(old_path).map_err(|e| format!("Eski dosya açılamadı: {e}"))?;
        let mut buf = vec![0u8; manifest.block_size];
        let mut offset = 0u64;
        loop {
            let mut read_n = 0usize;
            while read_n < manifest.block_size {
                let n = f
                    .read(&mut buf[read_n..manifest.block_size])
                    .map_err(|e| format!("Eski dosya okunamadı: {e}"))?;
                if n == 0 {
                    break;
                }
                read_n += n;
            }
            if read_n == 0 {
                break;
            }
            let h = hex::encode(Sha256::digest(&buf[..read_n]));
            old_index.entry(h).or_insert(offset);
            offset += read_n as u64;
        }
    }

    let mut reused_blocks = HashMap::new();
    let mut missing_indices = Vec::new();
    let mut reused_bytes = 0u64;
    let mut download_bytes = 0u64;

    for (idx, expected_h) in manifest.block_hashes.iter().enumerate() {
        let b_start = (idx as u64) * (manifest.block_size as u64);
        let b_len = (manifest.block_size as u64).min(manifest.total_size.saturating_sub(b_start));
        if let Some(&old_off) = old_index.get(expected_h) {
            reused_blocks.insert(idx, old_off);
            reused_bytes += b_len;
        } else {
            missing_indices.push(idx);
            download_bytes += b_len;
        }
    }

    // Bitişik eksik blokları tek HTTP Range isteğinde birleştir.
    let mut missing_ranges: Vec<DeltaRange> = Vec::new();
    for idx in missing_indices {
        let start_byte = (idx as u64) * (manifest.block_size as u64);
        let end_byte = (start_byte + manifest.block_size as u64)
            .min(manifest.total_size)
            .saturating_sub(1);
        if let Some(last) = missing_ranges.last_mut()
            && last.first_block + last.block_count == idx
        {
            last.block_count += 1;
            last.end_byte_inclusive = end_byte;
        } else {
            missing_ranges.push(DeltaRange {
                first_block: idx,
                block_count: 1,
                start_byte,
                end_byte_inclusive: end_byte,
            });
        }
    }

    Ok(DeltaPlan {
        total_blocks: manifest.block_hashes.len(),
        reused_blocks,
        missing_ranges,
        download_bytes,
        reused_bytes,
    })
}

/// Delta planını uygular: değişmeyen blokları eski dosyadan, değişenleri HTTP Range ile alıp
/// atomik olarak hedef dosyaya yazar ve tam SHA-256 özetini doğrular.
pub async fn apply_delta_update(
    client: &reqwest::Client,
    old_path: &Path,
    manifest: &ZsyncManifest,
    out_path: &Path,
) -> Result<DeltaApplyReport, String> {
    let plan = plan_delta(old_path, manifest)?;
    let mut downloaded_slices: HashMap<usize, Vec<u8>> = HashMap::new();
    let mut http_requests = 0usize;

    for rng in &plan.missing_ranges {
        http_requests += 1;
        let resp = client
            .get(&manifest.url)
            .header(
                "Range",
                format!("bytes={}-{}", rng.start_byte, rng.end_byte_inclusive),
            )
            .send()
            .await
            .map_err(|e| format!("Delta Range isteği başarısız: {e}"))?;
        let status = resp.status();
        if status != reqwest::StatusCode::PARTIAL_CONTENT && status != reqwest::StatusCode::OK {
            return Err(format!("Delta sunucusu HTTP {status} döndü"));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| format!("Delta gövdesi okunamadı: {e}"))?;
        let slice = if status == reqwest::StatusCode::OK {
            let s = rng.start_byte as usize;
            let e = (rng.end_byte_inclusive as usize + 1).min(body.len());
            &body[s..e]
        } else {
            body.as_ref()
        };
        for bi in 0..rng.block_count {
            let block_idx = rng.first_block + bi;
            let local_start = bi * manifest.block_size;
            let local_end = ((bi + 1) * manifest.block_size).min(slice.len());
            if local_start >= slice.len() {
                return Err("Delta sunucusu eksik parça gönderdi.".into());
            }
            let block = slice[local_start..local_end].to_vec();
            let actual_h = hex::encode(Sha256::digest(&block));
            if actual_h != manifest.block_hashes[block_idx] {
                return Err(format!(
                    "İndirilen delta bloğu (#{block_idx}) SHA-256 doğrulamasından geçemedi."
                ));
            }
            downloaded_slices.insert(block_idx, block);
        }
    }

    let tmp_path = out_path.with_extension("delta.tmp");
    let mut out_file =
        File::create(&tmp_path).map_err(|e| format!("Geçici hedef açılamadı: {e}"))?;
    let mut old_file = old_path
        .is_file()
        .then(|| File::open(old_path).ok())
        .flatten();
    let mut full_hasher = Sha256::new();
    let mut read_buf = vec![0u8; manifest.block_size];

    for (idx, expected_h) in manifest.block_hashes.iter().enumerate() {
        let b_start = (idx as u64) * (manifest.block_size as u64);
        let b_len =
            (manifest.block_size as u64).min(manifest.total_size.saturating_sub(b_start)) as usize;
        let block_bytes: Vec<u8> = if let Some(&old_off) = plan.reused_blocks.get(&idx) {
            let f = old_file
                .as_mut()
                .ok_or("Eski dosya yeniden kullanım sırasında açılamadı.")?;
            f.seek(SeekFrom::Start(old_off))
                .map_err(|e| format!("Eski dosyada konumlanılamadı: {e}"))?;
            f.read_exact(&mut read_buf[..b_len])
                .map_err(|e| format!("Eski blok okunamadı: {e}"))?;
            read_buf[..b_len].to_vec()
        } else {
            downloaded_slices
                .remove(&idx)
                .ok_or_else(|| format!("Eksik blok #{idx}"))?
        };
        let h = hex::encode(Sha256::digest(&block_bytes));
        if &h != expected_h {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Birleştirme sırasında blok #{idx} bozuk bulundu."));
        }
        full_hasher.update(&block_bytes);
        out_file
            .write_all(&block_bytes)
            .map_err(|e| format!("Hedefe yazılamadı: {e}"))?;
    }
    drop(out_file);

    let final_sha = hex::encode(full_hasher.finalize());
    if !final_sha.eq_ignore_ascii_case(&manifest.sha256) {
        let _ = fs::remove_file(&tmp_path);
        return Err("Delta güncelleme tam dosya SHA-256 doğrulamasından geçemedi.".into());
    }
    fs::rename(&tmp_path, out_path).map_err(|e| format!("Delta dosyası yerine taşınamadı: {e}"))?;

    let saved_pct = if manifest.total_size > 0 {
        (plan.reused_bytes as f64 / manifest.total_size as f64) * 100.0
    } else {
        0.0
    };

    Ok(DeltaApplyReport {
        total_size: manifest.total_size,
        downloaded_bytes: plan.download_bytes,
        reused_bytes: plan.reused_bytes,
        saved_pct,
        http_requests,
        sha256: final_sha,
    })
}

/// Bir `.AppImage` indirme adresinden eşlik eden `.zsync.json` delta manifest adresini türetir.
pub fn appimage_delta_manifest_url(download_url: &str) -> Option<String> {
    let mut parsed = url::Url::parse(download_url).ok()?;
    let path = parsed.path().to_string();
    if !path.to_ascii_lowercase().ends_with(".appimage") {
        return None;
    }
    parsed.set_path(&format!("{path}.zsync.json"));
    Some(parsed.into())
}

/// Linux AppImage güncellemesinde `.zsync.json` manifesti varsa yalnızca değişen 64 KiB blokları
/// indirip SHA-256 doğrulamalı yeni ikili baytlarını döndürür; manifest yoksa `Ok(None)`.
pub async fn fetch_and_apply_appimage_delta(
    network: &crate::net::Network,
    old_appimage: &Path,
    download_url: &str,
) -> Result<Option<(Vec<u8>, DeltaApplyReport)>, String> {
    if !old_appimage.is_file() {
        return Ok(None);
    }
    let Some(manifest_url) = appimage_delta_manifest_url(download_url) else {
        return Ok(None);
    };
    let allow_http = manifest_url.starts_with("http://127.0.0.1")
        || manifest_url.starts_with("http://localhost");
    let client = network
        .client(allow_http)
        .map_err(|e| format!("Delta HTTP istemcisi kurulamadı: {e}"))?;
    let resp = match client.get(&manifest_url).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(_) | Err(_) => return Ok(None),
    };
    let text = resp
        .text()
        .await
        .map_err(|e| format!("Delta manifesti okunamadı: {e}"))?;
    let mut manifest: ZsyncManifest =
        serde_json::from_str(&text).map_err(|e| format!("Geçersiz delta manifesti: {e}"))?;
    // Manifest her zaman doğrulanmış güncelleme adresinden indirmeli (SSRF/yönlendirme önlemi).
    manifest.url = download_url.to_string();

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let out_path = std::env::temp_dir().join(format!("akis-appimage-delta-{stamp}.bin"));
    let report = apply_delta_update(&client, old_appimage, &manifest, &out_path).await?;
    let bytes = fs::read(&out_path).map_err(|e| format!("Delta çıktısı okunamadı: {e}"));
    let _ = fs::remove_file(&out_path);
    Ok(Some((bytes?, report)))
}
