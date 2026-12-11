//! Güvenli arşiv çıkarma, bütünlük testi, parola listesi ve hasarlı ZIP onarma (G10).
//!
//! - Yerleşik: ZIP (Store + Deflate + CRC-32), TAR (USTAR/PAX/GNU uzun ad), `.tar.gz`/`.tgz`,
//!   tek `.gz`; `.xz`/`.tar.xz` için sistem `xz` veya kurulu `7-Zip`; `.7z` ve `.rar` için kurulu
//!   `7-Zip` (`7zz`/`7z`/`7za`) otomatik bulunur ya da kullanıcı seçer.
//! - Güvenlik: path traversal (`..`, mutlak yol, sürücü harfi, kontrol karakterleri), sembolik
//!   bağlantılar, Windows aygıt adları, dosya sayısı ve derinlik sınırları katı biçimde reddedilir.
//! - Bölünmüş arşivler (`.partN.rar`, `.7z.001`, `.zip.001`) yalnızca tüm parçalar tamamlanınca
//!   çıkarılır; tutan parola listenin başına taşınır; 4 GB'a kadar bütünlük testi ve HTTP Range ile
//!   hasarlı ZIP girişi onarma desteklenir.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crc32fast::Hasher as Crc32;
use flate2::read::{DeflateDecoder, GzDecoder};
use serde::{Deserialize, Serialize};

use super::Manager;

pub const DEFAULT_MAX_TEST_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 64;
const MAX_SINGLE_EXPAND_BYTES: u64 = 32 * 1024 * 1024 * 1024; // 32 GiB güvenlik tavanı

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveKind {
    Zip,
    Tar,
    TarGz,
    TarXz,
    SingleGz,
    SingleXz,
    SevenZip,
    Rar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractTarget {
    /// Arşivde birden çok kök öğe varsa alt klasör açar; tek klasör/dosyaysa doğrudan çıkarır.
    #[default]
    SubfolderIfMultiple,
    /// Her zaman arşiv adıyla yeni klasör açar.
    AlwaysSubfolder,
    /// Doğrudan indirme klasörüne çıkarır.
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchiveSettings {
    pub auto_extract: bool,
    pub trash_after_extract: bool,
    pub auto_test: bool,
    pub max_test_bytes: u64,
    pub target: ExtractTarget,
    /// HatchZip benzeri yerinde açma (önce aynı diskte geçici klasöre açar, arşivi çöpe atıp taşır).
    pub in_place: bool,
    /// Kullanıcının elle seçtiği 7-Zip yolu; boşsa otomatik aranır.
    pub seven_zip_path: Option<String>,
    /// Parola listesi; tutan parola kendiliğinden ilk sıraya taşınır.
    pub passwords: Vec<String>,
}

impl Default for ArchiveSettings {
    fn default() -> Self {
        Self {
            auto_extract: false,
            trash_after_extract: false,
            auto_test: false,
            max_test_bytes: DEFAULT_MAX_TEST_BYTES,
            target: ExtractTarget::SubfolderIfMultiple,
            in_place: false,
            seven_zip_path: None,
            passwords: Vec::new(),
        }
    }
}

impl ArchiveSettings {
    /// Tutan parolayı listenin başına alır (yoksa eklemez, varsa başa çeker).
    pub fn promote_password(&mut self, pw: &str) -> bool {
        if pw.is_empty() {
            return false;
        }
        if let Some(pos) = self.passwords.iter().position(|p| p == pw)
            && pos > 0
        {
            let item = self.passwords.remove(pos);
            self.passwords.insert(0, item);
            return true;
        }
        false
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractOutcome {
    pub kind: ArchiveKind,
    pub output_dir: PathBuf,
    pub extracted_files: usize,
    pub used_password: Option<String>,
    pub trashed_archives: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DamagedZipEntry {
    pub name: String,
    pub local_header_offset: u64,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub expected_crc32: u32,
    pub method: u16,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveTestReport {
    pub ok: bool,
    pub skipped_too_large: bool,
    pub kind: ArchiveKind,
    pub checked_entries: usize,
    pub damaged_entries: Vec<DamagedZipEntry>,
    pub used_password: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZipRepairReport {
    pub repaired: usize,
    pub failed: Vec<String>,
    pub total_damaged: usize,
}

/// Dosya adına göre arşiv türünü belirler.
pub fn detect_kind(path: &Path) -> Option<ArchiveKind> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        return Some(ArchiveKind::TarGz);
    }
    if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        return Some(ArchiveKind::TarXz);
    }
    if name.ends_with(".zip") || is_split_ext(&name, ".zip.") {
        return Some(ArchiveKind::Zip);
    }
    if name.ends_with(".tar") {
        return Some(ArchiveKind::Tar);
    }
    if name.ends_with(".gz") {
        return Some(ArchiveKind::SingleGz);
    }
    if name.ends_with(".xz") {
        return Some(ArchiveKind::SingleXz);
    }
    if name.ends_with(".7z") || is_split_ext(&name, ".7z.") {
        return Some(ArchiveKind::SevenZip);
    }
    if name.ends_with(".rar") || is_old_rar_part(&name) {
        return Some(ArchiveKind::Rar);
    }
    None
}

fn is_split_ext(lower: &str, marker: &str) -> bool {
    let Some(pos) = lower.rfind(marker) else {
        return false;
    };
    let tail = &lower[pos + marker.len()..];
    !tail.is_empty() && tail.len() <= 4 && tail.bytes().all(|b| b.is_ascii_digit())
}

fn is_old_rar_part(lower: &str) -> bool {
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    ext.len() == 3 && ext.starts_with('r') && ext[1..].bytes().all(|b| b.is_ascii_digit())
}

/// Arşiv kök adını çıkarır (`oyun.part01.rar` → `oyun`, `yedek.tar.gz` → `yedek`).
pub fn archive_stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "arsiv".into());
    if let Some(stem) = super::grabber::multipart_stem(&name) {
        return stem;
    }
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".tar.gz", ".tar.xz", ".tgz", ".txz", ".zip", ".tar", ".gz", ".xz", ".7z", ".rar",
    ] {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    name
}

/// Bölünmüş arşivse aynı klasördeki tüm kardeş parçaları sıralı döner; ilk parça (giriş noktası)
/// ve eksik / hâlâ inen `.akis.part` parçası olup olmadığını belirler.
pub fn collect_split_parts(path: &Path) -> (PathBuf, Vec<PathBuf>, bool) {
    let Some(fname) = path.file_name().map(|s| s.to_string_lossy().into_owned()) else {
        return (path.to_path_buf(), vec![path.to_path_buf()], true);
    };
    let Some(stem) = super::grabber::multipart_stem(&fname) else {
        return (path.to_path_buf(), vec![path.to_path_buf()], true);
    };
    let Some(dir) = path.parent() else {
        return (path.to_path_buf(), vec![path.to_path_buf()], true);
    };
    let mut parts = Vec::new();
    let mut has_incomplete_part = false;
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let n = ent.file_name().to_string_lossy().into_owned();
            let nl = n.to_ascii_lowercase();
            // Aynı köke ait hâlâ inen parça varsa çıkarma bekler!
            if let Some(stripped) = nl.strip_suffix(".akis.part")
                && super::grabber::multipart_stem(stripped)
                    .is_some_and(|s| s.eq_ignore_ascii_case(&stem))
            {
                has_incomplete_part = true;
                continue;
            }
            if super::grabber::multipart_stem(&n).is_some_and(|s| s.eq_ignore_ascii_case(&stem)) {
                parts.push(p);
            }
        }
    }
    parts.sort();
    let entry = parts.first().cloned().unwrap_or_else(|| path.to_path_buf());
    (entry, parts, !has_incomplete_part)
}

