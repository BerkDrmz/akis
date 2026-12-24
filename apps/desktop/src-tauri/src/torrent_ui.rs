//! BitTorrent ve RSS masaüstü köprüsü (K01–K06).

use std::path::PathBuf;

use akis_core::manager::bt_portmap::PortMapStatus;
use akis_core::manager::torrent::{
    self, FilePriority, MAX_TORRENT_BYTES, TorrentAddOptions, TorrentRecord, TorrentSettings,
    TorrentState,
};
use akis_core::manager::torrent_rss::{RssFeed, RssPollSummary, RssRule, RssState};
use akis_core::manager::torrent_watch::WatchStatus;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::lang::{self, t};
use crate::{Mgr, err};

#[tauri::command]
pub fn torrent_list(m: State<'_, Mgr>) -> Vec<TorrentRecord> {
    m.list_torrents()
}

#[tauri::command]
pub fn torrent_settings_get(m: State<'_, Mgr>) -> TorrentSettings {
    m.torrent_settings()
}

/// Yönlendiricide port açma (NAT-PMP / PCP) durumu.
#[tauri::command]
pub fn torrent_port_status(m: State<'_, Mgr>) -> PortMapStatus {
    m.torrent_port_mapping()
}

#[tauri::command]
pub fn torrent_settings_set(
    m: State<'_, Mgr>,
    settings: TorrentSettings,
) -> Result<TorrentSettings, String> {
    m.set_torrent_settings(settings).map_err(err)
}

#[tauri::command]
pub fn torrent_add_magnet(
    m: State<'_, Mgr>,
    magnet: String,
    options: Option<TorrentAddOptions>,
) -> Result<TorrentRecord, String> {
    m.add_magnet(&magnet, options.unwrap_or_default())
        .map_err(err)
}

#[tauri::command]
pub fn torrent_add_file(
    m: State<'_, Mgr>,
    path: PathBuf,
    options: Option<TorrentAddOptions>,
) -> Result<TorrentRecord, String> {
    let meta = std::fs::metadata(&path).map_err(err)?;
    if meta.len() > MAX_TORRENT_BYTES as u64 {
        return Err("Torrent dosyası 10 MB üst sınırını aşıyor.".into());
    }
    let bytes = std::fs::read(&path).map_err(err)?;
    m.add_torrent_bytes(&bytes, options.unwrap_or_default())
        .map_err(err)
}

