//! Kural motoru, "tamamlanınca" işlem hattı, antivirüs ve bildirim kanalları masaüstü köprüsü (§6, §13 #11–#13).

use std::collections::HashMap;
use std::path::PathBuf;

use akis_core::manager::ecosystem::{FinderTagColor, open_quick_look, set_macos_finder_tags};
use akis_core::manager::importers::{
    ImportIssue, ImportIssueKind, ManagerImportBatch, import_from_manager_text, vet_import_dir,
};
use akis_core::manager::integrity::{ContentDuplicate, SidecarDiscoveryReport};
use akis_core::manager::metered::{MeteredConfig, MeteredStatus};
use akis_core::manager::pac::{SystemProxyInfo, detect_system_proxy, fetch_and_cache_pac};
use akis_core::manager::pipeline::{
    AntivirusConfig, AvScanReport, NotifyChannel, PipelineLogEntry, PipelineRule,
    PipelineRunReport, find_antivirus_scanner, scan_file_antivirus,
};
use akis_core::manager::plugins::{
    DEFAULT_WASM_FUEL, InstalledPlugin, PluginManifest, reference_plugins, run_wasm_url_rewriter,
};
use akis_core::manager::priority::PriorityClass;
use akis_core::manager::protocol_cache::HostProtocolProfile;
use akis_core::manager::stats::{StatsSummary, StatsWindow, TimelineEvent};
use akis_core::manager::sync::{SyncReport, SyncStatus};
use akis_core::manager::throttle::{QuotaStatus, ThrottleConfig};
use akis_core::manager::torrent::TorrentAddOptions;
use akis_core::{AddRequest, DownloadId, DownloadSettings, Record};
use serde::Serialize;
use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{Mgr, downloads_dir, err};

#[derive(Debug, Clone, Serialize)]
pub struct PipelineStateSnapshot {
    pub rules: Vec<PipelineRule>,
    pub channels: Vec<NotifyChannel>,
    pub antivirus: AntivirusConfig,
    pub detected_scanner: Option<String>,
    pub logs: Vec<PipelineLogEntry>,
}

fn snapshot(m: &Mgr) -> PipelineStateSnapshot {
    let av = m.antivirus_config();
    let detected = find_antivirus_scanner(&av).map(|p| p.to_string_lossy().into_owned());
    PipelineStateSnapshot {
        rules: m.pipeline_rules(),
        channels: m.notify_channels(),
        antivirus: av,
        detected_scanner: detected,
        logs: m.pipeline_logs(),
    }
}

/// İndirme bitince etkin işlem hattı kurallarını arka planda çalıştırır (`shell.rs`).
pub fn on_finished(app: &AppHandle, record: Record) {
    let Some(mgr_state) = app.try_state::<Mgr>() else {
        return;
    };
    let m = mgr_state.inner().clone();
    // §13 #18: Tamamlanan dosyayı içerik özeti dizinine ekle.
    if let Some(ref p) = record.path {
        let nm = record
            .name
            .as_deref()
            .or_else(|| p.file_name().and_then(|s| s.to_str()))
            .unwrap_or("dosya");
        let _ = m.index_and_find_content_duplicates(record.id, &record.url, nm, p);
    }
    if m.pipeline_rules().iter().all(|r| !r.enabled) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let _ = m.run_pipeline_for_record(&record, false, None).await;
    });
}

#[tauri::command]
pub fn pipeline_state(m: State<'_, Mgr>) -> PipelineStateSnapshot {
    snapshot(&m)
}

#[tauri::command]
pub fn pipeline_save_rules(
    m: State<'_, Mgr>,
    rules: Vec<PipelineRule>,
) -> Result<PipelineStateSnapshot, String> {
    m.set_pipeline_rules(rules).map_err(err)?;
    Ok(snapshot(&m))
}

#[tauri::command]
pub fn pipeline_save_channel(
    m: State<'_, Mgr>,
    channel: NotifyChannel,
    secret: Option<String>,
) -> Result<PipelineStateSnapshot, String> {
    m.save_notify_channel(channel, secret.as_deref())
        .map_err(err)?;
    Ok(snapshot(&m))
}