/// Arşiv içindeki bir girdi yolunu path traversal, mutlak yol, sürücü harfi ve Windows aygıt
/// adlarına karşı doğrular ve güvenli göreli `PathBuf` döndürür.
pub fn safe_entry_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.contains('\0') {
        return Err("boş veya NUL karakterli arşiv yolu".into());
    }
    if raw.chars().any(|c| (c as u32) < 0x20 || c == '\x7f') {
        return Err("arşiv yolunda denetim karakteri var".into());
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.starts_with("//") {
        return Err(format!("mutlak arşiv yolu reddedildi: {raw}"));
    }
    // Windows sürücü öneki (`C:...`) reddedilir.
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!("sürücü öneki içeren arşiv yolu reddedildi: {raw}"));
    }
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("üst klasör kaçışı (..) reddedildi: {raw}"));
        }
        let upper = seg.split('.').next().unwrap_or(seg).to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return Err(format!("ayrılmış sistem dosya adı reddedildi: {raw}"));
        }
        depth += 1;
        if depth > MAX_DEPTH {
            return Err("arşiv klasör derinliği sınırı (64) aşıldı".into());
        }
        out.push(seg);
    }
    // `Path::components` ikincil güvence
    for c in out.components() {
        if !matches!(c, Component::Normal(_)) {
            return Err(format!("güvensiz arşiv yolu reddedildi: {raw}"));
        }
    }
    if out.as_os_str().is_empty() {
        return Err("geçersiz boş arşiv yolu".into());
    }
    Ok(out)
}

