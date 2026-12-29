//! Fjall ile eski SQLite deposunun aynı işlerdeki süresi. İkisi de aynı kalıcılıkta: Mac'te her
//! değişiklik diske iner (`F_FULLFSYNC`), Windows'ta ikisi de işletim sistemine bırakır.
//!
//! cargo test --release -p akis-core --lib state::bench -- --ignored --nocapture
use super::*;
use std::time::Instant;

fn size(p: &Path) -> u64 {
    if p.is_dir() {
        let entries = std::fs::read_dir(p).unwrap();
        return entries.map(|e| size(&e.unwrap().path())).sum();
    }
    std::fs::metadata(p).map_or(0, |m| m.len())
}

/// Ortanca süre, mikrosaniye.
fn time(n: usize, mut f: impl FnMut(usize)) -> f64 {
    let mut all: Vec<f64> = (0..n)
        .map(|i| {
            let t = Instant::now();
            f(i);
            t.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    all.sort_by(f64::total_cmp);
    all[n / 2]
}

macro_rules! measure {
    ($m:ident, $path:expr, $open:expr, $dir:expr) => {{
        let mut out: Vec<(&str, f64)> = Vec::new();
        let new = |i: usize| $m::NewDownload {
            url: format!("https://ornek{}.test/dosya-{i}.zip", i % 40),
            dir: $dir.to_path_buf(),
            name: Some(format!("dosya-{i}.zip")),
            connections: 8,
            ..Default::default()
        };
        let s = $open;
        out.push((
            "ekle",
            time(300, |i| {
                s.insert(&new(100_000 + i), $m::Status::Running).unwrap();
            }),
        ));
        let ids: Vec<i64> = s
            .list_page(None, 200)
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect();
        out.push((
            "ilerleme",
            time(300, |i| {
                s.update_progress(ids[i % 200], i as u64, Some(9999), None)
                    .unwrap();
            }),
        ));
        out.push((
            "durum",
            time(200, |i| {
                s.set_status(ids[i], $m::Status::Paused, None).unwrap();
            }),
        ));
        let done = $dir.join("bitti.zip");
        out.push((
            "bitir",
            time(200, |i| {
                s.finish(ids[i], &done, 9999, &"a".repeat(64), &[]).unwrap();
            }),
        ));
        out.push((
            "ayar yaz",
            time(200, |i| {
                s.set_setting("olcum", &vec![i; 20]).unwrap();
            }),
        ));
        out.push((
            "tek kayıt",
            time(2000, |i| {
                s.get(ids[i % 200]).unwrap();
            }),
        ));
        out.push((
            "liste (50)",
            time(300, |_| {
                assert_eq!(s.list_page(None, 50).unwrap().len(), 50);
            }),
        ));
        out.push((
            "bütün liste",
            time(20, |_| {
                assert!(s.list().unwrap().len() > 5000);
            }),
        ));
        out.push((
            "süren işler",
            time(300, |_| {
                s.active(50).unwrap();
            }),
        ));
        out.push((
            "adresle bul",
            time(100, |i| {
                assert_eq!(s.find_by_url(&new(i * 7).url).unwrap().len(), 1);
            }),
        ));
        out.push((
            "geçmiş",
            time(300, |i| {
                assert!(!s.history(ids[i % 200]).unwrap().is_empty());
            }),
        ));
        out.push((
            "sunucu",
            time(500, |_| {
                s.host("ornek3.test").unwrap();
            }),
        ));
        drop(s);
        // Kapanış ayrı: uygulama açılırken beklenen yalnız ilki.
        let mut s = None;
        let (mut opens, mut lists, mut closes) = (0.0, 0.0, 0.0);
        for _ in 0..9 {
            closes += time(1, |_| s = None) / 9.0;
            opens += time(1, |_| s = Some($open)) / 9.0;
            lists += time(1, |_| {
                assert!(s.as_ref().unwrap().list().unwrap().len() > 5000);
            }) / 9.0;
        }
        drop(s);
        out.push(("aç", opens));
        out.push(("aç + bütün liste", opens + lists));
        out.push(("kapat", closes));
        out.push(("disk (KB × 1000)", size($path) as f64));
        out
    }};
}

#[test]
#[ignore = "ölçüm"]
fn native_against_sqlite() {
    use crate::state as native;
    let tmp = tempfile::tempdir().unwrap();
    let (db, dir) = (tmp.path().join("akis.db"), tmp.path().join("akis.fjall"));
    let open = || {
        let s = legacy::Store::open(&db).unwrap();
        if cfg!(not(windows)) {
            s.full_sync();
        }
        s
    };
    {
        // Doldururken diski beklemez; ölçülen kısım eşit kalıcılıktadır.
        let s = legacy::Store::open(&db).unwrap();
        for i in 0..5000 {
            let d = legacy::NewDownload {
                url: format!("https://ornek{}.test/dosya-{i}.zip", i % 40),
                dir: tmp.path().to_path_buf(),
                name: Some(format!("dosya-{i}.zip")),
                connections: 8,
                ..Default::default()
            };
            s.insert(&d, legacy::Status::Paused).unwrap();
        }
    }
    std::fs::create_dir(&dir).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let t = Instant::now();
    import::run(&db, &dir).unwrap();
    println!(
        "5000 kaydı taşıma: {:.0} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let a = measure!(legacy, &db, open(), tmp.path());
    let b = measure!(native, &dir, Store::open(&dir).unwrap(), tmp.path());
    println!(
        "{:<18}{:>12}{:>12}{:>9}",
        "µs, ortanca", "SQLite", "Fjall", "kat"
    );
    for ((name, x), (_, y)) in a.iter().zip(&b) {
        println!("{name:<18}{x:>12.1}{y:>12.1}{:>9.2}", x / y);
    }
}
