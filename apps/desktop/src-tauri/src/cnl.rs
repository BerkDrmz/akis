//! Click'n'Load masaüstü köprüsü (G09, port 9666).
//!
//! - Varsayılan kapalı; ayar `<data_dir>/cnl.json` (`0600`).
//! - İzinli siteden gelen bağlantılar denetlenmeden Bağlantı Toplayıcı'ya açılır (`akis://cnl-open`).
//! - Bilinmeyen siteden gelen gönderi kullanıcı onayına çıkar (`akis://cnl-request`):
//!   İzin ver / Engelle / Şimdilik değil.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use akis_core::manager::cnl::{
    CnlConfig, CnlDecision, CnlServerHandle, CnlSubmission, DEFAULT_PORT, normalize_site,
    start_server,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter as _, Manager as _, State};

const CONFIG_FILE: &str = "cnl.json";
const MAX_PENDING: usize = 20;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
pub struct CnlStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub error: Option<String>,
    pub allowed: Vec<String>,
    pub blocked: Vec<String>,
}

struct Inner {
    config: CnlConfig,
    server: Option<CnlServerHandle>,
    error: Option<String>,
    pending: Vec<CnlSubmission>,
}

#[derive(Clone)]
pub struct CnlState(Arc<Mutex<Inner>>);

fn config_file() -> Option<PathBuf> {
    let dir = akis_core::default_db_path()?.parent()?.to_path_buf();
    Some(dir.join(CONFIG_FILE))
}

fn load_config() -> CnlConfig {
    let mut cfg = config_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<CnlConfig>(&b).ok())
        .unwrap_or_default();
    cfg.normalize();
    cfg
}

fn save_config(cfg: &CnlConfig) -> Result<(), String> {
    let Some(f) = config_file() else {
        return Ok(());
    };
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = f.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    write_0600(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

fn write_0600(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

impl CnlState {
    fn status(&self) -> CnlStatus {
        let g = self.0.lock().unwrap();
        CnlStatus {
            enabled: g.config.enabled,
            running: g.server.is_some(),
            port: g.server.as_ref().map(|s| s.addr.port()).unwrap_or(DEFAULT_PORT),
            error: g.error.clone(),
            allowed: g.config.allowed.clone(),
            blocked: g.config.blocked.clone(),
        }
    }

    async fn apply_server(&self, app: AppHandle, enable: bool) {
        // Önce varsa eski sunucuyu kapat.
        {
            let mut g = self.0.lock().unwrap();
            if let Some(old) = g.server.take() {
                old.stop();
            }
            g.error = None;
        }
        if !enable {
            return;
        }
        let state = self.clone();
        let handle = app.clone();
        match start_server(DEFAULT_PORT, move |mut sub| {
            sub.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let mut g = state.0.lock().unwrap();
            if g.config.is_blocked(&sub.site) {
                return false;
            }
            if g.config.is_allowed(&sub.site) {
                drop(g);
                crate::shell::show_main(&handle);
                let _ = handle.emit("akis://cnl-open", &sub);
                return true;
            }
            if g.pending.len() >= MAX_PENDING {
                g.pending.remove(0);
            }
            g.pending.push(sub.clone());
            drop(g);
            crate::shell::show_main(&handle);
            let _ = handle.emit("akis://cnl-request", &sub);
            true
        })
        .await
        {
            Ok(srv) => {
                let mut g = self.0.lock().unwrap();
                g.server = Some(srv);
                g.error = None;
            }
            Err(e) => {
                let mut g = self.0.lock().unwrap();
                g.error = Some(format!("127.0.0.1:{DEFAULT_PORT} dinlenemedi: {e}"));
            }
        }
    }
}

/// Uygulama açılışında durumu yükler; yalnızca kullanıcı daha önce açtıysa 9666'yı dinler.
pub fn restore(app: &AppHandle) {
    let cfg = load_config();
    let enabled = cfg.enabled;
    let state = CnlState(Arc::new(Mutex::new(Inner {
        config: cfg,
        server: None,
        error: None,
        pending: Vec::new(),
    })));
    app.manage(state.clone());
    if enabled {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            state.apply_server(handle, true).await;
        });
    }
}

#[tauri::command]
pub fn cnl_status(st: State<'_, CnlState>) -> CnlStatus {
    st.status()
}

#[tauri::command]
pub async fn cnl_set_enabled(
    app: AppHandle,
    st: State<'_, CnlState>,
    enabled: bool,
) -> Result<CnlStatus, String> {
    {
        let mut g = st.0.lock().unwrap();
        g.config.enabled = enabled;
        save_config(&g.config)?;
    }
    st.apply_server(app, enabled).await;
    Ok(st.status())
}

#[tauri::command]
pub fn cnl_pending(st: State<'_, CnlState>) -> Vec<CnlSubmission> {
    st.0.lock().unwrap().pending.clone()
}

#[tauri::command]
pub fn cnl_decide(
    app: AppHandle,
    st: State<'_, CnlState>,
    id: u64,
    decision: CnlDecision,
) -> Result<Option<CnlSubmission>, String> {
    let mut g = st.0.lock().unwrap();
    let Some(pos) = g.pending.iter().position(|p| p.id == id) else {
        return Ok(None);
    };
    let sub = g.pending.remove(pos);
    let site = normalize_site(&sub.site);
    match decision {
        CnlDecision::Allow => {
            if !site.is_empty() && !g.config.allowed.contains(&site) {
                g.config.allowed.push(site.clone());
            }
            g.config.blocked.retain(|x| x != &site);
            g.config.normalize();
            save_config(&g.config)?;
            drop(g);
            let _ = app.emit("akis://cnl-open", &sub);
            Ok(Some(sub))
        }
        CnlDecision::Block => {
            if !site.is_empty() && !g.config.blocked.contains(&site) {
                g.config.blocked.push(site.clone());
            }
            g.config.allowed.retain(|x| x != &site);
            g.config.normalize();
            // Aynı siteden bekleyen başka gönderileri de temizle.
            g.pending.retain(|p| normalize_site(&p.site) != site);
            save_config(&g.config)?;
            Ok(None)
        }
        CnlDecision::NotNow => Ok(None),
    }
}

#[tauri::command]
pub fn cnl_remove_site(st: State<'_, CnlState>, site: String) -> Result<CnlStatus, String> {
    let norm = normalize_site(&site);
    let mut g = st.0.lock().unwrap();
    g.config.allowed.retain(|x| x != &norm);
    g.config.blocked.retain(|x| x != &norm);
    save_config(&g.config)?;
    drop(g);
    Ok(st.status())
}