/// Kurulu 7-Zip ikilisini (`7zz`, `7z`, `7za`) güvenli mutlak yollarda arar; göreli PATH girdilerini atlar.
pub fn detect_7zip(override_path: Option<&str>) -> Option<PathBuf> {
    if let Some(custom) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(custom);
        if p.is_absolute() && p.is_file() {
            return Some(p);
        }
    }
    let known: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/opt/homebrew/bin/7zz",
            "/opt/homebrew/bin/7z",
            "/usr/local/bin/7zz",
            "/usr/local/bin/7z",
            "/usr/local/bin/7za",
            "/opt/local/bin/7z",
        ]
    } else if cfg!(target_os = "windows") {
        &[
            r"C:\Program Files\7-Zip\7z.exe",
            r"C:\Program Files (x86)\7-Zip\7z.exe",
        ]
    } else {
        &[
            "/usr/bin/7zz",
            "/usr/bin/7z",
            "/usr/bin/7za",
            "/usr/local/bin/7zz",
            "/usr/local/bin/7z",
        ]
    };
    for cand in known {
        let p = Path::new(cand);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    let bins: &[&str] = if cfg!(target_os = "windows") {
        &["7z.exe", "7zz.exe", "7za.exe"]
    } else {
        &["7zz", "7z", "7za"]
    };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if !dir.is_absolute() {
                continue;
            }
            for bin in bins {
                let cand = dir.join(bin);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn detect_xz_binary() -> Option<PathBuf> {
    for cand in ["/usr/bin/xz", "/opt/homebrew/bin/xz", "/usr/local/bin/xz"] {
        let p = Path::new(cand);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if !dir.is_absolute() {
                continue;
            }
            let cand = dir.join(if cfg!(target_os = "windows") {
                "xz.exe"
            } else {
                "xz"
            });
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

// ============================================================================
// Yerleşik ZIP ayrıştırıcısı (EOCD + Central Directory + Store/Deflate + CRC-32)
// ============================================================================

#[derive(Debug, Clone)]
struct ZipCdEntry {
    name: String,
    flags: u16,
    method: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    local_offset: u64,
    is_dir: bool,
    is_symlink: bool,
}

fn le16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn le32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn le64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

fn read_zip_cd(file: &mut File) -> Result<Vec<ZipCdEntry>, String> {
    let file_len = file
        .metadata()
        .map_err(|e| format!("arşiv okunamadı: {e}"))?
        .len();
    if file_len < 22 {
        return Err("geçersiz ZIP dosyası (çok kısa)".into());
    }
    let tail_len = file_len.min(65535 + 22) as usize;
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;

    let eocd_rel = (0..=tail_len - 22)
        .rev()
        .find(|&i| &tail[i..i + 4] == b"PK\x05\x06")
        .ok_or_else(|| "ZIP merkez dizini (EOCD) bulunamadı".to_string())?;

    let mut cd_size = le32(&tail, eocd_rel + 12) as u64;
    let mut cd_offset = le32(&tail, eocd_rel + 16) as u64;

    // ZIP64 EOCD locator kontrolü
    if (cd_offset == 0xffff_ffff || cd_size == 0xffff_ffff) && eocd_rel >= 20 {
        let loc = eocd_rel - 20;
        if &tail[loc..loc + 4] == b"PK\x06\x07" {
            let z64_off = le64(&tail, loc + 8);
            if z64_off + 56 <= file_len {
                file.seek(SeekFrom::Start(z64_off))
                    .map_err(|e| e.to_string())?;
                let mut z64 = [0u8; 56];
                file.read_exact(&mut z64).map_err(|e| e.to_string())?;
                if &z64[0..4] == b"PK\x06\x06" {
                    cd_size = le64(&z64, 40);
                    cd_offset = le64(&z64, 48);
                }
            }
        }
    }

    if cd_offset + cd_size > file_len || cd_size > 128 * 1024 * 1024 {
        return Err("ZIP merkez dizini boyutları bozuk".into());
    }
    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| e.to_string())?;
    let mut cd = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd).map_err(|e| e.to_string())?;

    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 46 <= cd.len() {
        if &cd[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        if out.len() >= MAX_ENTRIES {
            return Err("ZIP girdi sayısı sınırı aşıldı".into());
        }
        let ver_made = le16(&cd, pos + 4);
        let flags = le16(&cd, pos + 8);
        let method = le16(&cd, pos + 10);
        let crc32 = le32(&cd, pos + 16);
        let mut comp_size = le32(&cd, pos + 20) as u64;
        let mut uncomp_size = le32(&cd, pos + 24) as u64;
        let name_len = le16(&cd, pos + 28) as usize;
        let extra_len = le16(&cd, pos + 30) as usize;
        let comment_len = le16(&cd, pos + 32) as usize;
        let ext_attr = le32(&cd, pos + 38);
        let mut local_offset = le32(&cd, pos + 42) as u64;

        let end = pos + 46 + name_len + extra_len + comment_len;
        if end > cd.len() {
            return Err("ZIP merkez dizini kaydı kesik".into());
        }
        let name = String::from_utf8_lossy(&cd[pos + 46..pos + 46 + name_len]).into_owned();
        let extra = &cd[pos + 46 + name_len..pos + 46 + name_len + extra_len];

        // ZIP64 extra field (0x0001)
        if uncomp_size == 0xffff_ffff || comp_size == 0xffff_ffff || local_offset == 0xffff_ffff {
            let mut ep = 0usize;
            while ep + 4 <= extra.len() {
                let tag = le16(extra, ep);
                let sz = le16(extra, ep + 2) as usize;
                if ep + 4 + sz > extra.len() {
                    break;
                }
                if tag == 0x0001 {
                    let mut p = ep + 4;
                    if uncomp_size == 0xffff_ffff && p + 8 <= ep + 4 + sz {
                        uncomp_size = le64(extra, p);
                        p += 8;
                    }
                    if comp_size == 0xffff_ffff && p + 8 <= ep + 4 + sz {
                        comp_size = le64(extra, p);
                        p += 8;
                    }
                    if local_offset == 0xffff_ffff && p + 8 <= ep + 4 + sz {
                        local_offset = le64(extra, p);
                    }
                }
                ep += 4 + sz;
            }
        }

        let unix_mode = if (ver_made >> 8) == 3 {
            (ext_attr >> 16) & 0o170000
        } else {
            0
        };
        let is_symlink = unix_mode == 0o120000;
        let is_dir = name.ends_with('/') || unix_mode == 0o040000;
        out.push(ZipCdEntry {
            name,
            flags,
            method,
            crc32,
            comp_size,
            uncomp_size,
            local_offset,
            is_dir,
            is_symlink,
        });
        pos = end;
    }
    Ok(out)
}

fn read_zip_local_data_offset(file: &mut File, local_offset: u64) -> Result<u64, String> {
    file.seek(SeekFrom::Start(local_offset))
        .map_err(|e| e.to_string())?;
    let mut hdr = [0u8; 30];
    file.read_exact(&mut hdr)
        .map_err(|e| format!("yerel ZIP başlığı okunamadı: {e}"))?;
    if &hdr[0..4] != b"PK\x03\x04" {
        return Err("bozuk yerel ZIP başlığı imzası".into());
    }
    let name_len = le16(&hdr, 26) as u64;
    let extra_len = le16(&hdr, 28) as u64;
    Ok(local_offset + 30 + name_len + extra_len)
}

fn verify_or_write_zip_entry(
    file: &mut File,
    entry: &ZipCdEntry,
    mut writer: Option<&mut File>,
) -> Result<u64, String> {
    if (entry.flags & 1) != 0 {
        return Err("şifreli ZIP girişi".into());
    }
    let data_off = read_zip_local_data_offset(file, entry.local_offset)?;
    file.seek(SeekFrom::Start(data_off))
        .map_err(|e| e.to_string())?;
    let limited = file.take(entry.comp_size);
    let mut hasher = Crc32::new();
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];

    match entry.method {
        0 => {
            let mut r = limited;
            loop {
                let n = r.read(&mut buf).map_err(|e| format!("okuma hatası: {e}"))?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > MAX_SINGLE_EXPAND_BYTES {
                    return Err("arşiv genişleme güvenlik sınırı aşıldı".into());
                }
                hasher.update(&buf[..n]);
                if let Some(w) = writer.as_deref_mut() {
                    w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                }
            }
        }
        8 => {
            let mut dec = DeflateDecoder::new(limited);
            loop {
                let n = dec
                    .read(&mut buf)
                    .map_err(|e| format!("Deflate açma hatası: {e}"))?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > MAX_SINGLE_EXPAND_BYTES {
                    return Err("arşiv genişleme güvenlik sınırı aşıldı".into());
                }
                hasher.update(&buf[..n]);
                if let Some(w) = writer.as_deref_mut() {
                    w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                }
            }
        }
        m => return Err(format!("desteklenmeyen ZIP sıkıştırma yöntemi: {m}")),
    }

    let actual_crc = hasher.finalize();
    if actual_crc != entry.crc32 {
        return Err(format!(
            "CRC-32 uyuşmadı (beklenen {:08x}, çıkan {:08x})",
            entry.crc32, actual_crc
        ));
    }
    Ok(total)
}

// ============================================================================
// Yerleşik TAR ayrıştırıcısı (POSIX/USTAR + GNU 'L' / PAX 'x' uzun adlar)
// ============================================================================

fn parse_tar_octal(field: &[u8]) -> Option<u64> {
    if field.first() == Some(&0x80) {
        // GNU ikili (base-256) boyut
        let mut val = 0u64;
        for &b in &field[1..] {
            val = (val << 8) | (b as u64);
        }
        return Some(val);
    }
    let s = std::str::from_utf8(field)
        .ok()?
        .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(s, 8).ok()
}

fn cstr_trim(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn extract_tar_reader<R: Read>(
    mut reader: R,
    dest: &Path,
    test_only: bool,
) -> Result<usize, String> {
    let mut hdr = [0u8; 512];
    let mut count = 0usize;
    let mut pending_long_name: Option<String> = None;

    loop {
        if !read_exact_or_eof(&mut reader, &mut hdr)? {
            break;
        }
        if hdr.iter().all(|&b| b == 0) {
            break;
        }
        let size = parse_tar_octal(&hdr[124..136]).ok_or("bozuk TAR boyut alanı")?;
        let typeflag = hdr[156];
        let padded = size.div_ceil(512) * 512;

        // GNU uzun dosya adı ('L')
        if typeflag == b'L' {
            if size > 64 * 1024 {
                return Err("çok uzun TAR dosya adı".into());
            }
            let mut data = vec![0u8; size as usize];
            reader.read_exact(&mut data).map_err(|e| e.to_string())?;
            skip_exact(&mut reader, padded - size)?;
            pending_long_name = Some(cstr_trim(&data));
            continue;
        }
        // PAX genişletilmiş başlık ('x'): path=... satırını oku
        if typeflag == b'x' || typeflag == b'g' {
            if size > 256 * 1024 {
                return Err("çok büyük PAX başlığı".into());
            }
            let mut data = vec![0u8; size as usize];
            reader.read_exact(&mut data).map_err(|e| e.to_string())?;
            skip_exact(&mut reader, padded - size)?;
            if typeflag == b'x' {
                let text = String::from_utf8_lossy(&data);
                for line in text.lines() {
                    if let Some((_, kv)) = line.split_once(' ')
                        && let Some(p) = kv.strip_prefix("path=")
                    {
                        pending_long_name = Some(p.to_string());
                    }
                }
            }
            continue;
        }

        let raw_name = if let Some(long) = pending_long_name.take() {
            long
        } else {
            let name = cstr_trim(&hdr[0..100]);
            let prefix = cstr_trim(&hdr[345..500]);
            if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            }
        };

        // Sembolik / sabit bağ ve aygıt düğümleri güvenlik gereği reddedilir.
        if matches!(typeflag, b'1' | b'2' | b'3' | b'4' | b'6') {
            return Err(format!(
                "TAR içinde sembolik bağ / özel düğüm reddedildi: {raw_name}"
            ));
        }

        let is_dir = typeflag == b'5' || raw_name.ends_with('/');
        let rel = safe_entry_path(&raw_name)?;
        if count >= MAX_ENTRIES {
            return Err("TAR girdi sayısı sınırı aşıldı".into());
        }
        if is_dir {
            if !test_only {
                fs::create_dir_all(dest.join(&rel)).map_err(|e| e.to_string())?;
            }
            skip_exact(&mut reader, padded)?;
        } else if matches!(typeflag, 0 | b'0') {
            if test_only {
                skip_exact(&mut reader, size)?;
            } else {
                let out_path = dest.join(&rel);
                if let Some(p) = out_path.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut f = File::create(&out_path).map_err(|e| e.to_string())?;
                let mut limited = reader.by_ref().take(size);
                io::copy(&mut limited, &mut f).map_err(|e| e.to_string())?;
            }
            skip_exact(&mut reader, padded - size)?;
            count += 1;
        } else {
            skip_exact(&mut reader, padded)?;
        }
    }
    Ok(count)
}

fn read_exact_or_eof<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<bool, String> {
    let mut got = 0usize;
    while got < buf.len() {
        let n = r.read(&mut buf[got..]).map_err(|e| e.to_string())?;
        if n == 0 {
            if got == 0 {
                return Ok(false);
            }
            return Err("TAR arşivi beklenmedik yerde bitti".into());
        }
        got += n;
    }
    Ok(true)
}

fn skip_exact<R: Read>(r: &mut R, mut bytes: u64) -> Result<(), String> {
    let mut sink = [0u8; 8192];
    while bytes > 0 {
        let want = (bytes as usize).min(sink.len());
        let n = r.read(&mut sink[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("arşiv beklenmedik biçimde kesildi".into());
        }
        bytes -= n as u64;
    }
    Ok(())
}

// ============================================================================
// Ana çıkarma ve test boru hattı
// ============================================================================

pub type TrashHook<'a> = &'a (dyn Fn(&Path) -> Result<(), String> + Send + Sync);

/// Arşivi güvenli biçimde çıkarır. `extra_password` bellek içi paket parolasıdır (ilk denenir).
pub fn extract_archive(
    archive_path: &Path,
    settings: &mut ArchiveSettings,
    extra_password: Option<&str>,
    trash_fn: Option<TrashHook<'_>>,
) -> Result<ExtractOutcome, String> {
    let kind = detect_kind(archive_path).ok_or("desteklenmeyen arşiv türü")?;
    let (entry_path, all_parts, ready) = collect_split_parts(archive_path);
    if !ready {
        return Err("bölünmüş arşivin diğer parçaları henüz tamamlanmadı".into());
    }
    let parent_dir = entry_path
        .parent()
        .ok_or("arşiv klasörü belirlenemedi")?
        .to_path_buf();
    let stem = archive_stem(&entry_path);

    // Önce aynı diskte izole geçici hazırlık klasörüne aç; böylece yarıda kalırsa hedef kirlenmez
    // ve 7-Zip çıktısındaki olası symlink/kaçışlar yayınlanmadan önce denetlenir.
    let staging = parent_dir.join(format!(".akis-extract-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| format!("geçici klasör açılamadı: {e}"))?;

    let passwords = candidate_passwords(extra_password, &settings.passwords);
    let extract_res = match kind {
        ArchiveKind::Zip => extract_zip_or_7z(&entry_path, &staging, settings, &passwords),
        ArchiveKind::Tar => {
            let f = File::open(&entry_path).map_err(|e| e.to_string())?;
            extract_tar_reader(f, &staging, false).map(|n| (n, None))
        }
        ArchiveKind::TarGz => {
            let f = File::open(&entry_path).map_err(|e| e.to_string())?;
            extract_tar_reader(GzDecoder::new(f), &staging, false).map(|n| (n, None))
        }
        ArchiveKind::SingleGz => {
            let f = File::open(&entry_path).map_err(|e| e.to_string())?;
            let out_name = safe_entry_path(&stem)?;
            let mut out = File::create(staging.join(&out_name)).map_err(|e| e.to_string())?;
            io::copy(&mut GzDecoder::new(f), &mut out).map_err(|e| e.to_string())?;
            Ok((1, None))
        }
        ArchiveKind::TarXz => extract_xz_tar(&entry_path, &staging, settings, &passwords),
        ArchiveKind::SingleXz => {
            extract_single_xz(&entry_path, &staging, &stem, settings, &passwords)
        }
        ArchiveKind::SevenZip | ArchiveKind::Rar => {
            extract_with_7zip(&entry_path, &staging, settings, &passwords)
        }
    };

    let (extracted_files, used_password) = match extract_res {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(e);
        }
    };

    // Tutan parola listedeyse en başa al (G10).
    if let Some(ref pw) = used_password {
        settings.promote_password(pw);
    }

    // Hedef seçimi (Gerekirse klasör / Her zaman klasör / Doğrudan) + isteğe bağlı yerinde açma.
    let top_entries: Vec<PathBuf> = fs::read_dir(&staging)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .collect();

    let use_subfolder = match settings.target {
        ExtractTarget::AlwaysSubfolder => true,
        ExtractTarget::Direct => false,
        ExtractTarget::SubfolderIfMultiple => top_entries.len() > 1,
    };

    let mut trashed_archives = Vec::new();
    let should_trash = settings.trash_after_extract || settings.in_place;
    if should_trash {
        for p in &all_parts {
            let res = match trash_fn {
                Some(f) => f(p),
                None => trash::delete(p).map_err(|e| e.to_string()),
            };
            if res.is_ok() {
                trashed_archives.push(p.clone());
            }
        }
    }

    let output_dir = if use_subfolder {
        let dest = unique_dir(&parent_dir, &stem);
        fs::rename(&staging, &dest).map_err(|e| format!("çıkarılan klasör taşınamadı: {e}"))?;
        dest
    } else {
        for src in top_entries {
            let Some(name) = src.file_name() else {
                continue;
            };
            let dst = unique_path(&parent_dir, name);
            fs::rename(&src, &dst).map_err(|e| format!("dosya taşınamadı: {e}"))?;
        }
        let _ = fs::remove_dir_all(&staging);
        parent_dir
    };

    Ok(ExtractOutcome {
        kind,
        output_dir,
        extracted_files,
        used_password,
        trashed_archives,
    })
}

fn candidate_passwords(extra: Option<&str>, list: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(p) = extra.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(p.to_string());
    }
    for p in list {
        if !p.is_empty() && !out.contains(p) {
            out.push(p.clone());
        }
    }
    out
}

fn extract_zip_or_7z(
    path: &Path,
    staging: &Path,
    settings: &ArchiveSettings,
    passwords: &[String],
) -> Result<(usize, Option<String>), String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let entries = read_zip_cd(&mut file)?;
    let encrypted = entries.iter().any(|e| (e.flags & 1) != 0);
    if encrypted {
        return extract_with_7zip(path, staging, settings, passwords);
    }
    let mut count = 0usize;
    for e in &entries {
        if e.is_symlink {
            return Err(format!("ZIP içinde sembolik bağ reddedildi: {}", e.name));
        }
        let rel = safe_entry_path(&e.name)?;
        if e.is_dir {
            fs::create_dir_all(staging.join(&rel)).map_err(|err| err.to_string())?;
            continue;
        }
        let out_path = staging.join(&rel);
        if let Some(p) = out_path.parent() {
            fs::create_dir_all(p).map_err(|err| err.to_string())?;
        }
        let mut out_file = File::create(&out_path).map_err(|err| err.to_string())?;
        verify_or_write_zip_entry(&mut file, e, Some(&mut out_file))?;
        count += 1;
    }
    Ok((count, None))
}

fn extract_xz_tar(
    path: &Path,
    staging: &Path,
    settings: &ArchiveSettings,
    passwords: &[String],
) -> Result<(usize, Option<String>), String> {
    if let Some(xz) = detect_xz_binary() {
        let mut child = Command::new(xz)
            .arg("-dc")
            .arg(path)
            .env_clear()
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("xz çalıştırılamadı: {e}"))?;
        let stdout = child.stdout.take().ok_or("xz çıktısı alınamadı")?;
        let res = extract_tar_reader(stdout, staging, false);
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("xz açma başarısız oldu".into());
        }
        return res.map(|n| (n, None));
    }
    // 7-Zip iki aşamalı açabilir: .tar.xz → .tar → içerik
    extract_with_7zip(path, staging, settings, passwords)
}