#[tauri::command]
pub async fn torrent_pick_file(app: AppHandle) -> Option<String> {
    let en = lang::is_en(&app);
    app.dialog()
        .file()
        .set_title(t(en, ".torrent dosyası seç", "Select .torrent file"))
        .add_filter("BitTorrent", &["torrent"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn torrent_pick_blocklist(app: AppHandle) -> Option<String> {
    let en = lang::is_en(&app);
    app.dialog()
        .file()
        .set_title(t(en, "IP engel listesi seç", "Select IP blocklist"))
        .add_filter(
            t(en, "Engel listesi", "Blocklist"),
            &["p2p", "txt", "dat", "cidr"],
        )
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn torrent_set_files(
    m: State<'_, Mgr>,
    id: u64,
    selected: Vec<usize>,
) -> Result<TorrentRecord, String> {
    m.set_torrent_files(id, &selected).map_err(err)
}

#[tauri::command]
pub fn torrent_set_file_priority(
    m: State<'_, Mgr>,
    id: u64,
    files: Vec<usize>,
    priority: FilePriority,
) -> Result<TorrentRecord, String> {
    m.set_torrent_file_priority(id, &files, priority)
        .map_err(err)
}

/// İzlenen klasör: bu oturumda eklenenler ve eklenemeyen dosyalar.
#[tauri::command]
pub fn torrent_watch_status(m: State<'_, Mgr>) -> WatchStatus {
    m.torrent_watch_status()
}

#[tauri::command]
pub async fn torrent_pick_watch_dir(app: AppHandle, start: Option<PathBuf>) -> Option<String> {
    let en = lang::is_en(&app);
    let mut d =
        app.dialog()
            .file()
            .set_title(t(en, "İzlenecek klasörü seç", "Choose a folder to watch"));
    if let Some(s) = start.filter(|s| s.is_dir()) {
        d = d.set_directory(s);
    }
    d.blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn torrent_rename_file(
    m: State<'_, Mgr>,
    id: u64,
    file_index: usize,
    stem: String,
    ext: String,
) -> Result<TorrentRecord, String> {
    m.rename_torrent_file(id, file_index, &stem, &ext)
        .map_err(err)
}

#[tauri::command(async)]
pub fn torrent_recheck(m: State<'_, Mgr>, id: u64) -> Result<TorrentRecord, String> {
    m.recheck_torrent(id).map_err(err)
}

#[tauri::command]
pub async fn torrent_reannounce(m: State<'_, Mgr>, id: u64) -> Result<TorrentRecord, String> {
    m.reannounce_torrent(id).await.map_err(err)
}

#[tauri::command]
pub fn torrent_add_tracker(
    m: State<'_, Mgr>,
    id: u64,
    url: String,
) -> Result<TorrentRecord, String> {
    m.add_torrent_tracker(id, &url).map_err(err)
}

#[tauri::command]
pub fn torrent_set_sequential(
    m: State<'_, Mgr>,
    id: u64,
    sequential: bool,
) -> Result<TorrentRecord, String> {
    m.set_torrent_sequential(id, sequential).map_err(err)
}

#[tauri::command]
pub fn torrent_set_state(
    m: State<'_, Mgr>,
    id: u64,
    state: TorrentState,
) -> Result<TorrentRecord, String> {
    m.set_torrent_state(id, state).map_err(err)
}

#[tauri::command]
pub fn torrent_delete(m: State<'_, Mgr>, id: u64, with_files: bool) -> Result<usize, String> {
    m.delete_torrent(id, with_files).map_err(err)
}

#[tauri::command]
pub fn torrent_copy_magnet(m: State<'_, Mgr>, id: u64) -> Result<String, String> {
    let rec = m
        .list_torrents()
        .into_iter()
        .find(|t| t.id == id)
        .ok_or("Torrent bulunamadı.")?;
    let uri = rec.magnet_uri();
    let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(uri.clone()));
    Ok(uri)
}

#[tauri::command]
pub fn torrent_parse_preview(path: PathBuf) -> Result<torrent::TorrentMeta, String> {
    let meta = std::fs::metadata(&path).map_err(err)?;
    if meta.len() > MAX_TORRENT_BYTES as u64 {
        return Err("Torrent dosyası 10 MB üst sınırını aşıyor.".into());
    }
    let bytes = std::fs::read(&path).map_err(err)?;
    torrent::parse_torrent(&bytes)
}

// RSS komutları (K04)

#[tauri::command]
pub fn torrent_rss_state(m: State<'_, Mgr>) -> RssState {
    m.rss_state()
}

#[tauri::command]
pub fn torrent_rss_save_feed(m: State<'_, Mgr>, feed: RssFeed) -> Result<RssState, String> {
    m.save_rss_feed(feed).map_err(err)
}

#[tauri::command]
pub fn torrent_rss_delete_feed(m: State<'_, Mgr>, id: String) -> Result<RssState, String> {
    m.delete_rss_feed(&id).map_err(err)
}

#[tauri::command]
pub fn torrent_rss_save_rule(m: State<'_, Mgr>, rule: RssRule) -> Result<RssState, String> {
    m.save_rss_rule(rule).map_err(err)
}

#[tauri::command]
pub fn torrent_rss_delete_rule(m: State<'_, Mgr>, id: String) -> Result<RssState, String> {
    m.delete_rss_rule(&id).map_err(err)
}

#[tauri::command]
pub async fn torrent_rss_poll(m: State<'_, Mgr>) -> Result<RssPollSummary, String> {
    m.poll_rss_feeds().await.map_err(err)
}

static TORRENT_STREAMER: std::sync::OnceLock<
    std::sync::Mutex<Option<akis_core::manager::torrent_stream::TorrentStreamServer>>,
> = std::sync::OnceLock::new();

/// §13 #31: Yalnızca localhost'ta dinleyen VLC / mpv HTTP Range akış sunucusunu başlatır ve
/// seçilen torrent dosyası için akış adresini döner (torrenti otomatik sıralı kipe alır).
#[tauri::command]
pub async fn torrent_stream_url(
    m: State<'_, Mgr>,
    torrent_id: u64,
    file_index: usize,
) -> Result<String, String> {
    let srv = streamer(&m).await?;
    let _ = m.set_torrent_sequential(torrent_id, true);
    Ok(srv.stream_url(torrent_id, file_index))
}

async fn streamer(
    m: &Mgr,
) -> Result<akis_core::manager::torrent_stream::TorrentStreamServer, String> {
    let lock = TORRENT_STREAMER.get_or_init(|| std::sync::Mutex::new(None));
    let existing = lock.lock().unwrap().clone();
    if let Some(s) = existing {
        return Ok(s);
    }
    let started = m.start_torrent_stream_server(0).await.map_err(err)?;
    *lock.lock().unwrap() = Some(started.clone());
    Ok(started)
}

/// "İzle": inmişse dosyayı, iniyorsa akışı bilgisayardaki oynatıcıda açar.
#[tauri::command]
pub async fn torrent_watch(
    app: tauri::AppHandle,
    m: State<'_, Mgr>,
    torrent_id: u64,
    file_index: usize,
) -> Result<(), String> {
    use akis_core::manager::torrent_stream::WatchTarget;
    let en = crate::lang::is_en(&app);
    match m
        .torrent_watch_target(torrent_id, file_index)
        .map_err(err)?
    {
        WatchTarget::File(p) => crate::open_path(&p, en),
        WatchTarget::NotSelected => Err(crate::lang::t(
            en,
            "Bu dosya indirilmiyor. İzlemek için önce yanındaki kutuyu işaretleyin.",
            "This file is not being downloaded. Tick the box next to it first.",
        )
        .into()),
        WatchTarget::Stream(name) => {
            let url = streamer(&m).await?.named_url(torrent_id, file_index, &name);
            tauri::async_runtime::spawn_blocking(move || crate::player::play(&url, &name, en))
                .await
                .map_err(err)?
        }
    }
}
