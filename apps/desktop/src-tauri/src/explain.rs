//! Hata açıklayıcı ve ağ teşhisi köprüsü (§13 madde 10). Metinler çekirdekten gelir; arayüz
//! yalnızca kodu açıklamaya eşler ve düzeltme düğmelerini kendi pencerelerine bağlar.

use akis_core::explain::{self, Code, Explanation};
use akis_core::manager::Step;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::{Mgr, lang};

/// Bütün kodların açıklamaları (arayüz açılışta bir kez alır).
#[tauri::command]
pub(crate) fn explanations(app: AppHandle) -> Vec<Explanation> {
    let en = lang::is_en(&app);
    Code::ALL
        .into_iter()
        .map(|c| explain::explain_in(c, en))
        .collect()
}

/// "Neden indiremiyorum?": her adım geldikçe kanala yazılır.
#[tauri::command]
pub(crate) async fn diagnose(
    app: AppHandle,
    m: State<'_, Mgr>,
    url: String,
    on_step: Channel<Step>,
) -> Result<(), String> {
    let en = lang::is_en(&app);
    let m = m.inner().clone();
    m.diagnose_in(&url, en, &mut |s: Step| {
        let _ = on_step.send(s);
    })
    .await;
    Ok(())
}

/// Sistemin tarih ve saat ayarları.
#[tauri::command]
pub(crate) fn open_clock_settings(app: AppHandle) -> Result<(), String> {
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
    let en = lang::is_en(&app);
    r.map(|_| ()).map_err(|_| {
        lang::t(
            en,
            "Saat ayarları açılamadı; sistem ayarlarından tarih ve saati denetleyin.",
            "Could not open Date & Time settings; check your date and time in system settings.",
        )
        .into()
    })
}
