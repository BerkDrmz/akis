//! Video, ses, canlı yayın ve yardımcı araçlar masaüstü köprüsü (I01–I14).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::explain::{Code, explain_in};
use akis_core::manager::ManagerError;
use akis_core::manager::gallery::{
    GalleryRecord, GalleryRunOutcome, GalleryStartRequest, looks_like_gallery_url,
};
use akis_core::manager::grabber::{UrlTargetKind, classify_url_target};
use akis_core::manager::streams::{LiveRecordOutcome, StreamDownloadOutcome};
use akis_core::manager::tools::{
    ToolInstall, ToolKind, ToolStatus, ToolUpdate, ToolsConfig, rollback_binary, tool_installs,
};
use akis_core::manager::video::{
    PlaylistPage, VideoDownloadRequest, VideoInfo, VideoPreferences, estimate_clip_size,
    looks_like_video_url, shorten_title_for_path,
};
use akis_core::{QueueId, Record};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager as _, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{Mgr, downloads_dir, err};

/// Etkin canlı yayın kayıtlarının durdurma sinyalleri (I10).
#[derive(Default)]
pub struct LiveRecorders {
    next_id: AtomicU64,
    active: Mutex<HashMap<u64, LiveEntry>>,
}

struct LiveEntry {
    info: ActiveLiveRecording,
    stop: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActiveLiveRecording {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub started_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveFinishedEvent {
    pub id: u64,
    pub title: String,
    pub outcome: Option<LiveRecordOutcome>,
    pub error: Option<String>,
}

/// Araçlar kurulu mu; sürüm sorulmaz, hemen döner.
#[tauri::command(async)]
pub fn tools_present(m: State<'_, Mgr>) -> Vec<ToolStatus> {
    m.present_tools()
}

/// Araçların sürümünü sormak birkaç saniye sürebilir: ana iş parçacığında çalışırsa pencere donar.
#[tauri::command(async)]
pub fn tools_inspect(m: State<'_, Mgr>) -> Vec<ToolStatus> {
    m.inspect_tools()
}

#[tauri::command]
pub fn tools_config_get(m: State<'_, Mgr>) -> ToolsConfig {
    m.tools_config()
}

#[tauri::command]
pub fn tools_config_set(m: State<'_, Mgr>, config: ToolsConfig) -> Result<ToolsConfig, String> {
    m.set_tools_config(config).map_err(err)
}

#[tauri::command]
pub async fn tools_pick_binary(app: AppHandle, kind: ToolKind) -> Option<String> {
    let en = lang::is_en(&app);
    let title = format!(
        "{}: {}",
        t(en, "Yardımcı araç ikilisini seç", "Select helper binary"),
        kind.display_name()
    );
    app.dialog()
        .file()
        .set_title(title)
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn tools_pick_ytdlp_config(app: AppHandle) -> Option<String> {
    let en = lang::is_en(&app);
    app.dialog()
        .file()
        .set_title(t(
            en,
            "yt-dlp yapılandırma dosyasını seç",
            "Select yt-dlp config file",
        ))
        .add_filter(t(en, "Yapılandırma", "Config"), &["conf", "txt", "cfg"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Süren araç kurulumları ve ne kadarının indiği.
#[tauri::command]
pub fn tools_installing() -> Vec<ToolInstall> {
    tool_installs()
}

/// Aracı resmî kaynağından SHA-256 listesiyle doğrulayıp kurar ya da günceller (I11).
#[tauri::command]
pub async fn tools_update(
    app: AppHandle,
    m: State<'_, Mgr>,
    kind: ToolKind,
) -> Result<ToolUpdate, String> {
    let m = m.inner().clone();
    let en = lang::is_en(&app);
    m.update_tool(kind)
        .await
        .map_err(|e| tool_update_error(&e.to_string(), kind, en))
}

/// Çekirdeğin Türkçe güncelleme hatasını İngilizce arayüz için karşılar.
fn tool_update_error(msg: &str, kind: ToolKind, en: bool) -> String {
    if !en {
        return msg.to_string();
    }
    let name = kind.display_name();
    if msg.contains("kullanımda") {
        format!("{name} is in use; try again when it finishes.")
    } else if msg.contains("SHA-256") {
        format!("{name}: the download did not match the published SHA-256; nothing was installed.")
    } else if msg.contains("çalışmadı") {
        format!("The downloaded {name} did not run on this computer; the previous copy was kept.")
    } else if msg.contains("özet listesinde") {
        format!("{name}: the published checksum list has no file for this computer.")
    } else if msg.contains("resmî bir kaynak yok") {
        format!("{name} has no official source Akış can download safely.")
    } else if msg.contains("yalnızca https") {
        "Helper tools are only downloaded over https.".into()
    } else {
        format!("Could not update {name}: {msg}")
    }
}

#[tauri::command(async)]
pub fn tools_rollback(m: State<'_, Mgr>, kind: ToolKind) -> Result<String, String> {
    let p = rollback_binary(kind, &m.tools_managed_dir())?;
    Ok(p.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn video_prefs_get(m: State<'_, Mgr>) -> VideoPreferences {
    m.video_prefs()
}

#[tauri::command]
pub fn video_prefs_set(
    m: State<'_, Mgr>,
    prefs: VideoPreferences,
) -> Result<VideoPreferences, String> {
    m.set_video_prefs(prefs).map_err(err)
}

#[tauri::command]
pub fn video_looks_like_url(url: String) -> bool {
    looks_like_video_url(&url)
}

#[tauri::command]
pub fn classify_url(url: String) -> UrlTargetKind {
    classify_url_target(&url)
}

#[tauri::command]
pub fn video_clip_estimate(
    total_bytes: Option<u64>,
    duration_secs: Option<f64>,
    tbr_kbps: Option<f64>,
    start_secs: f64,
    end_secs: f64,
) -> Option<u64> {
    estimate_clip_size(total_bytes, duration_secs, tbr_kbps, start_secs, end_secs)
}

/// Video hatası, arayüz dilinde: kısa başlık, ne yapılacağı ve ham ayrıntı.
#[derive(Debug, Serialize)]
pub struct VideoError {
    message: String,
    code: Option<Code>,
    title: String,
    why: String,
    raw: Option<String>,
}

fn video_error(app: &AppHandle, e: ManagerError) -> VideoError {
    let raw = e.to_string();
    match &e {
        ManagerError::Download(d) => {
            let x = explain_in(d.code(), lang::is_en(app));
            VideoError {
                message: format!("{}. {}", x.title, x.why),
                code: Some(d.code()),
                title: x.title.to_string(),
                why: x.why.to_string(),
                raw: Some(raw),
            }
        }
        _ => VideoError {
            message: raw.clone(),
            code: None,
            title: raw,
            why: String::new(),
            raw: None,
        },
    }
}

/// Süren çözümlemeyi durdurur (Vazgeç ya da pencere kapandı).
#[tauri::command]
pub fn video_probe_cancel(m: State<'_, Mgr>) {
    m.cancel_probe();
}

/// Video kapağı, `data:` adresi olarak (arayüz dış adreslere bağlanmaz).
#[tauri::command]
pub async fn video_thumbnail(m: State<'_, Mgr>, url: String) -> Result<Option<String>, String> {
    Ok(m.video_thumbnail(&url).await)
}

#[tauri::command]
pub async fn video_probe(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    cookie_browser: Option<String>,
    cookie_profile: Option<String>,
) -> Result<VideoInfo, VideoError> {
    m.probe_video(
        &url,
        None,
        cookie_browser.as_deref(),
        cookie_profile.as_deref(),
    )
    .await
    .map_err(|e| video_error(&app, e))
}

#[tauri::command]
pub async fn video_probe_playlist(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    start_index: usize,
    page_size: Option<usize>,
) -> Result<PlaylistPage, VideoError> {
    m.probe_playlist(&url, start_index, page_size.unwrap_or(50))
        .await
        .map_err(|e| video_error(&app, e))
}

/// Videoyu ana listeye ekler; ilerleme, duraklatma ve hata orada görünür.
#[tauri::command]
pub async fn video_add(
    app: AppHandle,
    m: State<'_, Mgr>,
    req: VideoDownloadRequest,
    title: Option<String>,
    queue_id: Option<QueueId>,
) -> Result<Record, VideoError> {
    m.add_video(&req, title.as_deref(), queue_id)
        .map_err(|e| video_error(&app, e))
}

#[tauri::command]
pub async fn video_download_hls(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    name: Option<String>,
    dir: Option<PathBuf>,
    concurrency: Option<usize>,
) -> Result<StreamDownloadOutcome, String> {
    let base_dir = dir.unwrap_or_else(|| downloads_dir(&app));
    let safe = shorten_title_for_path(
        name.as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("akis-stream"),
        &base_dir,
        "ts",
    );
    let out = base_dir.join(format!("{safe}.ts"));
    m.download_hls_stream(&url, &out, concurrency.unwrap_or(4), &[])
        .await
        .map_err(err)
}

#[tauri::command]
pub fn video_live_list(recorders: State<'_, LiveRecorders>) -> Vec<ActiveLiveRecording> {
    let mut out: Vec<_> = recorders
        .active
        .lock()
        .unwrap()
        .values()
        .map(|e| e.info.clone())
        .collect();
    out.sort_by_key(|r| r.id);
    out
}

#[tauri::command]
pub async fn video_live_start(
    app: AppHandle,
    m: State<'_, Mgr>,
    recorders: State<'_, LiveRecorders>,
    url: String,
    title: Option<String>,
    dir: Option<PathBuf>,
) -> Result<ActiveLiveRecording, String> {
    let base_dir = dir.unwrap_or_else(|| downloads_dir(&app));
    let label = title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("canli-yayin")
        .to_string();
    let id = recorders.next_id.fetch_add(1, Ordering::Relaxed) + 1;
    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let safe = shorten_title_for_path(&format!("{label}-{started_at}"), &base_dir, "mp4");
    let out_base = base_dir.join(safe);
    let stop = Arc::new(AtomicBool::new(false));
    let info = ActiveLiveRecording {
        id,
        url: url.clone(),
        title: label.clone(),
        started_at,
    };
    recorders.active.lock().unwrap().insert(
        id,
        LiveEntry {
            info: info.clone(),
            stop: stop.clone(),
        },
    );

    let mgr = m.inner().clone();
    let app_h = app.clone();
    tauri::async_runtime::spawn(async move {
        let res = mgr.record_live_hls(&url, &out_base, stop).await;
        if let Some(st) = app_h.try_state::<LiveRecorders>() {
            st.active.lock().unwrap().remove(&id);
        }
        let ev = match res {
            Ok(outcome) => LiveFinishedEvent {
                id,
                title: label,
                outcome: Some(outcome),
                error: None,
            },
            Err(e) => LiveFinishedEvent {
                id,
                title: label,
                outcome: None,
                error: Some(e.to_string()),
            },
        };
        let _ = app_h.emit("akis://live-finished", ev);
    });

    Ok(info)
}

#[tauri::command]
pub fn video_live_stop(recorders: State<'_, LiveRecorders>, id: u64) -> bool {
    if let Some(entry) = recorders.active.lock().unwrap().get(&id) {
        entry.stop.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// Etkin galeri indirmeleri için durdurma bayrakları (J02).
#[derive(Default)]
pub struct GalleryStoppers(Mutex<HashMap<u64, Arc<AtomicBool>>>);

#[tauri::command]
pub fn gallery_list(m: State<'_, Mgr>) -> Vec<GalleryRecord> {
    m.list_galleries()
}

#[tauri::command]
pub fn gallery_looks_like_url(url: String) -> bool {
    looks_like_gallery_url(&url)
}

#[tauri::command]
pub async fn gallery_start(
    app: AppHandle,
    m: State<'_, Mgr>,
    stoppers: State<'_, GalleryStoppers>,
    mut req: GalleryStartRequest,
) -> Result<GalleryRunOutcome, String> {
    if req.dir.is_none() {
        req.dir = Some(downloads_dir(&app));
    }
    let rec = m.upsert_gallery_record(&req).map_err(err)?;
    let stop = Arc::new(AtomicBool::new(false));
    stoppers.0.lock().unwrap().insert(rec.id, stop.clone());
    let out = m.run_gallery(req, stop).await.map_err(err);
    stoppers.0.lock().unwrap().remove(&rec.id);
    out
}

#[tauri::command]
pub fn gallery_stop(stoppers: State<'_, GalleryStoppers>, id: u64) -> bool {
    if let Some(flag) = stoppers.0.lock().unwrap().get(&id) {
        flag.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

#[tauri::command]
pub fn gallery_remove(m: State<'_, Mgr>, id: u64) -> Result<bool, String> {
    m.remove_gallery(id).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guncelleme_hatalari_ingilizce_arayuzde_cevrilir() {
        let k = ToolKind::YtDlp;
        let tr = "yt-dlp şu an kullanımda; işlem bitince tekrar deneyin.";
        assert_eq!(tool_update_error(tr, k, false), tr);
        assert!(tool_update_error(tr, k, true).contains("in use"));
        let sha = "SHA-256 doğrulaması başarısız (beklenen a, gelen b).";
        assert!(tool_update_error(sha, k, true).contains("nothing was installed"));
        let ran = "İndirilen yt-dlp bu bilgisayarda çalışmadı; önceki durum korundu.";
        assert!(tool_update_error(ran, k, true).contains("did not run"));
        let net = "https://github.com/x: HTTP 503";
        assert!(tool_update_error(net, k, true).starts_with("Could not update yt-dlp"));
    }
}
