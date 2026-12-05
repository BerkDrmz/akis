//! Akış indirme çekirdeği. Mimari: `docs/ARCHITECTURE.md`, motor: `docs/ENGINE.md`.

pub mod download;
pub mod manager;
pub mod name;
pub mod net;
pub mod planner;
pub mod rules;
pub mod state;
pub mod storage;

pub use download::{DownloadError, DownloadOptions, Outcome, Progress, run};
pub use manager::{AddRequest, Event, Manager, ManagerError, Preferences};
pub use net::{Dns, DnsServer, Network, NetworkConfig, Proxy};
pub use planner::{PlanConfig, Planner};
pub use rules::{DownloadSettings, RuleProxy, SiteRule};
pub use state::{DownloadId, HostProfile, Record, Status, Store, StoreError, default_db_path};
