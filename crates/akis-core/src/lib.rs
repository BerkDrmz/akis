//! Akış indirme çekirdeği. Mimari: `docs/ARCHITECTURE.md`, motor: `docs/ENGINE.md`.

pub mod download;
pub mod manager;
pub mod name;
pub mod planner;
pub mod state;
pub mod storage;

pub use download::{DownloadError, DownloadOptions, Outcome, Progress, run};
pub use manager::{AddRequest, Event, Manager, ManagerError};
pub use planner::{PlanConfig, Planner};
pub use state::{DownloadId, Record, Status, Store, StoreError, default_db_path};
