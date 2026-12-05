//! Akış indirme çekirdeği. Mimari: `docs/ARCHITECTURE.md`, motor: `docs/ENGINE.md`.

pub mod categories;
pub mod download;
pub mod manager;
pub mod name;
pub mod net;
pub mod planner;
pub mod power;
pub mod rules;
pub mod schedule;
pub mod state;
pub mod storage;

pub use categories::Category;
pub use download::{DownloadError, DownloadOptions, Outcome, Progress, run};
pub use manager::{AddRequest, DuplicatePolicy, Event, Manager, ManagerError, Preferences};
pub use net::{Dns, DnsServer, Network, NetworkConfig, Proxy};
pub use planner::{PlanConfig, Planner};
pub use rules::{DownloadSettings, RuleProxy, SiteRule};
pub use schedule::{AfterQueue, Repeat, Schedule, Trigger};
pub use state::{
    DownloadId, HostProfile, MAIN_QUEUE, Queue, QueueId, QueueKind, Record, SYNC_QUEUE, Status,
    Store, StoreError, default_db_path,
};
