//! İstatistik paneli (§13 #20) ve indirme başına birleşik olay zaman çizelgesi (§13 #21).

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;

use super::{DownloadId, Manager, ManagerError, Record, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsWindow {
    Day,
    Week,
    Month,
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostStat {
    pub host: String,
    pub downloads: usize,
    pub completed: usize,
    pub failed: usize,
    pub bytes: u64,
    pub avg_bps: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryStat {
    pub category: String,
    pub count: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsSummary {
    pub window: StatsWindow,
    pub total_downloads: usize,
    pub completed: usize,
    pub failed: usize,
    pub active: usize,
    pub success_rate_pct: f64,
    pub total_bytes: u64,
    pub total_active_secs: f64,
    pub avg_bps: u64,
    pub fastest_hosts: Vec<HostStat>,
    pub slowest_hosts: Vec<HostStat>,
    pub top_hosts_by_bytes: Vec<HostStat>,
    pub categories: Vec<CategoryStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineEvent {
    pub at: i64,
    pub kind: String,
    pub detail: Option<String>,
    pub source: String,
    pub tone: String,
    pub delta_ms: Option<i64>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn cutoff_ms(window: StatsWindow, now: i64) -> Option<i64> {
    const DAY_MS: i64 = 86_400_000;
    match window {
        StatsWindow::Day => Some(now - DAY_MS),
        StatsWindow::Week => Some(now - 7 * DAY_MS),
        StatsWindow::Month => Some(now - 30 * DAY_MS),
        StatsWindow::All => None,
    }
}

/// §13 #20: Kayıt listesinden gün/hafta/ay/tümü istatistiklerini hesaplar.
pub fn compute_stats(records: &[Record], window: StatsWindow, now: i64) -> StatsSummary {
    let min_ts = cutoff_ms(window, now);
    let mut total_downloads = 0usize;
    let mut completed = 0usize;
    let mut failed = 0usize;
    let mut active = 0usize;
    let mut total_bytes = 0u64;
    let mut total_active_ms = 0i64;

    // host -> (downloads, completed, failed, bytes, active_ms)
    let mut hosts: HashMap<String, (usize, usize, usize, u64, i64)> = HashMap::new();
    let mut cats: HashMap<String, (usize, u64)> = HashMap::new();

    for r in records {
        let ts = r.finished_at.unwrap_or(r.updated_at.max(r.created_at));
        if let Some(cut) = min_ts
            && ts < cut
        {
            continue;
        }
        total_downloads += 1;
        match r.status {
            Status::Done => completed += 1,
            Status::Failed => failed += 1,
            Status::Running => active += 1,
            _ => {}
        }
        let bytes = if r.status == Status::Done {
            r.size.unwrap_or(r.downloaded)
        } else {
            r.downloaded
        };
        total_bytes = total_bytes.saturating_add(bytes);
        total_active_ms = total_active_ms.saturating_add(r.active_ms.max(0));

        let host = Url::parse(&r.url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_ascii_lowercase()))
            .unwrap_or_else(|| "yerel".into());
        let he = hosts.entry(host).or_insert((0, 0, 0, 0, 0));
        he.0 += 1;
        if r.status == Status::Done {
            he.1 += 1;
        } else if r.status == Status::Failed {
            he.2 += 1;
        }
        he.3 = he.3.saturating_add(bytes);
        he.4 = he.4.saturating_add(r.active_ms.max(0));

        let cat = r
            .category
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Genel".into());
        let ce = cats.entry(cat).or_insert((0, 0));
        ce.0 += 1;
        ce.1 = ce.1.saturating_add(bytes);
    }

    let settled = completed + failed;
    let success_rate_pct = if settled > 0 {
        (completed as f64 / settled as f64) * 100.0
    } else {
        100.0
    };
    let total_active_secs = (total_active_ms as f64) / 1000.0;
    let avg_bps = if total_active_ms > 0 {
        ((total_bytes as u128 * 1000) / (total_active_ms as u128)) as u64
    } else {
        0
    };

    let host_list: Vec<HostStat> = hosts
        .into_iter()
        .map(|(host, (downloads, comp, fail, bytes, act_ms))| {
            let bps = if act_ms > 0 {
                ((bytes as u128 * 1000) / (act_ms as u128)) as u64
            } else {
                0
            };
            HostStat {
                host,
                downloads,
                completed: comp,
                failed: fail,
                bytes,
                avg_bps: bps,
            }
        })
        .collect();

    let mut fastest_hosts: Vec<HostStat> = host_list
        .iter()
        .filter(|h| h.avg_bps > 0)
        .cloned()
        .collect();
    fastest_hosts.sort_by_key(|a| std::cmp::Reverse(a.avg_bps));
    fastest_hosts.truncate(8);

    let mut slowest_hosts: Vec<HostStat> = host_list
        .iter()
        .filter(|h| h.avg_bps > 0)
        .cloned()
        .collect();
    slowest_hosts.sort_by_key(|a| a.avg_bps);
    slowest_hosts.truncate(8);

    let mut top_hosts_by_bytes = host_list;
    top_hosts_by_bytes.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    top_hosts_by_bytes.truncate(8);

    let mut categories: Vec<CategoryStat> = cats
        .into_iter()
        .map(|(category, (count, bytes))| CategoryStat {
            category,
            count,
            bytes,
        })
        .collect();
    categories.sort_by_key(|a| std::cmp::Reverse(a.bytes));

    StatsSummary {
        window,
        total_downloads,
        completed,
        failed,
        active,
        success_rate_pct,
        total_bytes,
        total_active_secs,
        avg_bps,
        fastest_hosts,
        slowest_hosts,
        top_hosts_by_bytes,
        categories,
    }
}

impl Manager {
    pub fn stats_summary(&self, window: StatsWindow) -> Result<StatsSummary, ManagerError> {
        let records = self.list()?;
        Ok(compute_stats(&records, window, now_ms()))
    }

    /// §13 #21: İndirmenin çekirdek olay günlüğünü + kural/işlem hattı eylemlerini tek
    /// zaman çizelgesinde birleştirir ve adımlar arası süre farklarını (`delta_ms`) hesaplar.
    pub fn download_timeline(&self, id: DownloadId) -> Result<Vec<TimelineEvent>, ManagerError> {
        let mut events = Vec::new();
        for e in self.history(id)? {
            let tone = if e.kind == "failed"
                || e.kind == "checksum_mismatch"
                || e.kind.ends_with("_failed")
                || e.kind == "needs_link"
            {
                "warn"
            } else if e.kind == "done" || e.kind == "checksum" {
                "good"
            } else {
                "info"
            };
            events.push(TimelineEvent {
                at: e.at,
                kind: e.kind,
                detail: e.detail,
                source: "core".into(),
                tone: tone.into(),
                delta_ms: None,
            });
        }
        for pl in self
            .pipeline_logs()
            .into_iter()
            .filter(|l| l.download_id == id)
        {
            events.push(TimelineEvent {
                at: pl.at.saturating_mul(1000),
                kind: format!("pipeline:{}", pl.action),
                detail: Some(format!("{} — {}", pl.rule_name, pl.detail)),
                source: "pipeline".into(),
                tone: if pl.ok { "good" } else { "warn" }.into(),
                delta_ms: None,
            });
        }
        events.sort_by_key(|e| e.at);
        let mut prev_at: Option<i64> = None;
        for ev in &mut events {
            if let Some(p) = prev_at {
                ev.delta_ms = Some((ev.at - p).max(0));
            }
            prev_at = Some(ev.at);
        }
        Ok(events)
    }
}
