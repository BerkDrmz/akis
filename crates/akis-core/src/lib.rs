//! Akış indirme çekirdeği. Mimari: `docs/ARCHITECTURE.md`, motor: `docs/ENGINE.md`.

mod auth;
pub mod browser;
pub mod categories;
pub mod checksum;
mod cookies;
pub mod download;
pub mod ef2;
pub mod explain;
pub mod ftp;
pub mod geo;
pub mod links;
pub mod logs;
pub mod manager;
pub mod name;
pub mod net;
pub mod planner;
pub mod power;
pub mod rules;
pub mod safety;
pub mod schedule;
pub mod secrets;
#[cfg_attr(fjall, path = "state/mod.rs")]
#[cfg_attr(not(fjall), path = "state.rs")]
pub mod state;
pub mod storage;
pub mod tcp;
pub mod zip;

#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod test_support;

pub use categories::Category;
pub use download::{DownloadError, DownloadOptions, Outcome, Progress, run};
pub use manager::{
    AddRequest, AddSummary, BulkOptions, ConfirmDelete, DuplicatePolicy, Event, ImportedList,
    Inspection, Language, Manager, ManagerError, Panel, Preferences, SettingsFile, SettingsSummary,
    UaMode, read_list,
};
pub use net::{Dns, DnsServer, Network, NetworkConfig, Proxy};
pub use planner::{PlanConfig, Planner};
pub use rules::{DownloadSettings, RuleProxy, SiteRule};
pub use schedule::{AfterQueue, Repeat, Schedule, Trigger};
pub use state::{
    DownloadId, HostProfile, MAIN_QUEUE, PORTABLE_DIR, Queue, QueueId, QueueKind, Record,
    SYNC_QUEUE, Status, Store, StoreError, default_db_path, portable_dir,
};