fn extract_single_xz(
    path: &Path,
    staging: &Path,
    stem: &str,
    settings: &ArchiveSettings,
    passwords: &[String],
) -> Result<(usize, Option<String>), String> {
    if let Some(xz) = detect_xz_binary() {
        let mut child = Command::new(xz)
            .arg("-dc")
            .arg(path)
            .env_clear()
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("xz çalıştırılamadı: {e}"))?;
        let mut stdout = child.stdout.take().ok_or("xz çıktısı alınamadı")?;
        let rel = safe_entry_path(stem)?;
        let mut out = File::create(staging.join(&rel)).map_err(|e| e.to_string())?;
        io::copy(&mut stdout, &mut out).map_err(|e| e.to_string())?;
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("xz açma başarısız oldu".into());
        }
        return Ok((1, None));
    }
    extract_with_7zip(path, staging, settings, passwords)
}

fn extract_with_7zip(
    path: &Path,
    staging: &Path,
    settings: &ArchiveSettings,
    passwords: &[String],
) -> Result<(usize, Option<String>), String> {
    let bin = detect_7zip(settings.seven_zip_path.as_deref())
        .ok_or("7-Zip (7zz/7z) bulunamadı; Ayarlar → Genel → Arşivler bölümünden yolunu seçin")?;

    // Önce parolasız, sonra aday parolalarla dene.
    let mut tries: Vec<Option<&str>> = vec![None];
    for p in passwords {
        tries.push(Some(p.as_str()));
    }
    let mut last_err = String::new();
    for pw in tries {
        let _ = fs::remove_dir_all(staging);
        fs::create_dir_all(staging).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&bin);
        cmd.arg("x")
            .arg("-y")
            .arg("-bd")
            .arg("-snl-") // sembolik bağlantıları açma
            .arg(format!("-o{}", staging.display()));
        match pw {
            Some(p) => cmd.arg(format!("-p{p}")),
            None => cmd.arg("-p"),
        };
        cmd.arg("--").arg(path).env_clear();
        let out = cmd
            .output()
            .map_err(|e| format!("7-Zip çalıştırılamadı: {e}"))?;
        if out.status.success() {
            let files = audit_staging_tree(staging)?;
            return Ok((files, pw.map(String::from)));
        }
        last_err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if last_err.is_empty() {
            last_err = String::from_utf8_lossy(&out.stdout).trim().to_string();
        }
    }
    Err(if last_err.is_empty() {
        "7-Zip arşivi açamadı (parola yanlış veya arşiv hasarlı)".into()
    } else {
        format!("7-Zip hatası: {last_err}")
    })
}

