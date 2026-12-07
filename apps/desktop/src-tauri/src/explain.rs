//! Hata açıklayıcı ve ağ teşhisi köprüsü (§13 madde 10). Metinler çekirdekten gelir; arayüz
//! yalnızca kodu açıklamaya eşler ve düzeltme düğmelerini kendi pencerelerine bağlar.

use akis_core::explain::{self, Code, Explanation};
use akis_core::manager::Step;
use tauri::State;
use tauri::ipc::Channel;

use crate::Mgr;

/// Bütün kodların açıklamaları (arayüz açılışta bir kez alır).
#[tauri::command]
pub(crate) fn explanations() -> Vec<Explanation> {
    Code::ALL.into_iter().map(explain::explain).collect()
}

/// "Neden indiremiyorum?": her adım geldikçe kanala yazılır.
#[tauri::command]
pub(crate) async fn diagnose(
    m: State<'_, Mgr>,
    url: String,
    on_step: Channel<Step>,
) -> Result<(), String> {
    let m = m.inner().clone();
    m.diagnose(&url, &mut |s: Step| {
        let _ = on_step.send(s);
    })
    .await;
    Ok(())
}

/// Sistemin tarih ve saat ayarları.
#[tauri::command]
pub(crate) fn open_clock_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.Date-Time-Settings.extension")
        .status();
    #[cfg(windows)]
    let r = std::process::Command::new("explorer")
        .arg("ms-settings:dateandtime")
        .status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("gnome-control-center")
        .arg("datetime")
        .status();
    r.map(|_| ()).map_err(|_| {
        "Saat ayarları açılamadı; sistem ayarlarından tarih ve saati denetleyin.".into()
    })
}
