//! Masaüstü otomasyon sunucuları köprüsü (M03 Yerel API + M04 aria2 JSON-RPC + M05 MCP).
//!
//! - İki sunucu da varsayılan kapalıdır; yalnızca kullanıcı açıkça etkinleştirince başlar.
//! - Jeton ve gizli anahtarlar yalnızca `SecretStore`'da (Anahtar Zinciri / şifreli kasa) tutulur.

use std::sync::{Arc, Mutex};

use akis_core::manager::api::{
    ApiServerHandle, AutomationApiConfig, OPENAPI_31_JSON, SCHEMA_JSON, ScopedTokenRecord,
    TokenScope,
};
use akis_core::manager::aria2::{Aria2Config, Aria2ServerHandle};
use serde::Serialize;
use tauri::{AppHandle, Manager as _, State};

use crate::{Mgr, err};

#[derive(Debug, Clone, Serialize)]
pub struct AutomationStatus {
    pub api: AutomationApiConfig,
    pub api_running: bool,
    pub api_error: Option<String>,
    pub api_token: String,
    pub aria2: Aria2Config,
    pub aria2_running: bool,
    pub aria2_error: Option<String>,
    pub aria2_secret: String,
    pub cli_path: String,
}

#[derive(Default)]
struct Inner {
    api_srv: Option<ApiServerHandle>,
    api_err: Option<String>,
    aria2_srv: Option<Aria2ServerHandle>,
    aria2_err: Option<String>,
}

#[derive(Clone, Default)]
pub struct AutomationState(Arc<Mutex<Inner>>);

fn cli_binary_hint() -> String {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bin = dir.join(if cfg!(target_os = "windows") { "akis.exe" } else { "akis" });
        if bin.is_file() {
            return bin.to_string_lossy().into_owned();
        }
    }
    "akis".into()
}

impl AutomationState {
    fn snapshot(&self, m: &Mgr) -> AutomationStatus {
        let g = self.0.lock().unwrap();
        AutomationStatus {
            api: m.automation_api_config(),
            api_running: g.api_srv.is_some(),
            api_error: g.api_err.clone(),
            api_token: m.ensure_automation_api_token().unwrap_or_default(),
            aria2: m.aria2_config(),
            aria2_running: g.aria2_srv.is_some(),
            aria2_error: g.aria2_err.clone(),
            aria2_secret: m.ensure_aria2_secret().unwrap_or_default(),
            cli_path: cli_binary_hint(),
        }
    }

    async fn apply_api(&self, m: &Mgr, cfg: AutomationApiConfig) {
        {
            let mut g = self.0.lock().unwrap();
            if let Some(old) = g.api_srv.take() {
                old.stop();
            }
            g.api_err = None;
        }
        if !cfg.enabled {
            return;
        }
        let Ok(tok) = m.ensure_automation_api_token() else {
            self.0.lock().unwrap().api_err = Some("API jetonu oluşturulamadı.".into());
            return;
        };
        match m.start_automation_api(cfg.port, tok).await {
            Ok(h) => {
                let mut g = self.0.lock().unwrap();
                g.api_srv = Some(h);
                g.api_err = None;
            }
            Err(e) => {
                self.0.lock().unwrap().api_err =
                    Some(format!("127.0.0.1:{} dinlenemedi: {e}", cfg.port));
            }
        }
    }

    async fn apply_aria2(&self, m: &Mgr, cfg: Aria2Config) {
        {
            let mut g = self.0.lock().unwrap();
            if let Some(old) = g.aria2_srv.take() {
                old.stop();
            }
            g.aria2_err = None;
        }
        if !cfg.enabled {
            return;
        }
        let Ok(sec) = m.ensure_aria2_secret() else {
            self.0.lock().unwrap().aria2_err = Some("aria2 gizli anahtarı oluşturulamadı.".into());
            return;
        };
        match m.start_aria2_rpc(cfg.port, cfg.allow_lan, sec).await {
            Ok(h) => {
                let mut g = self.0.lock().unwrap();
                g.aria2_srv = Some(h);
                g.aria2_err = None;
            }
            Err(e) => {
                self.0.lock().unwrap().aria2_err =
                    Some(format!("aria2 port {} dinlenemedi: {e}", cfg.port));
            }
        }
    }
}