/// Çıkarılan geçici ağaçta symlink veya sınır aşımı olmadığını denetler.
fn audit_staging_tree(root: &Path) -> Result<usize, String> {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut files = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err("çıkarılan klasör derinliği sınırı aşıldı".into());
        }
        for ent in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
            let p = ent.path();
            let meta = fs::symlink_metadata(&p).map_err(|e| e.to_string())?;
            if meta.file_type().is_symlink() {
                let _ = fs::remove_file(&p);
                return Err(format!(
                    "çıkarılan sembolik bağ reddedildi: {}",
                    p.display()
                ));
            }
            if meta.is_dir() {
                stack.push((p, depth + 1));
            } else {
                files += 1;
                if files > MAX_ENTRIES {
                    return Err("çıkarılan dosya sayısı sınırı aşıldı".into());
                }
            }
        }
    }
    Ok(files)
}

/// Arşivi 4 GB sınırına kadar bütünlük testinden geçirir (ZIP yerleşik CRC-32; 7z/RAR 7-Zip ile).
pub fn test_archive(
    archive_path: &Path,
    settings: &mut ArchiveSettings,
    extra_password: Option<&str>,
) -> Result<ArchiveTestReport, String> {
    let kind = detect_kind(archive_path).ok_or("desteklenmeyen arşiv türü")?;
    let size = fs::metadata(archive_path)
        .map_err(|e| format!("dosya okunamadı: {e}"))?
        .len();
    if settings.max_test_bytes > 0 && size > settings.max_test_bytes {
        return Ok(ArchiveTestReport {
            ok: true,
            skipped_too_large: true,
            kind,
            checked_entries: 0,
            damaged_entries: Vec::new(),
            used_password: None,
            message: "Dosya test üst sınırından büyük olduğu için test atlandı.".into(),
        });
    }

    let passwords = candidate_passwords(extra_password, &settings.passwords);
    match kind {
        ArchiveKind::Zip => {
            let mut file = File::open(archive_path).map_err(|e| e.to_string())?;
            let entries = read_zip_cd(&mut file)?;
            if entries.iter().any(|e| (e.flags & 1) != 0) {
                return test_with_7zip(archive_path, kind, settings, &passwords);
            }
            let mut checked = 0usize;
            let mut damaged = Vec::new();
            for e in &entries {
                if e.is_dir {
                    continue;
                }
                checked += 1;
                if let Err(reason) = verify_or_write_zip_entry(&mut file, e, None) {
                    damaged.push(DamagedZipEntry {
                        name: e.name.clone(),
                        local_header_offset: e.local_offset,
                        compressed_size: e.comp_size,
                        uncompressed_size: e.uncomp_size,
                        expected_crc32: e.crc32,
                        method: e.method,
                        reason,
                    });
                }
            }
            let ok = damaged.is_empty();
            Ok(ArchiveTestReport {
                ok,
                skipped_too_large: false,
                kind,
                checked_entries: checked,
                damaged_entries: damaged,
                used_password: None,
                message: if ok {
                    format!("{checked} girdi doğrulandı, hata yok.")
                } else {
                    "Bazı ZIP girişleri hasarlı; sunucudan yeniden indirilerek onarılabilir.".into()
                },
            })
        }
        ArchiveKind::Tar => {
            let f = File::open(archive_path).map_err(|e| e.to_string())?;
            let checked = extract_tar_reader(f, Path::new("."), true)?;
            Ok(ArchiveTestReport {
                ok: true,
                skipped_too_large: false,
                kind,
                checked_entries: checked,
                damaged_entries: Vec::new(),
                used_password: None,
                message: format!("{checked} TAR girdisi doğrulandı."),
            })
        }
        ArchiveKind::TarGz => {
            let f = File::open(archive_path).map_err(|e| e.to_string())?;
            let checked = extract_tar_reader(GzDecoder::new(f), Path::new("."), true)?;
            Ok(ArchiveTestReport {
                ok: true,
                skipped_too_large: false,
                kind,
                checked_entries: checked,
                damaged_entries: Vec::new(),
                used_password: None,
                message: format!("{checked} tar.gz girdisi doğrulandı."),
            })
        }
        ArchiveKind::SingleGz => {
            let f = File::open(archive_path).map_err(|e| e.to_string())?;
            let mut dec = GzDecoder::new(f);
            io::copy(&mut dec, &mut io::sink()).map_err(|e| format!("gzip bozuk: {e}"))?;
            Ok(ArchiveTestReport {
                ok: true,
                skipped_too_large: false,
                kind,
                checked_entries: 1,
                damaged_entries: Vec::new(),
                used_password: None,
                message: "gzip akışı doğrulandı.".into(),
            })
        }
        ArchiveKind::SevenZip | ArchiveKind::Rar | ArchiveKind::TarXz | ArchiveKind::SingleXz => {
            test_with_7zip(archive_path, kind, settings, &passwords)
        }
    }
}

