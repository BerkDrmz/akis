//! Hız sınırlayıcı (C11: genel, indirme başına, kuyruk başına, "yalnızca bu indirme", saat
//! pencereleri) ve dönen zaman pencereli veri kotası (C12: "her N saatte en fazla X").

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{DownloadId, Manager, ManagerError, QueueId, Status, now_ms};

const THROTTLE_CONFIG_KEY: &str = "throttle_config";
pub(crate) const QUOTA_LEDGER_KEY: &str = "quota_ledger";
const MAX_LEDGER_ENTRIES: usize = 512;
/// Kota dolu beklerken pencerenin kayıp kaymadığına bakma aralığı.
const QUOTA_POLL: Duration = Duration::from_secs(1);
/// Kota dolunca duraklatılıp bekleyen indirmenin durum metni bununla başlar (arayüz tanır).
pub const QUOTA_WAIT_PREFIX: &str = "Veri kotası doldu";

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

/// C12: "Her N saatte en fazla X bayt" indirme miktarı kotası. Arayüz ve komut satırındaki
/// "MB" ondalıktır (1 MB = 1 000 000 bayt), uygulamadaki diğer boyutlarla aynı.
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
    /// Kota doluysa pencere kayıp yeniden yer açılacağı an (Unix ms).
    #[serde(default)]
    pub resume_at_ms: Option<i64>,
}

/// C12: süren indirmelerin ortak kota sayacı. Her aktarılan parça burada sayılır; pencerede
/// yer kalmayınca o indirmenin duraklatma bayrağı kaldırılır.
#[derive(Debug)]
pub struct QuotaMeter {
    /// Deftere henüz yazılmamış baytlar (bütün indirmeler).
    pending: AtomicU64,
    /// Son yazımda pencerede kalan bayt; kota kapalıysa `u64::MAX`.
    left: AtomicU64,
    /// Deftere aynı anda tek yazım.
    flush: Mutex<()>,
}

impl Default for QuotaMeter {
    fn default() -> Self {
        Self {
            pending: AtomicU64::new(0),
            left: AtomicU64::new(u64::MAX),
            flush: Mutex::new(()),
        }
    }
}

/// Bir indirmenin kota bağı: ortak sayaç, o indirmenin duraklatma bayrağı.
#[derive(Debug)]
struct QuotaHook {
    meter: Arc<QuotaMeter>,
    cancel: Arc<AtomicBool>,
    hit: AtomicBool,
    counted: AtomicU64,
}

