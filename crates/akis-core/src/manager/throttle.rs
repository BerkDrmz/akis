//! Hız sınırlayıcı (C11: genel, indirme başına, kuyruk başına, "yalnızca bu indirme", saat
//! pencereleri) ve dönen zaman pencereli veri kotası (C12: "her N saatte en fazla X").

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{DownloadId, Manager, ManagerError, QueueId, now_ms};

const THROTTLE_CONFIG_KEY: &str = "throttle_config";
const QUOTA_LEDGER_KEY: &str = "quota_ledger";
const MAX_LEDGER_ENTRIES: usize = 512;

/// Saat aralığına göre hız sınırı penceresi (C11, gece/gündüz).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThrottleWindow {
    pub name: String,
    pub start_hour: u8,
    pub end_hour: u8,
    /// Bayt/saniye (0 = sınırsız).
    pub limit_bps: u64,
}

impl ThrottleWindow {
    pub fn matches_hour(&self, hour: u8) -> bool {
        let h = hour % 24;
        let s = self.start_hour % 24;
        let e = self.end_hour % 24;
        if s == e {
            true
        } else if s < e {
            h >= s && h < e
        } else {
            // Gece yarısını aşan aralık (ör. 23..7)
            h >= s || h < e
        }
    }
}

/// C12: "Her N saatte en fazla X bayt" indirme miktarı kotası.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaConfig {
    pub enabled: bool,
    pub window_hours: u32,
    pub max_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThrottleConfig {
    pub enabled: bool,
    /// Genel hız sınırı (bayt/sn; 0 = sınırsız). HTTP ve BitTorrent birlikte paylaşır.
    pub global_bps: u64,
    /// İndirme başına hatırlanan sınırlar (bayt/sn).
    pub per_download_bps: HashMap<DownloadId, u64>,
    /// Kuyruk başına hız sınırları (bayt/sn).
    pub per_queue_bps: HashMap<QueueId, u64>,
    /// "Yalnızca bu indirme" odağı: diğer etkin indirmeler düşük arka plan hızına (64 KiB/s) kısılır.
    pub only_this_download: Option<DownloadId>,
    /// Saat aralıklarına göre hız profilleri.
    pub windows: Vec<ThrottleWindow>,
    /// C12 veri kotası.
    pub quota: Option<QuotaConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct QuotaSample {
    at_ms: i64,
    bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaStatus {
    pub enabled: bool,
    pub window_hours: u32,
    pub max_bytes: u64,
    pub used_bytes: u64,
    pub remaining_bytes: u64,
    pub exceeded: bool,
}

/// Token-bucket tabanlı thread-safe hız sınırlayıcı (C11).
pub struct TokenBucket {
    state: Mutex<BucketState>,
}

impl std::fmt::Debug for TokenBucket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenBucket")
            .field("rate_bps", &self.rate_bps())
            .finish()
    }
}

/// Yerel saat (0–23), saat penceresi hız profilleri için.
pub fn current_local_hour() -> u8 {
    jiff::ZonedDateTime::now().hour().clamp(0, 23) as u8
}

struct BucketState {
    rate_bps: u64,
    tokens: f64,
    last_refill: Instant,
}

impl TokenBucket {
    pub fn new(rate_bps: u64) -> Self {
        let cap = burst_capacity(rate_bps);
        Self {
            state: Mutex::new(BucketState {
                rate_bps,
                tokens: cap,
                last_refill: Instant::now(),
            }),
        }
    }

    pub fn set_rate_bps(&self, rate_bps: u64) {
        let mut g = self.state.lock().unwrap();
        g.rate_bps = rate_bps;
        let cap = burst_capacity(rate_bps);
        if g.tokens > cap {
            g.tokens = cap;
        }
        g.last_refill = Instant::now();
    }

    pub fn rate_bps(&self) -> u64 {
        self.state.lock().unwrap().rate_bps
    }

    /// `bytes` bayt aktarım için gereken bekleme süresini hesaplar ve jeton tüketir.
    pub fn reserve(&self, bytes: usize) -> Duration {
        let mut g = self.state.lock().unwrap();
        if g.rate_bps == 0 || bytes == 0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(g.last_refill).as_secs_f64();
        let cap = burst_capacity(g.rate_bps);
        g.tokens = (g.tokens + elapsed * g.rate_bps as f64).min(cap);
        g.last_refill = now;

        let need = bytes as f64;
        g.tokens -= need;
        if g.tokens >= 0.0 {
            Duration::ZERO
        } else {
            let deficit = -g.tokens;
            Duration::from_secs_f64(deficit / g.rate_bps as f64)
        }
    }

