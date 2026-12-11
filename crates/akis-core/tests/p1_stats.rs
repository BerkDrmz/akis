//! §13 #20 (istatistik paneli) ve #21 (birleşik olay zaman çizelgesi) testleri.

use std::path::PathBuf;

use akis_core::manager::stats::{StatsWindow, compute_stats};
use akis_core::{DownloadSettings, Record, Status};

fn mk_rec(
    id: i64,
    url: &str,
    status: Status,
    bytes: u64,
    active_ms: i64,
    finished_at: i64,
    category: &str,
) -> Record {
    Record {
        id,
        url: url.into(),
        dir: PathBuf::from("/tmp"),
        name: Some(format!("f{id}.bin")),
        status,
        size: Some(bytes),
        downloaded: bytes,
        connections: 4,
        expected_sha256: None,
        sha256: None,
        path: Some(PathBuf::from(format!("/tmp/f{id}.bin"))),
        error: None,
        error_code: None,
        created_at: finished_at - active_ms,
        updated_at: finished_at,
        finished_at: Some(finished_at),
        settings: DownloadSettings::default(),
        needs_link: false,
        queue_id: Some(1),
        queue_pos: Some(0),
        category: Some(category.into()),
        note: None,
        missing: false,
        checks: Vec::new(),
        pending_name: None,
        replaces: None,
        started_at: Some(finished_at - active_ms),
        active_ms,
    }
}

#[test]
fn p1_stats_windows_host_leaderboard_success_rate_and_categories() {
    let now = 1_750_000_000_000i64;
    let day = 86_400_000i64;
    let records = vec![
        // Bugün hızlı sunucu (50 MB / 5 sn = 10 MB/s)
        mk_rec(
            1,
            "https://fast.cdn.example/a.iso",
            Status::Done,
            50_000_000,
            5_000,
            now - 1000,
            "Arşiv",
        ),
        // Bugün yavaş sunucu (2 MB / 10 sn = 200 KB/s)
        mk_rec(
            2,
            "https://slow.mirror.example/b.zip",
            Status::Done,
            2_000_000,
            10_000,
            now - 2000,
            "Arşiv",
        ),
        // Bugün başarısız
        mk_rec(
            3,
            "https://broken.example/c.bin",
            Status::Failed,
            0,
            1_000,
            now - 3000,
            "Genel",
        ),
        // 10 gün önce (gün ve hafta dışı, ay içi!)
        mk_rec(
            4,
            "https://fast.cdn.example/old.mp4",
            Status::Done,
            100_000_000,
            10_000,
            now - 10 * day,
            "Video",
        ),
    ];

    let day_stats = compute_stats(&records, StatsWindow::Day, now);
    assert_eq!(day_stats.total_downloads, 3);
    assert_eq!(day_stats.completed, 2);
    assert_eq!(day_stats.failed, 1);
    assert_eq!(day_stats.total_bytes, 52_000_000);
    assert!((day_stats.success_rate_pct - 66.66).abs() < 0.5);
    assert_eq!(day_stats.fastest_hosts[0].host, "fast.cdn.example");
    assert_eq!(day_stats.fastest_hosts[0].avg_bps, 10_000_000);
    assert_eq!(day_stats.slowest_hosts[0].host, "slow.mirror.example");
    assert_eq!(day_stats.slowest_hosts[0].avg_bps, 200_000);

    let month_stats = compute_stats(&records, StatsWindow::Month, now);
    assert_eq!(month_stats.total_downloads, 4);
    assert_eq!(month_stats.total_bytes, 152_000_000);
    assert_eq!(month_stats.categories[0].category, "Video");
    assert_eq!(month_stats.categories[0].bytes, 100_000_000);
}