#[tauri::command]
pub fn pipeline_delete_channel(
    m: State<'_, Mgr>,
    id: String,
) -> Result<PipelineStateSnapshot, String> {
    m.delete_notify_channel(&id).map_err(err)?;
    Ok(snapshot(&m))
}

#[tauri::command]
pub async fn pipeline_test_channel(m: State<'_, Mgr>, id: String) -> Result<String, String> {
    m.send_channel_notification(
        &id,
        "Akış — Test",
        "Bildirim kanalı bağlantısı başarıyla doğrulandı.",
    )
    .await
    .map_err(err)
}

#[tauri::command]
pub fn pipeline_save_antivirus(
    m: State<'_, Mgr>,
    config: AntivirusConfig,
) -> Result<PipelineStateSnapshot, String> {
    m.set_antivirus_config(config).map_err(err)?;
    Ok(snapshot(&m))
}

#[tauri::command]
pub async fn pipeline_pick_scanner(app: AppHandle) -> Option<String> {
    let en = lang::is_en(&app);
    app.dialog()
        .file()
        .set_title(t(en, "Antivirüs tarayıcısı seç", "Select antivirus scanner"))
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn pipeline_scan_download(
    m: State<'_, Mgr>,
    id: DownloadId,
) -> Result<AvScanReport, String> {
    let rec = m
        .list()
        .map_err(err)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("İndirme bulunamadı.")?;
    let path = rec.path.ok_or("İndirmenin dosya yolu yok.")?;
    let cfg = m.antivirus_config();
    tokio::task::spawn_blocking(move || scan_file_antivirus(&path, &cfg))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn pipeline_dry_run(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    filename: Option<String>,
    category: Option<String>,
    size_bytes: Option<u64>,
) -> Result<Vec<PipelineRunReport>, String> {
    let base_dir = downloads_dir(&app);
    let name = filename
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "ornek.bin".into());
    let rec = Record {
        id: 0,
        url,
        dir: base_dir.clone(),
        name: Some(name.clone()),
        status: akis_core::Status::Done,
        size: size_bytes,
        downloaded: size_bytes.unwrap_or(0),
        connections: 1,
        expected_sha256: None,
        sha256: None,
        path: Some(base_dir.join(&name)),
        error: None,
        error_code: None,
        created_at: 0,
        updated_at: 0,
        finished_at: Some(0),
        settings: Default::default(),
        needs_link: false,
        queue_id: None,
        queue_pos: None,
        category,
        note: None,
        missing: false,
        checks: Vec::new(),
        pending_name: None,
        replaces: None,
        started_at: Some(0),
        active_ms: 0,
    };
    Ok(m.run_pipeline_for_record(&rec, true, None).await)
}

#[tauri::command]
pub fn integrity_find_duplicates(
    m: State<'_, Mgr>,
    id: DownloadId,
) -> Result<Vec<ContentDuplicate>, String> {
    let rec = m
        .list()
        .map_err(err)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("İndirme bulunamadı.")?;
    let path = rec.path.ok_or("Dosya yolu yok.")?;
    let name = rec
        .name
        .as_deref()
        .or_else(|| path.file_name().and_then(|s| s.to_str()))
        .unwrap_or("dosya");
    let (_, dups) = m
        .index_and_find_content_duplicates(rec.id, &rec.url, name, &path)
        .map_err(err)?;
    Ok(dups)
}

#[tauri::command]
pub async fn integrity_verify_sidecar(
    m: State<'_, Mgr>,
    id: DownloadId,
) -> Result<SidecarDiscoveryReport, String> {
    let rec = m
        .list()
        .map_err(err)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("İndirme bulunamadı.")?;
    let path = rec.path.ok_or("Dosya yolu yok.")?;
    m.discover_sidecar_integrity(&rec.url, &path)
        .await
        .map_err(err)
}

#[tauri::command]
pub fn stats_summary(m: State<'_, Mgr>, window: StatsWindow) -> Result<StatsSummary, String> {
    m.stats_summary(window).map_err(err)
}

#[tauri::command]
pub fn download_timeline(
    m: State<'_, Mgr>,
    id: DownloadId,
) -> Result<Vec<TimelineEvent>, String> {
    m.download_timeline(id).map_err(err)
}

#[tauri::command]
pub fn metered_status(m: State<'_, Mgr>) -> MeteredStatus {
    m.metered_status()
}

#[tauri::command]
pub fn metered_config_get(m: State<'_, Mgr>) -> MeteredConfig {
    m.metered_config()
}

#[tauri::command]
pub fn metered_config_set(
    m: State<'_, Mgr>,
    config: MeteredConfig,
) -> Result<MeteredConfig, String> {
    m.set_metered_config(config).map_err(err)
}

#[tauri::command]
pub async fn video_download_subtitles_only(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    langs: Vec<String>,
    dir: Option<PathBuf>,
) -> Result<String, String> {
    let dest = dir.unwrap_or_else(|| downloads_dir(&app));
    let out = m
        .download_subtitles_only(&url, &langs, Some(dest))
        .await
        .map_err(err)?;
    Ok(out.to_string_lossy().into_owned())
}

/// İçe aktarma sonucu: ayrıştırılan toplu iş + gerçekten eklenen / eklenemeyen sayıları ve nedenler.
#[derive(Debug, Clone, Serialize)]
pub struct ManagerImportReport {
    #[serde(flatten)]
    pub batch: ManagerImportBatch,
    /// Listeye eklenen kayıt sayısı.
    pub added: usize,
    /// Ayrıştırılan ama eklenemeyen kayıt sayısı (`skipped` ayrıştırmada atlananlardır).
    pub failed: usize,
    /// Klasörü reddedilip varsayılan indirme klasörüne düşürülen kayıt sayısı.
    pub dir_fallbacks: usize,
    pub default_dir: String,
    /// Kullanıcıya gösterilecek nedenler (seçili dilde, sınırlı sayıda).
    pub problems: Vec<String>,
}

const MAX_IMPORT_PROBLEMS: usize = 20;

fn import_issue_text(en: bool, issue: &ImportIssue) -> String {
    let label = match issue.kind {
        ImportIssueKind::UnsupportedUrl => t(en, "Desteklenmeyen adres", "Unsupported address"),
        ImportIssueKind::MissingUrl => t(en, "İndirme adresi yok", "No download address"),
        ImportIssueKind::LimitReached => t(
            en,
            "Kayıt sınırı aşıldı, alınmayan kayıt",
            "Entry limit reached, entries not taken",
        ),
        ImportIssueKind::FilenameIgnored => t(
            en,
            "Birden çok adresli blokta dosya adı uygulanmadı",
            "File name not applied to a block with several addresses",
        ),
    };
    format!("{label}: {}", issue.detail)
}

/// İçe aktarılan dosyayı metne çevirir (UTF-8, BOM'lu UTF-16 da olur).
fn read_import_text(en: bool, path: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(err)?;
    let utf16 = |le: bool| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes(*c)
                } else {
                    u16::from_be_bytes(*c)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Ok(utf16(true));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Ok(utf16(false));
    }
    String::from_utf8(bytes).map_err(|_| {
        t(
            en,
            "Dosya metin değil ya da UTF-8 değil.",
            "The file is not text or not UTF-8.",
        )
        .to_string()
    })
}