pub fn restore(app: &AppHandle, m: Mgr) {
    let st = AutomationState::default();
    app.manage(st.clone());
    let api_cfg = m.automation_api_config();
    let aria2_cfg = m.aria2_config();
    if api_cfg.enabled || aria2_cfg.enabled {
        tauri::async_runtime::spawn(async move {
            if api_cfg.enabled {
                st.apply_api(&m, api_cfg).await;
            }
            if aria2_cfg.enabled {
                st.apply_aria2(&m, aria2_cfg).await;
            }
        });
    }
}

// async: jeton ve aria2 sırrı anahtar zincirinden okunur (yoksa yazılır). macOS erişim sorusu
// cevap beklerken eşzamanlı komut ana iş parçacığını, yani bütün pencereyi dondururdu.
#[tauri::command]
pub async fn automation_status(
    m: State<'_, Mgr>,
    st: State<'_, AutomationState>,
) -> Result<AutomationStatus, String> {
    Ok(st.snapshot(&m))
}

/// API ya da aria2 arayüzü açık mı (Sadeleştirme Aşama 5, "kullanılan gelişmiş özellik").
/// Yalnızca ayarları okur; açılışta anahtar zincirine dokunmaz, jeton üretmez.
#[tauri::command]
pub fn automation_in_use(m: State<'_, Mgr>) -> bool {
    m.automation_api_config().enabled || m.aria2_config().enabled
}

#[tauri::command]
pub async fn automation_set_api(
    m: State<'_, Mgr>,
    st: State<'_, AutomationState>,
    config: AutomationApiConfig,
) -> Result<AutomationStatus, String> {
    let saved = m.set_automation_api_config(config).map_err(err)?;
    st.apply_api(&m, saved).await;
    Ok(st.snapshot(&m))
}

#[tauri::command]
pub async fn automation_rotate_api_token(
    m: State<'_, Mgr>,
    st: State<'_, AutomationState>,
) -> Result<AutomationStatus, String> {
    m.rotate_automation_api_token().map_err(err)?;
    let cfg = m.automation_api_config();
    if cfg.enabled {
        st.apply_api(&m, cfg).await;
    }
    Ok(st.snapshot(&m))
}

#[tauri::command]
pub async fn automation_set_aria2(
    m: State<'_, Mgr>,
    st: State<'_, AutomationState>,
    config: Aria2Config,
) -> Result<AutomationStatus, String> {
    let saved = m.set_aria2_config(config).map_err(err)?;
    st.apply_aria2(&m, saved).await;
    Ok(st.snapshot(&m))
}

#[tauri::command]
pub async fn automation_rotate_aria2_secret(
    m: State<'_, Mgr>,
    st: State<'_, AutomationState>,
) -> Result<AutomationStatus, String> {
    m.rotate_aria2_secret().map_err(err)?;
    let cfg = m.aria2_config();
    if cfg.enabled {
        st.apply_aria2(&m, cfg).await;
    }
    Ok(st.snapshot(&m))
}

#[tauri::command]
pub fn automation_schema_json() -> String {
    SCHEMA_JSON.to_string()
}

#[tauri::command]
pub fn automation_openapi_json() -> String {
    OPENAPI_31_JSON.to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct IssuedScopedToken {
    pub record: ScopedTokenRecord,
    pub raw_token: String,
}

#[tauri::command]
pub fn automation_list_scoped_tokens(m: State<'_, Mgr>) -> Vec<ScopedTokenRecord> {
    m.list_scoped_api_tokens()
}

#[tauri::command]
pub fn automation_issue_scoped_token(
    m: State<'_, Mgr>,
    name: String,
    scope: TokenScope,
) -> Result<IssuedScopedToken, String> {
    let (record, raw_token) = m.issue_scoped_api_token(&name, scope).map_err(err)?;
    Ok(IssuedScopedToken { record, raw_token })
}

#[tauri::command]
pub fn automation_revoke_scoped_token(m: State<'_, Mgr>, id: String) -> Result<bool, String> {
    m.revoke_scoped_api_token(&id).map_err(err)
}
