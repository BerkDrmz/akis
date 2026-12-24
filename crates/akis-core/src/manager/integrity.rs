//! İçerik özetiyle kopya tespiti (§13 #18) ve yan dosyadan otomatik özet/imza keşfi (§13 #19).
//!
//! - #18: Tamamlanan dosyaların SHA-256 özetini dizinler; farklı bağlantı ya da addan inen
//!   birebir aynı içerikli dosyaları tespit edip `same_url` ayrımıyla bildirir.
//! - #19: İndirilen dosyanın yanındaki `.sha256`, `.sha256sum`, `SHA256SUMS(.txt)` ve
//!   `.minisig`/`.sig`/`.asc` yan dosyalarını otomatik arar, GNU/BSD özet biçimlerini ayrıştırır
//!   ve indirilen dosyayla karşılaştırır.

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{DownloadId, Event, Manager, ManagerError};
use crate::{Record, Status};

const CONTENT_HASH_INDEX_KEY: &str = "content_hash_index";
const MAX_SIDECAR_BYTES: usize = 512 * 1024;
const SIDECAR_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentDuplicate {
    pub other_id: DownloadId,
    pub other_name: String,
    pub other_url: String,
    pub other_path: PathBuf,
    pub sha256: String,
    /// Bağlantı kopyası mı (aynı URL) yoksa yalnızca içerik kopyası mı (farklı URL)?
    pub same_url: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    NotFound,
    FoundUnverified,
    Verified,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarDiscoveryReport {
    pub actual_sha256: String,
    pub checksum_source_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub checksum_matched: Option<bool>,
    pub signature_url: Option<String>,
    pub signature_status: SignatureStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct HashIndexEntry {
    id: DownloadId,
    name: String,
    url: String,
    path: PathBuf,
}

/// Dosyanın akışlı SHA-256 özetini hesaplar.
pub fn compute_file_sha256(path: &Path) -> Result<String, String> {
    use crate::checksum::{Algo, hash_file};
    let sums = hash_file(path, &[Algo::Sha256], None).map_err(|e| e.to_string())?;
    Ok(sums.into_iter().next().map(|(_, v)| v).unwrap_or_default())
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// §13 #19: GNU (`<hex>  dosya`, `<hex> *yol/dosya`), BSD (`SHA256 (dosya) = <hex>`) ve
/// tek satırlık çıplak `.sha256` biçimlerini ayrıştırır.
pub fn parse_checksum_manifest(
    text: &str,
    target_filename: &str,
    allow_bare_single: bool,
) -> Option<String> {
    let target_base = Path::new(target_filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(target_filename);
    let mut non_empty_lines = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        non_empty_lines.push(line);

        // BSD biçimi: SHA256 (dosya.tar.gz) = <64-hex>
        if let Some(rest) = line
            .strip_prefix("SHA256 (")
            .or_else(|| line.strip_prefix("SHA2-256 ("))
            && let Some((fname, right)) = rest.split_once(") = ")
        {
            let h = right.trim();
            let base = Path::new(fname.trim())
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(fname.trim());
            if is_sha256_hex(h) && base.eq_ignore_ascii_case(target_base) {
                return Some(h.to_ascii_lowercase());
            }
        }

        // GNU biçimi: <64-hex>  dosya  veya  <64-hex> *klasor/dosya
        let mut parts = line.splitn(2, char::is_whitespace);
        if let (Some(hash_cand), Some(rest)) = (parts.next(), parts.next())
            && is_sha256_hex(hash_cand)
        {
            let fname = rest.trim().trim_start_matches('*').trim_start_matches("./");
            let base = Path::new(fname)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(fname);
            if base.eq_ignore_ascii_case(target_base) {
                return Some(hash_cand.to_ascii_lowercase());
            }
        }
    }

    // Yalnızca `<url>.sha256` gibi dosya-özel yan dosyalarda çıplak 64-hex kabul edilir.
    if allow_bare_single && non_empty_lines.len() == 1 {
        let first = non_empty_lines[0].split_whitespace().next().unwrap_or("");
        if is_sha256_hex(first) {
            return Some(first.to_ascii_lowercase());
        }
    }
    None
}

/// İndirme adresi için yan dosya adaylarını üretir (`(url, allow_bare_single)` ve imza adayları).
pub fn sidecar_candidates(download_url: &str) -> (Vec<(String, bool)>, Vec<String>) {
    let Ok(parsed) = Url::parse(download_url.trim()) else {
        return (Vec::new(), Vec::new());
    };
    let mut base_no_query = parsed.clone();
    base_no_query.set_query(None);
    base_no_query.set_fragment(None);
    let file_url = base_no_query.as_str().to_string();

    let mut checksums = vec![
        (format!("{file_url}.sha256"), true),
        (format!("{file_url}.sha256sum"), true),
    ];
    if let Ok(dir_url) = base_no_query.join("./") {
        let d = dir_url.as_str().trim_end_matches('/');
        for name in [
            "SHA256SUMS",
            "SHA256SUMS.txt",
            "sha256sums.txt",
            "CHECKSUMS",
        ] {
            checksums.push((format!("{d}/{name}"), false));
        }
    }

    let sigs = vec![
        format!("{file_url}.minisig"),
        format!("{file_url}.asc"),
        format!("{file_url}.sig"),
    ];
    (checksums, sigs)
}

impl Manager {
    fn load_hash_index(&self) -> HashMap<String, Vec<HashIndexEntry>> {
        self.store
            .setting::<HashMap<String, Vec<HashIndexEntry>>>(CONTENT_HASH_INDEX_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn save_hash_index(&self, idx: &HashMap<String, Vec<HashIndexEntry>>) {
        let _ = self.store.set_setting(CONTENT_HASH_INDEX_KEY, idx);
    }

    /// §13 #18: Tamamlanan indirmenin SHA-256 özetini dizine ekler ve aynı içerikli
    /// mevcut dosyalar varsa listesini döner (bağlantı kopyası / içerik kopyası ayrımıyla).
    pub fn index_and_find_content_duplicates(
        &self,
        id: DownloadId,
        url: &str,
        name: &str,
        path: &Path,
    ) -> Result<(String, Vec<ContentDuplicate>), ManagerError> {
        let sha = compute_file_sha256(path).map_err(ManagerError::Refused)?;
        let dups = self.index_content(id, url, name, path, &sha);
        Ok((sha, dups))
    }

    /// Özeti bilinen dosyayı dizine ekler ve aynı içerikli diğer dosyaları döner.
    fn index_content(
        &self,
        id: DownloadId,
        url: &str,
        name: &str,
        path: &Path,
        sha: &str,
    ) -> Vec<ContentDuplicate> {
        let sha = sha.to_ascii_lowercase();
        let mut idx = self.load_hash_index();
        let entries = idx.entry(sha.clone()).or_default();

        // Diskte artık olmayan eski kayıtları temizle.
        entries.retain(|e| e.path.is_file());

        let mut dups = Vec::new();
        for existing in entries.iter() {
            if existing.id != id && existing.path != path {
                dups.push(ContentDuplicate {
                    other_id: existing.id,
                    other_name: existing.name.clone(),
                    other_url: existing.url.clone(),
                    other_path: existing.path.clone(),
                    sha256: sha.clone(),
                    same_url: existing.url == url,
                });
            }
        }

        // Ayrıca `Store`'daki mevcut tamamlanmış kayıtların bilinen `sha256` alanlarını da tara.
        if let Ok(all) = self.list() {
            for r in all {
                if r.id != id
                    && r.sha256
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&sha))
                    && let Some(ref p) = r.path
                    && p.is_file()
                    && p != path
                    && !dups.iter().any(|d| d.other_id == r.id)
                {
                    dups.push(ContentDuplicate {
                        other_id: r.id,
                        other_name: r.name.unwrap_or_else(|| p.display().to_string()),
                        other_url: r.url.clone(),
                        other_path: p.clone(),
                        sha256: sha.clone(),
                        same_url: r.url == url,
                    });
                }
            }
        }

        if !entries.iter().any(|e| e.id == id && e.path == path) {
            entries.push(HashIndexEntry {
                id,
                name: name.to_string(),
                url: url.to_string(),
                path: path.to_path_buf(),
            });
        }
        self.save_hash_index(&idx);
        dups
    }

    /// §13 #19: İndirilen dosya için yan özet (`SHA256SUMS`, `.sha256`) ve imza (`.minisig`, `.asc`, `.sig`)
    /// dosyalarını otomatik bulup doğrular.
    pub async fn discover_sidecar_integrity(
        &self,
        download_url: &str,
        file_path: &Path,
    ) -> Result<SidecarDiscoveryReport, ManagerError> {
        let actual_sha = compute_file_sha256(file_path).map_err(ManagerError::Refused)?;
        // Özet listesinde sunucudaki ad geçer; diskteki ad çakışmadan ötürü `ad (1).uz`
        // olmuş ya da kullanıcı yeniden adlandırmış olabilir. Önce bağlantıdaki ad denenir.
        let mut names: Vec<String> = Vec::new();
        if let Some(seg) = Url::parse(download_url.trim())
            .ok()
            .and_then(|u| u.path_segments()?.next_back().map(str::to_owned))
            .filter(|s| !s.is_empty())
        {
            names.push(
                percent_encoding::percent_decode_str(&seg)
                    .decode_utf8_lossy()
                    .into_owned(),
            );
        }
        if let Some(local) = file_path.file_name().and_then(|s| s.to_str())
            && !names.iter().any(|n| n == local)
        {
            names.push(local.to_owned());
        }
        // İndirmeyle aynı ağ ayarları: site kuralının proxy'si ve onaylanmış sertifikası
        // (kendinden imzalı sunucuda yan dosya da aynı sertifikayla gelir).
        let opts = self.options_for(
            download_url,
            self.default_dir(),
            &crate::DownloadSettings::default(),
        );
        let client =
            opts.network
                .client_with(opts.allow_insecure_http, &opts.trusted_certs, None)?;
        let (checksum_cands, sig_cands) = sidecar_candidates(download_url);

        let mut checksum_source: Option<String> = None;
        let mut expected_sha: Option<String> = None;
        for (cand_url, allow_bare) in checksum_cands {
            let Ok(Ok(resp)) =
                tokio::time::timeout(SIDECAR_TIMEOUT, client.get(&cand_url).send()).await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            if bytes.len() > MAX_SIDECAR_BYTES {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            if let Some(found) = names
                .iter()
                .find_map(|n| parse_checksum_manifest(&text, n, allow_bare))
            {
                checksum_source = Some(cand_url);
                expected_sha = Some(found);
                break;
            }
        }

        let checksum_matched = expected_sha
            .as_ref()
            .map(|exp| exp.eq_ignore_ascii_case(&actual_sha));

        let mut signature_url: Option<String> = None;
        let mut signature_status = SignatureStatus::NotFound;
        for sig_url in sig_cands {
            let Ok(Ok(resp)) =
                tokio::time::timeout(SIDECAR_TIMEOUT, client.head(&sig_url).send()).await
            else {
                continue;
            };
            if resp.status().is_success() {
                signature_url = Some(sig_url);
                signature_status = SignatureStatus::FoundUnverified;
                break;
            }
        }

        let detail = match checksum_matched {
            Some(true) => format!(
                "Yan dosya özeti doğrulandı ({}).",
                checksum_source.as_deref().unwrap_or("")
            ),
            Some(false) => format!(
                "UYARI: Yan dosya SHA-256 özeti uyuşmuyor! Beklenen {}, hesaplanan {actual_sha}.",
                expected_sha.as_deref().unwrap_or("")
            ),
            None => "Sunucuda eşleşen SHA-256 yan dosyası bulunamadı.".into(),
        };

        Ok(SidecarDiscoveryReport {
            actual_sha256: actual_sha,
            checksum_source_url: checksum_source,
            expected_sha256: expected_sha,
            checksum_matched,
            signature_url,
            signature_status,
            detail,
        })
    }
}

impl Manager {
    /// Biten bir indirmenin ardından her ön yüzde (masaüstü, `akis serve`, `akis get`) aynı
    /// çalışan işler: dosyayı içerik özeti dizinine ekler (#18) ve etkin işlem hattı kuralı
    /// varsa onu çalıştırır. Aynı içerikli başka dosyaları döner.
    pub async fn after_finished(self: &Arc<Self>, record: Record) -> Vec<ContentDuplicate> {
        let mut dups = Vec::new();
        if let Some(path) = record.path.clone().filter(|p| p.is_file()) {
            let me = self.clone();
            let (id, url) = (record.id, record.url.clone());
            let name = record
                .name
                .clone()
                .or_else(|| path.file_name().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "dosya".into());
            // İndirme biterken hesaplanan özet kullanılır: büyük dosya ikinci kez okunmaz.
            // Özet yoksa ya da dosyanın boyutu kayıttan farklıysa (bitince değişmiş) yeniden
            // hesaplanır; bu iş çalışma iş parçacığını bekletmez.
            let known = record.sha256.clone().filter(|s| {
                is_sha256_hex(s) && std::fs::metadata(&path).ok().map(|m| m.len()) == record.size
            });
            if let Ok(Ok(found)) = tokio::task::spawn_blocking(move || match known {
                Some(sha) => Ok(me.index_content(id, &url, &name, &path, &sha)),
                None => me
                    .index_and_find_content_duplicates(id, &url, &name, &path)
                    .map(|(_, found)| found),
            })
            .await
            {
                dups = found;
            }
        }
        if self.pipeline_rules().iter().any(|r| r.enabled) {
            let _ = self.run_pipeline_for_record(&record, false, None).await;
        }
        dups
    }

    /// Ekransız kullanım (`akis serve`) için: indirme sürerken bitip `Done` olan her kayıtta
    /// `after_finished` çalışır. Masaüstü bunu kendi olay döngüsünden çağırdığı için başlatmaz.
    pub fn run_finish_hooks(self: &Arc<Self>) {
        if self.finish_hooks.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut rx = self.subscribe();
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut running: HashSet<DownloadId> = HashSet::new();
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                match ev {
                    Event::Updated { record } if record.status == Status::Running => {
                        running.insert(record.id);
                    }
                    Event::Updated { record } => {
                        // Yalnızca bu süreçte koşup biten indirme: açılışta zaten "tamam" olan
                        // ya da yeniden adlandırılan kayıt işlem hattını yeniden tetiklemez.
                        if !running.remove(&record.id) || record.status != Status::Done {
                            continue;
                        }
                        let Some(m) = me.upgrade() else { return };
                        tokio::spawn(async move {
                            m.after_finished(record).await;
                        });
                    }
                    Event::Removed { id } => {
                        running.remove(&id);
                    }
                    _ => {}
                }
            }
        });
    }
}