    /// Eşzamansız indirme akışında `bytes` bayt için gereken süre kadar uyur.
    pub async fn pace(&self, bytes: usize) {
        let wait = self.reserve(bytes);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

fn burst_capacity(rate_bps: u64) -> f64 {
    if rate_bps == 0 {
        return 0.0;
    }
    // En fazla 0,25 sn patlama (ve en az 16 KiB) — pürüzsüz hız sınırı.
    ((rate_bps as f64) * 0.25).max(16.0 * 1024.0)
}

const FOCUS_BACKGROUND_BPS: u64 = 64 * 1024;

/// Verilen indirme, kuyruk ve saat için geçerli en sıkı sıfırdan büyük hız sınırını hesaplar.
pub fn effective_limit_bps(
    cfg: &ThrottleConfig,
    download_id: DownloadId,
    queue_id: Option<QueueId>,
    hour: u8,
) -> u64 {
    let mut caps: Vec<u64> = Vec::new();
    if let Some(&d) = cfg.per_download_bps.get(&download_id)
        && d > 0
    {
        caps.push(d);
    }
    if cfg.enabled {
        if cfg.global_bps > 0 {
            caps.push(cfg.global_bps);
        }
        if let Some(qid) = queue_id
            && let Some(&q) = cfg.per_queue_bps.get(&qid)
            && q > 0
        {
            caps.push(q);
        }
        for w in &cfg.windows {
            if w.limit_bps > 0 && w.matches_hour(hour) {
                caps.push(w.limit_bps);
            }
        }
        if let Some(focus_id) = cfg.only_this_download
            && focus_id != download_id
        {
            caps.push(FOCUS_BACKGROUND_BPS);
        }
    }
    caps.into_iter().min().unwrap_or(0)
}

impl Manager {
    pub fn throttle_config(&self) -> ThrottleConfig {
        self.store
            .setting::<ThrottleConfig>(THROTTLE_CONFIG_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_throttle_config(
        &self,
        cfg: ThrottleConfig,
    ) -> Result<ThrottleConfig, ManagerError> {
        self.store.set_setting(THROTTLE_CONFIG_KEY, &cfg)?;
        let hour = current_local_hour();
        for (&id, (qid, bucket)) in self.limiters.lock().unwrap().iter() {
            bucket.set_rate_bps(effective_limit_bps(&cfg, id, *qid, hour));
        }
        Ok(cfg)
    }

    /// İndirme başına hatırlanan hız sınırını ayarlar (0 = kaldır).
    pub fn set_download_speed_limit(
        &self,
        id: DownloadId,
        bps: u64,
    ) -> Result<ThrottleConfig, ManagerError> {
        let mut cfg = self.throttle_config();
        if bps == 0 {
            cfg.per_download_bps.remove(&id);
        } else {
            cfg.per_download_bps.insert(id, bps);
        }
        self.set_throttle_config(cfg)
    }

    /// C12: Dönen zaman penceresine aktarılan baytları kaydeder.
    pub fn record_quota_bytes(&self, bytes: u64) -> Result<QuotaStatus, ManagerError> {
        self.record_quota_bytes_at(bytes, now_ms())
    }

    pub fn record_quota_bytes_at(
        &self,
        bytes: u64,
        at_ms: i64,
    ) -> Result<QuotaStatus, ManagerError> {
        let mut ledger = self
            .store
            .setting::<Vec<QuotaSample>>(QUOTA_LEDGER_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        if bytes > 0 {
            ledger.push(QuotaSample { at_ms, bytes });
        }
        // En eski pencere dışındaki girdileri buda (en az 168 saatlik geçmiş saklanır).
        let max_keep_ms = 168i64 * 3600 * 1000;
        ledger.retain(|s| at_ms.saturating_sub(s.at_ms) <= max_keep_ms);
        if ledger.len() > MAX_LEDGER_ENTRIES {
            let drain = ledger.len() - MAX_LEDGER_ENTRIES;
            ledger.drain(0..drain);
        }
        self.store.set_setting(QUOTA_LEDGER_KEY, &ledger)?;
        Ok(self.quota_status_at(at_ms))
    }

    /// C12: Mevcut dönen saat penceresinde kullanılan ve kalan kotayı döner.
    pub fn quota_status(&self) -> QuotaStatus {
        self.quota_status_at(now_ms())
    }

    pub fn quota_status_at(&self, at_ms: i64) -> QuotaStatus {
        let cfg = self.throttle_config();
        let Some(q) = cfg.quota else {
            return QuotaStatus {
                enabled: false,
                window_hours: 24,
                max_bytes: 0,
                used_bytes: 0,
                remaining_bytes: 0,
                exceeded: false,
            };
        };
        let win_ms = i64::from(q.window_hours.max(1)) * 3600 * 1000;
        let ledger = self
            .store
            .setting::<Vec<QuotaSample>>(QUOTA_LEDGER_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        let used: u64 = ledger
            .iter()
            .filter(|s| at_ms.saturating_sub(s.at_ms) <= win_ms && s.at_ms <= at_ms)
            .map(|s| s.bytes)
            .sum();
        let remaining = q.max_bytes.saturating_sub(used);
        QuotaStatus {
            enabled: q.enabled,
            window_hours: q.window_hours,
            max_bytes: q.max_bytes,
            used_bytes: used,
            remaining_bytes: remaining,
            exceeded: q.enabled && q.max_bytes > 0 && used >= q.max_bytes,
        }
    }
}