fn test_with_7zip(
    path: &Path,
    kind: ArchiveKind,
    settings: &mut ArchiveSettings,
    passwords: &[String],
) -> Result<ArchiveTestReport, String> {
    let bin = detect_7zip(settings.seven_zip_path.as_deref()).ok_or("7-Zip (7zz/7z) bulunamadı")?;
    let mut tries: Vec<Option<&str>> = vec![None];
    for p in passwords {
        tries.push(Some(p.as_str()));
    }
    let mut last_err = String::new();
    for pw in tries {
        let mut cmd = Command::new(&bin);
        cmd.arg("t").arg("-bd");
        match pw {
            Some(p) => cmd.arg(format!("-p{p}")),
            None => cmd.arg("-p"),
        };
        cmd.arg("--").arg(path).env_clear();
        let out = cmd
            .output()
            .map_err(|e| format!("7-Zip testi çalıştırılamadı: {e}"))?;
        if out.status.success() {
            if let Some(p) = pw {
                settings.promote_password(p);
            }
            return Ok(ArchiveTestReport {
                ok: true,
                skipped_too_large: false,
                kind,
                checked_entries: 1,
                damaged_entries: Vec::new(),
                used_password: pw.map(String::from),
                message: "Arşiv bütünlük testinden geçti.".into(),
            });
        }
        last_err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    }
    Ok(ArchiveTestReport {
        ok: false,
        skipped_too_large: false,
        kind,
        checked_entries: 0,
        damaged_entries: Vec::new(),
        used_password: None,
        message: if last_err.is_empty() {
            "Arşiv bütünlük testinden geçemedi.".into()
        } else {
            last_err
        },
    })
}