#[tauri::command]
pub async fn import_manager_file(
    app: AppHandle,
    m: State<'_, Mgr>,
    queue: bool,
) -> Result<Option<ManagerImportReport>, String> {
    let en = lang::is_en(&app);
    let Some(picked) = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "aria2 / JDownloader / Motrix / Tarayıcı dosyası seç",
            "Select aria2 / JDownloader / Motrix / Browser export",
        ))
        .add_filter(
            t(en, "Yönetici dışa aktarımı", "Manager export"),
            &["session", "crawljob", "json", "csv", "txt"],
        )
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let text = read_import_text(en, &picked)?;
    let fname = picked
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("import.txt");
    let batch = import_from_manager_text(fname, &text).map_err(|e| e.message(en))?;

    let default_dir = downloads_dir(&app);
    let mut problems: Vec<String> = batch
        .issues
        .iter()
        .map(|i| import_issue_text(en, i))
        .collect();
    // Aynı klasör her kayıtta yeniden denetlenmesin (yazma denemesi dosya açar).
    let mut vetted: HashMap<String, Option<PathBuf>> = HashMap::new();
    let (mut added, mut failed, mut dir_fallbacks) = (0usize, 0usize, 0usize);
    for task in &batch.tasks {
        let dir = match task.dir.as_deref() {
            None => None,
            Some(raw) => {
                if let Some(v) = vetted.get(raw) {
                    if v.is_none() {
                        dir_fallbacks += 1;
                    }
                    v.clone()
                } else {
                    let v = match vet_import_dir(raw, &default_dir) {
                        Ok(p) => Some(p),
                        Err(why) => {
                            dir_fallbacks += 1;
                            problems.push(format!(
                                "{}: {raw} ({}) → {}",
                                t(en, "Klasör kullanılmadı", "Folder not used"),
                                why.message(en),
                                t(en, "varsayılan klasör", "default folder"),
                            ));
                            None
                        }
                    };
                    vetted.insert(raw.to_string(), v.clone());
                    v
                }
            }
        };
        let res = if task.url.to_ascii_lowercase().starts_with("magnet:?") {
            m.add_magnet(
                &task.url,
                TorrentAddOptions {
                    save_dir: dir,
                    ..Default::default()
                },
            )
            .map(|_| ())
            .map_err(err)
        } else {
            let settings = DownloadSettings {
                headers: task.headers.clone(),
                ..Default::default()
            };
            m.add(AddRequest {
                url: task.url.clone(),
                // Reddedilen klasörde `None`: kullanıcının varsayılan (ya da kategori) klasörü.
                dir,
                name: task.name.clone(),
                connections: None,
                expected_sha256: None,
                settings,
                queue,
                queue_id: None,
                category: None,
                note: task.package.clone(),
                on_duplicate: None,
            })
            .map(|_| ())
            .map_err(err)
        };
        match res {
            Ok(()) => added += 1,
            Err(e) => {
                failed += 1;
                problems.push(format!("{}: {e}", task.url));
            }
        }
    }
    if problems.len() > MAX_IMPORT_PROBLEMS {
        let more = problems.len() - MAX_IMPORT_PROBLEMS;
        problems.truncate(MAX_IMPORT_PROBLEMS);
        problems.push(format!("… +{more}"));
    }
    Ok(Some(ManagerImportReport {
        batch,
        added,
        failed,
        dir_fallbacks,
        default_dir: default_dir.to_string_lossy().into_owned(),
        problems,
    }))
}

