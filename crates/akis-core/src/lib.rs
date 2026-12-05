//! Akış indirme çekirdeği. Mimari: `docs/ARCHITECTURE.md`, motor: `docs/ENGINE.md`.

pub mod download;
pub mod name;
pub mod planner;
pub mod storage;

pub use download::{DownloadError, DownloadOptions, Outcome, Progress, run};
pub use planner::{PlanConfig, Planner};