impl Manager {
    /// G10: Hasarlı ZIP girişlerini HTTP Range ile sunucudan yalnızca bozuk aralık kadar
    /// yeniden indirip doğrular ve yerel ZIP dosyasında yerinde onarır.
    pub async fn repair_damaged_zip(
        &self,
        zip_path: &Path,
        source_url: &str,
    ) -> Result<ZipRepairReport, String> {
        let mut settings = ArchiveSettings::default();
        let report = test_archive(zip_path, &mut settings, None)?;
        if report.kind != ArchiveKind::Zip {
            return Err("yalnızca ZIP arşivleri yerinde onarılabilir".into());
        }
        let total_damaged = report.damaged_entries.len();
        if total_damaged == 0 {
            return Ok(ZipRepairReport {
                repaired: 0,
                failed: Vec::new(),
                total_damaged: 0,
            });
        }

        let allow_http = self
            .allow_insecure_http
            .load(std::sync::atomic::Ordering::Relaxed);
        let client = self
            .network()
            .client_with(allow_http, &[], None)
            .map_err(|e| e.to_string())?;
        let mut repaired = 0usize;
        let mut failed = Vec::new();

        for dmg in report.damaged_entries {
            let data_off = {
                let mut f = File::open(zip_path).map_err(|e| e.to_string())?;
                match read_zip_local_data_offset(&mut f, dmg.local_header_offset) {
                    Ok(o) => o,
                    Err(e) => {
                        failed.push(format!("{}: {e}", dmg.name));
                        continue;
                    }
                }
            };
            if dmg.compressed_size == 0 {
                failed.push(format!("{}: boş sıkıştırılmış boyut", dmg.name));
                continue;
            }
            let end_byte = data_off + dmg.compressed_size - 1;
            let resp = match client
                .get(source_url)
                .header(
                    reqwest::header::RANGE,
                    format!("bytes={data_off}-{end_byte}"),
                )
                .send()
                .await
            {
                Ok(r) if r.status() == reqwest::StatusCode::PARTIAL_CONTENT => r,
                Ok(r) => {
                    failed.push(format!(
                        "{}: sunucu HTTP {} döndü",
                        dmg.name,
                        r.status().as_u16()
                    ));
                    continue;
                }
                Err(e) => {
                    failed.push(format!("{}: {e}", dmg.name));
                    continue;
                }
            };
            let bytes = match resp.bytes().await {
                Ok(b) if b.len() as u64 == dmg.compressed_size => b,
                Ok(b) => {
                    failed.push(format!(
                        "{}: beklenenden farklı aralık boyutu ({} != {})",
                        dmg.name,
                        b.len(),
                        dmg.compressed_size
                    ));
                    continue;
                }
                Err(e) => {
                    failed.push(format!("{}: {e}", dmg.name));
                    continue;
                }
            };

            // Önce gelen baytların CRC-32'sini doğrula, sonra yerel ZIP içine yaz!
            let crc_ok = verify_bytes_crc(&bytes, dmg.method, dmg.expected_crc32);
            if !crc_ok {
                failed.push(format!(
                    "{}: sunucudan gelen baytlar da CRC-32 tutmadı",
                    dmg.name
                ));
                continue;
            }
            let mut f = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(zip_path)
                .map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(data_off))
                .map_err(|e| e.to_string())?;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
            f.flush().map_err(|e| e.to_string())?;
            repaired += 1;
        }

