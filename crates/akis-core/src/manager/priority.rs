//! Öncelik sınıfları ve Deficit Round-Robin (DRR) adil paylaşım planlayıcısı (§13 #14).
//!
//! - Üç sınıf: `High` (ağırlık 4), `Normal` (ağırlık 2), `Background` (ağırlık 1).
//! - DRR algoritması: her turda her indirmeye kendi sınıfının kuantumu eklenir; sıradaki
//!   blok (ör. 64 KiB) bütçesi yeten akışa verilir, böylece arka plan indirmeleri aç
//!   kalmadan yüksek öncelikliler orantılı olarak daha fazla bant genişliği alır.
//! - Saat aralığına göre profil planı (`TimeBandProfile`) ile gündüz/gece ağırlık ayarı.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use super::{DownloadId, Manager, ManagerError};

const PRIORITIES_KEY: &str = "download_priorities";
const PRIORITY_PROFILES_KEY: &str = "priority_time_profiles";
const BASE_QUANTUM_BYTES: u64 = 64 * 1024; // 64 KiB temel kuantum

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityClass {
    High,
    #[default]
    Normal,
    Background,
}

impl PriorityClass {
    pub fn weight(self) -> u64 {
        match self {
            Self::High => 4,
            Self::Normal => 2,
            Self::Background => 1,
        }
    }

    pub fn quantum_bytes(self) -> u64 {
        BASE_QUANTUM_BYTES * self.weight()
    }
}

/// Saat aralığına göre öncelik/bant genişliği profili (§13 #14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeBandProfile {
    pub name: String,
    pub start_hour: u8,
    pub end_hour: u8,
    pub max_active_downloads: usize,
    pub background_weight: u64,
}

#[derive(Debug, Clone)]
struct FlowState {
    id: DownloadId,
    class: PriorityClass,
    deficit: u64,
}

/// Saf Deficit Round-Robin (DRR) planlayıcısı.
#[derive(Debug, Default)]
pub struct DrrScheduler {
    queue: VecDeque<FlowState>,
}

impl DrrScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, id: DownloadId, class: PriorityClass) {
        if let Some(f) = self.queue.iter_mut().find(|x| x.id == id) {
            f.class = class;
            return;
        }
        self.queue.push_back(FlowState {
            id,
            class,
            deficit: 0,
        });
    }

    pub fn unregister(&mut self, id: DownloadId) {
        self.queue.retain(|x| x.id != id);
    }

    /// Bir sonraki `packet_bytes` boyutlu dilimi alacak indirme kimliğini döner (Shreedhar-Varghese DRR).
    pub fn next_grant(&mut self, packet_bytes: u64) -> Option<DownloadId> {
        let len = self.queue.len();
        if len == 0 {
            return None;
        }
        let cost = packet_bytes.max(1);
        for _ in 0..(len * 8) {
            let mut flow = self.queue.pop_front()?;
            if flow.deficit < cost {
                flow.deficit = flow.deficit.saturating_add(flow.class.quantum_bytes());
            }
            if flow.deficit >= cost {
                flow.deficit -= cost;
                let id = flow.id;
                // Kalan bütçe bir paket daha karşılıyorsa önde kal; aksi halde tur sonuna geç.
                if flow.deficit >= cost {
                    self.queue.push_front(flow);
                } else {
                    self.queue.push_back(flow);
                }
                return Some(id);
            }
            self.queue.push_back(flow);
        }
        self.queue.front().map(|f| f.id)
    }

    /// Toplam bant genişliği bütçesini (bayt/sn) etkin akışlar arasında adil paylaştırır.
    pub fn allocate_bandwidth(&self, total_bps: u64) -> HashMap<DownloadId, u64> {
        let sum_w: u64 = self.queue.iter().map(|f| f.class.weight()).sum();
        if sum_w == 0 {
            return HashMap::new();
        }
        self.queue
            .iter()
            .map(|f| (f.id, (total_bps.saturating_mul(f.class.weight())) / sum_w))
            .collect()
    }
}

impl Manager {
    pub fn download_priorities(&self) -> HashMap<DownloadId, PriorityClass> {
        self.store
            .setting::<HashMap<DownloadId, PriorityClass>>(PRIORITIES_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_download_priority(
        &self,
        id: DownloadId,
        class: PriorityClass,
    ) -> Result<PriorityClass, ManagerError> {
        let mut map = self.download_priorities();
        map.insert(id, class);
        self.store.set_setting(PRIORITIES_KEY, &map)?;
        Ok(class)
    }

    pub fn priority_profiles(&self) -> Vec<TimeBandProfile> {
        self.store
            .setting::<Vec<TimeBandProfile>>(PRIORITY_PROFILES_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_priority_profiles(
        &self,
        profiles: Vec<TimeBandProfile>,
    ) -> Result<Vec<TimeBandProfile>, ManagerError> {
        self.store.set_setting(PRIORITY_PROFILES_KEY, &profiles)?;
        Ok(profiles)
    }
}