/// Token-bucket tabanlı thread-safe hız sınırlayıcı (C11).
pub struct TokenBucket {
    state: Mutex<BucketState>,
    quota: Option<QuotaHook>,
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

impl ThrottleConfig {
    /// Saat profili yoksa ilk indirmeyi zaman dilimi yüklemesiyle bekletme.
    pub(super) fn window_hour(&self) -> u8 {
        if self.enabled && !self.windows.is_empty() {
            current_local_hour()
        } else {
            0
        }
    }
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
            quota: None,
        }
    }

    /// Kotaya bağlı sınırlayıcı (C12): kota dolunca `cancel` kalkar, indirme duraklar.
    pub fn with_quota(rate_bps: u64, meter: Arc<QuotaMeter>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            quota: Some(QuotaHook {
                meter,
                cancel,
                hit: AtomicBool::new(false),
                counted: AtomicU64::new(0),
            }),
            ..Self::new(rate_bps)
        }
    }

    /// Bu indirme kota dolduğu için mi durduruldu?
    pub fn quota_hit(&self) -> bool {
        self.quota
            .as_ref()
            .is_some_and(|q| q.hit.load(Ordering::SeqCst))
    }

    /// Aynı baytın iki kez gelebileceği ek bir isteğe yalnızca sınırsız
    /// aktarımda izin ver. Kota veya hız sınırı sonradan da açılabilir.
    pub(crate) fn unlimited(&self) -> bool {
        self.rate_bps() == 0
            && self.quota.as_ref().is_none_or(|q| {
                q.meter.left.load(Ordering::SeqCst) == u64::MAX && !q.hit.load(Ordering::SeqCst)
            })
    }

    /// Bu sınırlayıcıdan geçip kotaya sayılan bayt.
    pub fn quota_counted(&self) -> u64 {
        self.quota
            .as_ref()
            .map_or(0, |q| q.counted.load(Ordering::SeqCst))
    }

    /// Aktarılan baytı kotaya sayar; pencere aşıldıysa indirmeyi durdurur (`true`).
    fn count_quota(&self, bytes: usize) -> bool {
        let Some(q) = &self.quota else { return false };
        let n = bytes as u64;
        q.counted.fetch_add(n, Ordering::SeqCst);
        let pending = q.meter.pending.fetch_add(n, Ordering::SeqCst) + n;
        if pending > q.meter.left.load(Ordering::SeqCst) {
            q.hit.store(true, Ordering::SeqCst);
            q.cancel.store(true, Ordering::SeqCst);
            return true;
        }
        false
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
        if bytes > 0 && self.count_quota(bytes) {
            // Kısa bekleme: indirme döngüsü duraklatma bayrağını hemen görür.
            return Duration::from_millis(1);
        }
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

    pub fn set_throttle_config(&self, cfg: ThrottleConfig) -> Result<ThrottleConfig, ManagerError> {
        self.store.set_setting(THROTTLE_CONFIG_KEY, &cfg)?;
        self.flush_quota();
        let hour = cfg.window_hour();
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
        let ledger = self.updated_ledger(bytes, at_ms);
        self.store.set_setting(QUOTA_LEDGER_KEY, &ledger)?;
        Ok(self.quota_status_at(at_ms))
    }

    fn updated_ledger(&self, bytes: u64, at_ms: i64) -> Vec<QuotaSample> {
        let mut ledger = self
            .store
            .setting::<Vec<QuotaSample>>(QUOTA_LEDGER_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        if bytes > 0 {
            // Sık yazımlar (süren indirmeler saniyede bir yazar) aynı dilimde birleşir; defter
            // pencereyi taşıyacak kadar kısa kalır. Dilim, pencerenin 1/256'sı (en az 1 dk).
            let win_ms = self
                .throttle_config()
                .quota
                .map_or(24, |q| i64::from(q.window_hours.max(1)))
                * 3600
                * 1000;
            let slice_ms = (win_ms / 256).max(60_000);
            match ledger.last_mut() {
                Some(last) if at_ms >= last.at_ms && at_ms - last.at_ms < slice_ms => {
                    last.bytes = last.bytes.saturating_add(bytes);
                }
                _ => ledger.push(QuotaSample { at_ms, bytes }),
            }
        }
        // En eski pencere dışındaki girdileri buda (en az 168 saatlik geçmiş saklanır).
        let max_keep_ms = 168i64 * 3600 * 1000;
        ledger.retain(|s| at_ms.saturating_sub(s.at_ms) <= max_keep_ms);
        if ledger.len() > MAX_LEDGER_ENTRIES {
            let drain = ledger.len() - MAX_LEDGER_ENTRIES;
            ledger.drain(0..drain);
        }
        ledger
    }

    // Başarılı aktarımın son kota dilimini bitişle aynı kalıcı işlemde sakla.
    // Başka bir indirme arada defteri güncelleyemez. Hata olursa sayacı geri koy.
    #[cfg(fjall)]
    pub(super) fn finish_with_quota(
        &self,
        id: DownloadId,
        out: &crate::download::Outcome,
        uncounted: u64,
        mut metadata: crate::state::FinishMetadata,
    ) -> Result<(), crate::state::StoreError> {
        let meter = &self.quota_meter;
        let _guard = meter.flush.lock().unwrap();
        let bytes = meter
            .pending
            .swap(0, Ordering::SeqCst)
            .saturating_add(uncounted);
        let result = (|| {
            if bytes > 0 {
                metadata.ledger = Some(serde_json::to_string(
                    &self.updated_ledger(bytes, now_ms()),
                )?);
            }
            self.store.finish_with_metadata(id, out, metadata)
        })();
        if result.is_err() {
            meter.pending.fetch_add(bytes, Ordering::SeqCst);
        }
        let status = self.quota_status();
        meter.left.store(
            if status.enabled && status.max_bytes > 0 {
                status.remaining_bytes
            } else {
                u64::MAX
            },
            Ordering::SeqCst,
        );
        result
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
                resume_at_ms: None,
            };
        };
        let win_ms = i64::from(q.window_hours.max(1)) * 3600 * 1000;
        let ledger = self
            .store
            .setting::<Vec<QuotaSample>>(QUOTA_LEDGER_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut inside: Vec<&QuotaSample> = ledger
            .iter()
            .filter(|s| at_ms.saturating_sub(s.at_ms) <= win_ms && s.at_ms <= at_ms)
            .collect();
        let used: u64 = inside.iter().map(|s| s.bytes).sum();
        let remaining = q.max_bytes.saturating_sub(used);
        let exceeded = q.enabled && q.max_bytes > 0 && used >= q.max_bytes;
        // Dolu pencere: en eski kayıtlar sırayla düşer; kullanım sınırın altına indiği an.
        let resume_at_ms = exceeded
            .then(|| {
                inside.sort_by_key(|s| s.at_ms);
                let mut left = used;
                inside.iter().find_map(|s| {
                    left -= s.bytes;
                    (left < q.max_bytes).then_some(s.at_ms + win_ms + 1)
                })
            })
            .flatten();
        QuotaStatus {
            enabled: q.enabled,
            window_hours: q.window_hours,
            max_bytes: q.max_bytes,
            used_bytes: used,
            remaining_bytes: remaining,
            exceeded,
            resume_at_ms,
        }
    }

    /// Süren indirmelerin saydığı baytları deftere yazar ve ortak sayacın sınırını tazeler.
    pub(super) fn flush_quota(&self) -> QuotaStatus {
        let meter = &self.quota_meter;
        let _g = meter.flush.lock().unwrap();
        let bytes = meter.pending.swap(0, Ordering::SeqCst);
        let st = if bytes > 0 {
            match self.record_quota_bytes(bytes) {
                Ok(st) => st,
                Err(_) => {
                    // Yazılamadıysa baytlar kaybolmaz; sonraki yazımda denenir.
                    meter.pending.fetch_add(bytes, Ordering::SeqCst);
                    self.quota_status()
                }
            }
        } else {
            self.quota_status()
        };
        let left = if st.enabled && st.max_bytes > 0 {
            st.remaining_bytes
        } else {
            u64::MAX
        };
        meter.left.store(left, Ordering::SeqCst);
        st
    }

    /// İndirme başlamadan önce: kota doluysa pencere kayana kadar "sırada" bekler (neden ve
    /// sürme saati kayıtta görünür). Duraklatılırsa `false`.
    pub(super) async fn wait_quota(&self, id: DownloadId, cancel: &AtomicBool) -> bool {
        let mut st = self.flush_quota();
        if !st.exceeded {
            return true;
        }
        let mut shown: Option<String> = None;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let msg = quota_wait_message(&st);
            if shown.as_deref() != Some(msg.as_str()) {
                let _ = self.store.set_status(id, Status::Queued, Some(&msg));
                self.emit_record(id);
                shown = Some(msg);
            }
            tokio::time::sleep(QUOTA_POLL).await;
            st = self.flush_quota();
            if !st.exceeded {
                break;
            }
        }
        let _ = self.store.set_status(id, Status::Running, None);
        self.emit_record(id);
        true
    }
}

/// "Veri kotası doldu (1 saatte en fazla 300 KB). Kendiliğinden sürme saati: 14:05."
pub fn quota_wait_message(st: &QuotaStatus) -> String {
    let when = st
        .resume_at_ms
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|ts| {
            let at = ts.to_zoned_datetime(jiff::tz::TimeZone::system());
            let now = jiff::ZonedDateTime::now();
            if at.date() == now.date() {
                at.strftime("%H:%M").to_string()
            } else {
                at.strftime("%d.%m.%Y %H:%M").to_string()
            }
        });
    let base = format!(
        "{QUOTA_WAIT_PREFIX} ({} saatte en fazla {})",
        st.window_hours,
        decimal_size(st.max_bytes)
    );
    match when {
        Some(w) => format!("{base}. Kendiliğinden sürme saati: {w}."),
        None => format!("{base}. Pencerede yer açılınca kendiliğinden sürer."),
    }
}

/// Ondalık (1000 tabanlı) boyut; arayüzdeki `formatBytes` ile aynı birimler.
fn decimal_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        let v = format!("{v:.1}");
        format!(
            "{} {}",
            v.trim_end_matches(".0").replace('.', ","),
            UNITS[i]
        )
    }
}