        Ok(ZipRepairReport {
            repaired,
            failed,
            total_damaged,
        })
    }
}

fn verify_bytes_crc(compressed: &[u8], method: u16, expected_crc: u32) -> bool {
    let mut hasher = Crc32::new();
    match method {
        0 => hasher.update(compressed),
        8 => {
            let mut dec = DeflateDecoder::new(compressed);
            let mut buf = [0u8; 32 * 1024];
            loop {
                match dec.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => hasher.update(&buf[..n]),
                    Err(_) => return false,
                }
            }
        }
        _ => return false,
    }
    hasher.finalize() == expected_crc
}

fn unique_dir(parent: &Path, stem: &str) -> PathBuf {
    let clean = crate::name::sanitize(stem).unwrap_or_else(|| "arsiv".into());
    let first = parent.join(&clean);
    if !first.exists() {
        return first;
    }
    for i in 2..1000 {
        let cand = parent.join(format!("{clean} ({i})"));
        if !cand.exists() {
            return cand;
        }
    }
    parent.join(format!("{clean}-{}", std::process::id()))
}

fn unique_path(parent: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = parent.join(name);
    if !first.exists() {
        return first;
    }
    let s = name.to_string_lossy();
    let (base, ext) = match s.rsplit_once('.') {
        Some((b, e)) if !b.is_empty() => (b, format!(".{e}")),
        _ => (s.as_ref(), String::new()),
    };
    for i in 2..1000 {
        let cand = parent.join(format!("{base} ({i}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    parent.join(format!("{base}-{}{ext}", std::process::id()))
}
