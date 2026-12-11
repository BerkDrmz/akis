//! Ölçülü bağlantı (hotspot / düşük veri modu) farkındalığı ve politika motoru (§13 #15).

use std::process::Command;

use serde::{Deserialize, Serialize};

use super::{Manager, ManagerError};

const METERED_CONFIG_KEY: &str = "metered_config";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum MeteredPolicy {
    /// Ölçülü bağlantıda her şeye izin ver.
    AllowAll,
    /// Ölçülü bağlantıda yeni ve etkin indirmeleri duraklat.
    PauseAll,
    /// Yalnızca belirtilen MB altındaki küçük dosyalara izin ver.
    SmallFilesOnly { max_mb: u64 },
}

impl Default for MeteredPolicy {
    fn default() -> Self {
        Self::SmallFilesOnly { max_mb: 50 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeteredConfig {
    pub policy: MeteredPolicy,
    /// Ölçülü bağlantıda yardımcı araç güncellemelerini atla (#2486).
    pub skip_helper_updates: bool,
    /// Test veya kullanıcı zorlaması için isteğe bağlı elle geçersiz kılma.
    pub manual_override: Option<bool>,
}

impl Default for MeteredConfig {
    fn default() -> Self {
        Self {
            policy: MeteredPolicy::default(),
            skip_helper_updates: true,
            manual_override: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeteredStatus {
    pub is_metered: bool,
    pub source: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeteredDecision {
    Allow,
    PauseDueToMetered,
    BlockTooLargeForMetered,
}

/// İşletim sisteminden ölçülü bağlantı / hotspot / düşük veri modu durumunu sorgular (§13 #15).
pub fn detect_metered_connection(cfg: &MeteredConfig) -> MeteredStatus {
    if let Some(forced) = cfg.manual_override {
        return MeteredStatus {
            is_metered: forced,
            source: "manual".into(),
            reason: if forced {
                "Kullanıcı ölçülü bağlantı kipini elle açtı.".into()
            } else {
                "Kullanıcı ölçülü bağlantı kipini elle kapattı.".into()
            },
        };
    }

    #[cfg(target_os = "macos")]
    {
        // macOS: scutil / networksetup ile kişisel erişim noktası (iPhone USB/Wi-Fi hotspot) kontrolü.
        if let Ok(out) = Command::new("/usr/sbin/scutil")
            .args(["--nwi"])
            .output()
            && out.status.success()
        {
            let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            if txt.contains("iphone") || txt.contains("pdp_ip") || txt.contains("expensive") {
                return MeteredStatus {
                    is_metered: true,
                    source: "macos_nw".into(),
                    reason: "Hücresel veya kişisel erişim noktası algılandı.".into(),
                };
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("/usr/bin/nmcli")
            .args(["-t", "-f", "GENERAL.METERED", "dev", "show"])
            .output()
            && out.status.success()
        {
            let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            if txt.contains(":yes") {
                return MeteredStatus {
                    is_metered: true,
                    source: "linux_nm".into(),
                    reason: "NetworkManager bağlantıyı ölçülü olarak bildirdi.".into(),
                };
            }
        }
    }

    MeteredStatus {
        is_metered: false,
        source: "system".into(),
        reason: "Ölçülü bağlantı algılanmadı.".into(),
    }
}

/// Ölçülü bağlantı politikasını belirli bir dosya boyutuna uygular.
pub fn evaluate_metered_download(
    status: &MeteredStatus,
    cfg: &MeteredConfig,
    file_size_bytes: Option<u64>,
) -> MeteredDecision {
    if !status.is_metered {
        return MeteredDecision::Allow;
    }
    match cfg.policy {
        MeteredPolicy::AllowAll => MeteredDecision::Allow,
        MeteredPolicy::PauseAll => MeteredDecision::PauseDueToMetered,
        MeteredPolicy::SmallFilesOnly { max_mb } => {
            let cap = max_mb.saturating_mul(1024 * 1024);
            match file_size_bytes {
                Some(sz) if sz <= cap => MeteredDecision::Allow,
                _ => MeteredDecision::BlockTooLargeForMetered,
            }
        }
    }
}

/// Ölçülü bağlantıda yardımcı araç güncellemeleri atlanmalı mı (#2486)?
pub fn should_skip_helper_update(status: &MeteredStatus, cfg: &MeteredConfig) -> bool {
    status.is_metered && cfg.skip_helper_updates
}

impl Manager {
    pub fn metered_config(&self) -> MeteredConfig {
        self.store
            .setting::<MeteredConfig>(METERED_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_metered_config(&self, cfg: MeteredConfig) -> Result<MeteredConfig, ManagerError> {
        self.store.set_setting(METERED_CONFIG_KEY, &cfg)?;
        Ok(cfg)
    }

    pub fn metered_status(&self) -> MeteredStatus {
        detect_metered_connection(&self.metered_config())
    }
}