#[tauri::command]
pub fn sync_status(m: State<'_, Mgr>) -> SyncStatus {
    m.sync_status()
}

#[tauri::command]
pub async fn sync_export_encrypted(
    app: AppHandle,
    m: State<'_, Mgr>,
    passphrase: String,
) -> Result<Option<SyncReport>, String> {
    let en = lang::is_en(&app);
    let Some(picked) = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "Şifreli eşitleme dosyasını kaydet",
            "Save encrypted sync file",
        ))
        .set_file_name("akis.akis-sync")
        .add_filter(t(en, "Akış şifreli eşitleme", "Akış encrypted sync"), &["akis-sync"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let mgr = m.inner().clone();
    tokio::task::spawn_blocking(move || mgr.export_encrypted_sync(&picked, &passphrase))
        .await
        .map_err(err)?
        .map(Some)
        .map_err(err)
}

#[tauri::command]
pub async fn sync_import_encrypted(
    app: AppHandle,
    m: State<'_, Mgr>,
    passphrase: String,
    force: bool,
) -> Result<Option<SyncReport>, String> {
    let en = lang::is_en(&app);
    let Some(picked) = app
        .dialog()
        .file()
        .set_title(t(
            en,
            "Şifreli eşitleme dosyası seç",
            "Select encrypted sync file",
        ))
        .add_filter(t(en, "Akış şifreli eşitleme", "Akış encrypted sync"), &["akis-sync"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let mgr = m.inner().clone();
    tokio::task::spawn_blocking(move || mgr.import_encrypted_sync(&picked, &passphrase, force))
        .await
        .map_err(err)?
        .map(Some)
        .map_err(err)
}

#[tauri::command]
pub fn ecosystem_quick_look(m: State<'_, Mgr>, id: DownloadId) -> Result<(), String> {
    let rec = m
        .list()
        .map_err(err)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("İndirme bulunamadı.")?;
    let path = rec.path.ok_or("Dosya yolu yok.")?;
    open_quick_look(&path)
}

#[tauri::command]
pub fn ecosystem_set_finder_tag(
    m: State<'_, Mgr>,
    id: DownloadId,
    tag: String,
    color: FinderTagColor,
) -> Result<(), String> {
    let rec = m
        .list()
        .map_err(err)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or("İndirme bulunamadı.")?;
    let path = rec.path.ok_or("Dosya yolu yok.")?;
    set_macos_finder_tags(&path, &[(tag.as_str(), color)])
}

#[tauri::command]
pub fn throttle_config_get(m: State<'_, Mgr>) -> ThrottleConfig {
    m.throttle_config()
}

#[tauri::command]
pub fn throttle_config_set(
    m: State<'_, Mgr>,
    config: ThrottleConfig,
) -> Result<ThrottleConfig, String> {
    m.set_throttle_config(config).map_err(err)
}

#[tauri::command]
pub fn throttle_set_download_limit(
    m: State<'_, Mgr>,
    id: DownloadId,
    bps: u64,
) -> Result<ThrottleConfig, String> {
    m.set_download_speed_limit(id, bps).map_err(err)
}

#[tauri::command]
pub fn quota_status(m: State<'_, Mgr>) -> QuotaStatus {
    m.quota_status()
}

#[tauri::command]
pub fn network_detect_system_proxy() -> SystemProxyInfo {
    detect_system_proxy()
}

#[tauri::command]
pub async fn network_pick_pac_file(app: AppHandle) -> Option<String> {
    let en = lang::is_en(&app);
    app.dialog()
        .file()
        .set_title(t(en, "PAC proxy dosyası seç", "Select PAC proxy file"))
        .add_filter("PAC", &["pac", "dat", "js"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn network_load_pac(m: State<'_, Mgr>, url: String) -> Result<usize, String> {
    let u = url.trim();
    // Uzak PAC proxy'siz indirilir: seçili PAC'ın kendisinden geçseydi, yüklenmemiş betik
    // bağlantıyı kapalı tuttuğu için hiç indirilemezdi.
    let script = if u.starts_with("http://") || u.starts_with("https://") {
        m.load_remote_pac(u).await?
    } else {
        let client = m
            .network()
            .with_proxy(akis_core::net::Proxy::None)
            .client(false)
            .map_err(err)?;
        fetch_and_cache_pac(&client, u).await?
    };
    Ok(script.len())
}

#[tauri::command]
pub fn priority_get_all(m: State<'_, Mgr>) -> HashMap<DownloadId, PriorityClass> {
    m.download_priorities()
}

#[tauri::command]
pub fn priority_set(
    m: State<'_, Mgr>,
    id: DownloadId,
    class: PriorityClass,
) -> Result<PriorityClass, String> {
    m.set_download_priority(id, class).map_err(err)
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginsSnapshot {
    pub installed: Vec<InstalledPlugin>,
    pub reference_catalog: Vec<PluginManifest>,
}

#[tauri::command]
pub fn plugins_snapshot(m: State<'_, Mgr>) -> PluginsSnapshot {
    PluginsSnapshot {
        installed: m.installed_plugins(),
        reference_catalog: reference_plugins().into_iter().map(|(mf, _)| mf).collect(),
    }
}

#[tauri::command]
pub fn plugins_rollback(m: State<'_, Mgr>, id: String) -> Result<InstalledPlugin, String> {
    m.rollback_plugin(&id).map_err(err)
}

#[derive(Debug, Clone, Serialize)]
pub struct WasmSandboxDemoResult {
    pub rewritten: String,
    pub fuel_consumed: u64,
    pub memory_pages: usize,
    pub logs: Vec<String>,
}

/// Referans IPFS eklentisi için canlı yakıt sayaçlı WASM bayt kodu normalleştirici modülü üretip çalıştırır.
#[tauri::command]
pub fn plugins_run_sandbox_demo(url: String) -> Result<WasmSandboxDemoResult, String> {
    let (manifest, _) = reference_plugins()
        .into_iter()
        .next()
        .ok_or_else(|| "Referans eklenti bulunamadı.".to_string())?;
    let wasm = demo_lowercase_wasm();
    let (rewritten, exec) =
        run_wasm_url_rewriter(&wasm, &manifest, url.trim(), DEFAULT_WASM_FUEL)
            .map_err(|trap| trap.to_string())?;
    Ok(WasmSandboxDemoResult {
        rewritten,
        fuel_consumed: exec.fuel_consumed,
        memory_pages: exec.memory_pages,
        logs: exec.logs,
    })
}

fn demo_lowercase_wasm() -> Vec<u8> {
    fn push_sec(out: &mut Vec<u8>, id: u8, body: &[u8]) {
        out.push(id);
        let mut v = body.len() as u32;
        loop {
            let mut b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
        out.extend_from_slice(body);
    }
    let mut w = b"\0asm\x01\0\0\0".to_vec();
    push_sec(&mut w, 1, &[2, 0x60, 2, 0x7f, 0x7f, 0, 0x60, 2, 0x7f, 0x7f, 1, 0x7f]);
    let mut imp = vec![2u8];
    for (name, tidx) in [("akis_log", 0u8), ("akis_http_check", 1u8)] {
        imp.push(3);
        imp.extend_from_slice(b"env");
        imp.push(name.len() as u8);
        imp.extend_from_slice(name.as_bytes());
        imp.push(0x00);
        imp.push(tidx);
    }
    push_sec(&mut w, 2, &imp);
    push_sec(&mut w, 3, &[1, 1]);
    push_sec(&mut w, 5, &[1, 1, 1, 2]);
    let mut exp = vec![1u8, 11];
    exp.extend_from_slice(b"resolve_url");
    exp.extend_from_slice(&[0x00, 2]);
    push_sec(&mut w, 7, &exp);
    #[rustfmt::skip]
    let ops: Vec<u8> = vec![
        1, 2, 0x7f,
        0x41, 0x00, 0x21, 0x02,
        0x02, 0x40,
          0x03, 0x40,
            0x20, 0x02, 0x20, 0x01, 0x4e, 0x0d, 0x01,
            0x20, 0x00, 0x20, 0x02, 0x6a, 0x2d, 0x00, 0x00, 0x22, 0x03,
            0x41, 0xc1, 0x00, 0x4e,
            0x04, 0x40,
              0x20, 0x03, 0x41, 0xda, 0x00, 0x4c,
              0x04, 0x40,
                0x20, 0x00, 0x20, 0x02, 0x6a,
                0x20, 0x03, 0x41, 0x20, 0x6a,
                0x3a, 0x00, 0x00,
              0x0b,
            0x0b,
            0x20, 0x02, 0x41, 0x01, 0x6a, 0x21, 0x02,
            0x0c, 0x00,
          0x0b,
        0x0b,
        0x20, 0x00, 0x20, 0x01, 0x10, 0x00,
        0x20, 0x00, 0x20, 0x01, 0x10, 0x01, 0x1a,
        0x20, 0x01,
        0x0b,
    ];
    let mut sec10 = vec![1u8, ops.len() as u8];
    sec10.extend_from_slice(&ops);
    push_sec(&mut w, 10, &sec10);
    w
}

#[tauri::command]
pub fn network_host_protocols(m: State<'_, Mgr>) -> Vec<HostProtocolProfile> {
    let mut list: Vec<HostProtocolProfile> = m.host_protocols().into_values().collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    list
}

#[tauri::command]
pub async fn network_probe_protocol(
    m: State<'_, Mgr>,
    url: String,
) -> Result<HostProtocolProfile, String> {
    m.probe_host_protocol(url.trim()).await.map_err(err)
}

#[tauri::command]
pub fn power_plan_wake(unix_secs: i64) -> Result<akis_core::power::WakeSchedulePlan, String> {
    akis_core::power::plan_wake_schedule(unix_secs)
}

#[tauri::command]
pub fn power_list_wakes() -> Vec<String> {
    akis_core::power::list_scheduled_wakes()
}
