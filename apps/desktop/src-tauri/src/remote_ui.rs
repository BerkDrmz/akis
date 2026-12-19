//! Uzaktan kontrol ve Cihaza Gönder masaüstü köprüsü (N01, N03).

use std::sync::Mutex;

use akis_core::manager::remote::{
    DiscoveryState, PairedDeviceView, PairingCodeInfo, RemoteConfig, RemotePeer,
    RemoteServerHandle, SendOutcome,
};
use serde::Serialize;
use tauri::{AppHandle, Manager as _, State};

use crate::{Mgr, err};

#[derive(Default)]
pub struct RemoteRuntime(Mutex<Option<RemoteServerHandle>>);

#[derive(Debug, Clone, Serialize)]
pub struct RemoteStatus {
    pub config: RemoteConfig,
    pub running: bool,
    pub listen_addr: Option<String>,
    pub fingerprint: String,
    pub devices: Vec<PairedDeviceView>,
    pub peers: Vec<RemotePeer>,
    pub discovery: Option<DiscoveryState>,
}

fn build_status(m: &Mgr, rt: &RemoteRuntime) -> RemoteStatus {
    let g = rt.0.lock().unwrap();
    let running = g.is_some();
    let listen_addr = g.as_ref().map(|h| h.addr.to_string());
    let discovery = g.as_ref().map(|h| h.discovery_state());
    RemoteStatus {
        config: m.remote_config(),
        running,
        listen_addr,
        fingerprint: m.remote_fingerprint(),
        devices: m.list_paired_devices(),
        peers: m.list_remote_peers(),
        discovery,
    }
}

/// Açılışta yalnızca kullanıcı daha önce açmışsa uzaktan kontrol sunucusunu başlatır (N01: varsayılan kapalı).
pub fn restore(app: &AppHandle, m: Mgr) {
    let rt = RemoteRuntime::default();
    app.manage(rt);
    let cfg = m.remote_config();
    if cfg.enabled {
        let app_h = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Ok(handle) = m.start_remote_server(&cfg.listen_addr, cfg.port).await
                && let Some(rt) = app_h.try_state::<RemoteRuntime>()
            {
                *rt.0.lock().unwrap() = Some(handle);
            }
        });
    }
}

#[tauri::command]
pub async fn remote_status(
    m: State<'_, Mgr>,
    rt: State<'_, RemoteRuntime>,
) -> Result<RemoteStatus, String> {
    // async: parmak izi için sunucu anahtarı anahtar zincirinden okunur (yoksa üretilip yazılır);
    // macOS erişim sorusu beklerken eşzamanlı komut bütün pencereyi dondururdu.
    Ok(build_status(&m, &rt))
}

/// Uzaktan kontrol kullanılıyor mu (Sadeleştirme Aşama 5). Yalnızca ayarları okur; anahtar
/// zincirine dokunmaz, sertifika üretmez.
#[tauri::command]
pub fn remote_in_use(m: State<'_, Mgr>) -> bool {
    m.remote_config().enabled
        || !m.list_paired_devices().is_empty()
        || !m.list_remote_peers().is_empty()
}

#[tauri::command]
pub async fn remote_set_config(
    m: State<'_, Mgr>,
    rt: State<'_, RemoteRuntime>,
    config: RemoteConfig,
) -> Result<RemoteStatus, String> {
    let saved = m.set_remote_config(config).map_err(err)?;
    if let Some(old) = rt.0.lock().unwrap().take() {
        old.stop();
    }
    if saved.enabled {
        let handle = m
            .inner()
            .start_remote_server(&saved.listen_addr, saved.port)
            .await
            .map_err(err)?;
        *rt.0.lock().unwrap() = Some(handle);
    }
    Ok(build_status(&m, &rt))
}

#[tauri::command]
pub fn remote_generate_code(
    rt: State<'_, RemoteRuntime>,
    host_hint: Option<String>,
) -> Result<PairingCodeInfo, String> {
    let g = rt.0.lock().unwrap();
    let Some(handle) = g.as_ref() else {
        return Err("Uzaktan kontrol sunucusu kapalı; önce etkinleştirin.".into());
    };
    Ok(handle.generate_pairing_code(host_hint.as_deref()))
}

#[tauri::command]
pub fn remote_set_send_window(
    rt: State<'_, RemoteRuntime>,
    open: bool,
) -> Option<DiscoveryState> {
    rt.0.lock()
        .unwrap()
        .as_ref()
        .map(|h| h.set_send_window_open(open))
}

#[tauri::command]
pub fn remote_unpair_device(
    m: State<'_, Mgr>,
    rt: State<'_, RemoteRuntime>,
    device_id: String,
) -> Result<RemoteStatus, String> {
    m.unpair_device(&device_id).map_err(err)?;
    Ok(build_status(&m, &rt))
}

#[tauri::command]
pub async fn remote_pair_peer(
    m: State<'_, Mgr>,
    rt: State<'_, RemoteRuntime>,
    base_url: String,
    code: String,
    fingerprint: Option<String>,
) -> Result<RemoteStatus, String> {
    m.pair_with_remote(&base_url, &code, None, fingerprint.as_deref())
        .await
        .map_err(err)?;
    Ok(build_status(&m, &rt))
}

// async: anahtar zincirine yazar/okur; macOS erişim sorusu beklerken ana iş parçacığını (pencereyi) dondurmasın.
#[tauri::command]
pub async fn remote_remove_peer(
    m: State<'_, Mgr>,
    rt: State<'_, RemoteRuntime>,
    peer_id: String,
) -> Result<RemoteStatus, String> {
    m.remove_remote_peer(&peer_id).map_err(err)?;
    Ok(build_status(&m, &rt))
}

#[tauri::command]
pub async fn remote_send_to_peer(
    m: State<'_, Mgr>,
    peer_id: String,
    target: String,
) -> Result<SendOutcome, String> {
    m.send_to_peer(&peer_id, &target).await.map_err(err)
}
