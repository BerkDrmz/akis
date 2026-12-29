//! Uzak sunucu: bağlantı kurmak uzun sürer. Yavaş başlangıcın paylaşılması, susan bağlantının
//! kurtarılması ve bunların reddedildiğinde indirmeyi bozmaması.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use akis_core::download::{self, DownloadOptions, RunReport};
use akis_lab::{Faults, Lab, content, start_tls};
use sha2::{Digest, Sha256};

const KB: u64 = 1024;

fn far() -> Faults {
    Faults {
        accept_delay: Duration::from_millis(400),
        latency: Duration::from_millis(200),
        ..Default::default()
    }
}

/// Bağlantıları hazır tutacak kadar uzak, ama ~2,5 MB'tan büyük dosyayı baştan paylaştırmayacak
/// kadar yakın: dosyayı ilk akış taşır, ötekiler yalnız yardıma gelir.
fn nearer() -> Faults {
    Faults {
        accept_delay: Duration::from_millis(240),
        latency: Duration::from_millis(60),
        ..Default::default()
    }
}

async fn fetch(lab: &Lab, body: &[u8], headers: &[(&str, &str)]) -> (Duration, RunReport) {
    let dir = tempfile::tempdir().unwrap();
    let mut o = DownloadOptions::new(lab.url("dosya.bin"), dir.path());
    o.trusted_certs = vec![hex::encode(Sha256::digest(&lab.cert_der))];
    o.connections = download::DEFAULT_CONNECTIONS;
    o.auto_max = Some(16);
    o.ramp = true;
    o.headers = headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let t = Instant::now();
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        download::run(o.clone(), None, Arc::new(AtomicBool::new(false))),
    )
    .await
    .expect("indirme takıldı")
    .expect("indirme");
    let took = t.elapsed();
    assert!(std::fs::read(&out.path).unwrap() == body, "içerik farklı");
    assert_eq!(out.sha256, hex::encode(Sha256::digest(body)));
    let r = o.report.lock().unwrap().clone();
    (took, r)
}

#[tokio::test(flavor = "multi_thread")]
async fn small_file_shares_slow_start_and_keeps_its_headers() {
    let body = content(1000 * KB);
    let faults = Faults {
        rate: 600 * KB,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, r) = fetch(&lab, &body, &[("Referer", "https://sayfa.example/")]).await;
    let asked = lab.requests();
    assert!(asked.len() >= 2, "paylaşılmadı: {} istek", asked.len());
    for q in &asked {
        assert_eq!(q.header("referer"), Some("https://sayfa.example/"));
    }
    // Ek istekler sınırlı aralık ve sürüm koşulu taşır.
    for q in &asked[1..] {
        assert!(!q.header("range").unwrap().ends_with('-'));
        assert_eq!(q.header("if-range"), Some("\"lab-1\""));
    }
    assert!(r.peak.unwrap_or(0) >= 2);
    // Tek bağlantı 0,6 sn kurulum + ~1,67 sn aktarım sürerdi.
    assert!(took < Duration::from_millis(2100), "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn near_server_gets_no_idle_connections() {
    let body = content(1000 * KB);
    let lab = start_tls(body.clone(), Faults::default()).await;
    fetch(&lab, &body, &[]).await;
    assert_eq!(lab.connections.load(Ordering::SeqCst), 1);
    assert_eq!(lab.requests().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_sharing_still_delivers_the_file() {
    let body = content(1000 * KB);
    for (status, refuse_fast) in [(429, true), (503, false)] {
        let faults = Faults {
            max_conns: 1,
            limit_status: Some(status),
            refuse_fast,
            rate: 2000 * KB,
            ..far()
        };
        let lab = start_tls(body.clone(), faults).await;
        let (took, _) = fetch(&lab, &body, &[]).await;
        assert!(took < Duration::from_secs(8), "{status}: {took:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_tail_is_fetched_by_an_idle_connection() {
    let body = content(1000 * KB);
    let faults = Faults {
        // İkinci bağlantı payının ortasında susar.
        stall_every: 2,
        stall_after: 64 * KB,
        faults_first: 2,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    // Susma sınırı 2 sn; sigorta bir iki gidiş dönüşte bitirir.
    assert!(took < Duration::from_millis(2600), "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_single_stream_is_taken_over_by_the_waiting_connection() {
    let body = content(3500 * KB);
    let faults = Faults {
        stall_every: 1,
        stall_after: 1200 * KB,
        faults_first: 1,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    assert!(took < Duration::from_secs(4), "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn trickling_tail_is_raced_by_the_waiting_connections() {
    // Çöküş ölçüm pencerelerinin değişik yerlerine denk gelir.
    let runs = [3100, 3150, 3200, 3250, 3300].map(|after| async move {
        let body = content((after + 200) * KB);
        let faults = Faults {
            rate: 4000 * KB,
            // Son 200 KB saniyede 20 KB hızla damlar: tek başına ~10 sn.
            collapse_after: after * KB,
            collapse_rate: 20 * KB,
            faults_first: 1,
            ..far()
        };
        let lab = start_tls(body.clone(), faults).await;
        let (took, _) = fetch(&lab, &body, &[]).await;
        assert!(took < Duration::from_secs(4), "{after}: {took:?}");
    });
    futures_util::future::join_all(runs).await;
}

/// Açık aralığa 200 dönen ama sınırlı aralığı veren sunucuda (sqlite.org) da dosya paylaşılır.
#[tokio::test(flavor = "multi_thread")]
async fn a_whole_response_shares_slow_start_too() {
    let body = content(2800 * KB);
    let faults = Faults {
        rate: 1500 * KB,
        ignore_open_range: true,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, r) = fetch(&lab, &body, &[]).await;
    let asked = lab.requests();
    assert!(asked.len() >= 3, "paylaşılmadı: {} istek", asked.len());
    for q in &asked[1..] {
        assert!(!q.header("range").unwrap().ends_with('-'));
        assert_eq!(q.header("if-range"), Some("\"lab-1\""));
    }
    assert!(r.peak.unwrap_or(0) >= 3);
    // Tek bağlantı 0,6 sn kurulum + ~1,9 sn aktarım sürerdi.
    assert!(took < Duration::from_millis(2100), "{took:?}");
}

/// Aralığı hiç tanımayan sunucu ek isteklere de dosyanın tamamını gönderir: dosyayı ilk yanıt
/// bitirir, baştan indirilmez.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_ranges_is_not_asked_twice() {
    let body = content(2800 * KB);
    let faults = Faults {
        rate: 2000 * KB,
        ignore_ranges: true,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    // Kurulum + tek akış; yeniden başlasaydı en az 1,4 sn uzardı.
    assert!(took < Duration::from_millis(3000), "{took:?}");
    let asked = lab.requests();
    let whole = (asked.iter())
        .filter(|q| q.header("range").is_none_or(|r| r.ends_with('-')))
        .count();
    assert_eq!(whole, 1);
    assert!(
        asked.len() <= download::FAN_UNKNOWN,
        "{} istek",
        asked.len()
    );
}

/// İlk isteğe dosyanın tamamını (200) gönderen sunucuda da çöken kuyruk beklenmez.
#[tokio::test(flavor = "multi_thread")]
async fn trickling_whole_response_is_rescued() {
    let body = content(2800 * KB);
    for (after, rate, place) in [
        (2500 * KB, 20 * KB, far()),
        (900 * KB, 30 * KB, far()),
        (2500 * KB, 20 * KB, nearer()),
        (900 * KB, 30 * KB, nearer()),
    ] {
        let faults = Faults {
            rate: 4000 * KB,
            ignore_open_range: true,
            collapse_after: after,
            collapse_rate: rate,
            faults_first: 1,
            ..place
        };
        let lab = start_tls(body.clone(), faults).await;
        let (took, _) = fetch(&lab, &body, &[("Referer", "https://sayfa.example/")]).await;
        assert!(took < Duration::from_millis(4500), "{after}: {took:?}");
        // Kurtarma hazır bekleyen bağlantıdan gider; yenisinin kurulması beklenmez.
        let opened = lab.connections.load(Ordering::SeqCst);
        assert!(opened <= download::FAN_UNKNOWN, "{opened} bağlantı");
    }
}

/// Aynı sunucuda çökmeden ağır akan yanıt da yalnız bırakılmaz (sqlite.org'da görüldü: 4,7 sn);
/// sonunu hazır bağlantı getirir, gelen veri ikinci kez istenmez.
#[tokio::test(flavor = "multi_thread")]
async fn a_whole_response_that_never_speeds_up_gets_help() {
    let body = content(2800 * KB);
    for (rate, place) in [
        (150 * KB, far()),
        (500 * KB, far()),
        (150 * KB, nearer()),
        (500 * KB, nearer()),
    ] {
        let faults = Faults {
            rate: 4000 * KB,
            ignore_open_range: true,
            collapse_after: 1,
            collapse_rate: rate,
            faults_first: 1,
            ..place
        };
        let lab = start_tls(body.clone(), faults).await;
        let (took, _) = fetch(&lab, &body, &[]).await;
        // Yalnız başına 18 ve 6 sn sürerdi.
        assert!(took < Duration::from_millis(3500), "{rate}: {took:?}");
        let sent = lab.sent.load(Ordering::SeqCst);
        assert!(sent <= body.len() as u64 * 13 / 10, "{rate}: {sent}");
    }
}

/// Yardıma çağrılan bağlantı da koparsa dosya yine eksiksiz ve doğru iner.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_drops_does_not_hurt_the_file() {
    let body = content(2800 * KB);
    let drops = [20 * KB, 300 * KB, 900 * KB];
    for (after, place) in
        (drops.map(|n| (n, far())).into_iter()).chain(drops.map(|n| (n, nearer())))
    {
        let faults = Faults {
            rate: 4000 * KB,
            ignore_open_range: true,
            collapse_after: 1,
            collapse_rate: 400 * KB,
            drop_every: 2,
            drop_after: after,
            faults_first: 2,
            ..place
        };
        let lab = start_tls(body.clone(), faults).await;
        let (took, _) = fetch(&lab, &body, &[]).await;
        assert!(took < Duration::from_secs(8), "{after}: {took:?}");
    }
}

/// Dizide (aynı sunucudan başka indirme bekliyor) hızlanan bağlantı sonrakine kalır.
#[tokio::test(flavor = "multi_thread")]
async fn a_series_keeps_the_grown_connection() {
    let body = content(1000 * KB);
    let lab = start_tls(body.clone(), far()).await;
    let dir = tempfile::tempdir().unwrap();
    let mut o = DownloadOptions::new(lab.url("dosya.bin"), dir.path());
    o.trusted_certs = vec![hex::encode(Sha256::digest(&lab.cert_der))];
    o.connections = download::DEFAULT_CONNECTIONS;
    o.auto_max = Some(16);
    o.series = true;
    let out = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert_eq!(lab.requests().len(), 1);
}

/// Hiç çökmeden, baştan beri ağır akan bağlantının kalanını hazır bağlantı alır.
#[tokio::test(flavor = "multi_thread")]
async fn slow_first_connection_is_not_waited_for() {
    let body = content(3500 * KB);
    let faults = Faults {
        rate: 4000 * KB,
        collapse_after: 60 * KB,
        collapse_rate: 100 * KB,
        faults_first: 1,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    assert!(took < Duration::from_secs(8), "{took:?}");
}

/// Kısa süren kayıp aynı anda açılan bağlantıların hepsini ezdi (ftp.gnu.org'da görüldü: 5 MB,
/// 13 sn): ezilenlerden birine dönülmez, taze bağlantı açılır.
#[tokio::test(flavor = "multi_thread")]
async fn crushed_connections_get_fresh_company() {
    let body = content(5000 * KB);
    let faults = Faults {
        rate: 4000 * KB,
        collapse_after: 60 * KB,
        collapse_rate: 40 * KB,
        faults_first: 4,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    assert!(took < Duration::from_secs(8), "{took:?}");
    let sent = lab.sent.load(Ordering::SeqCst);
    assert!(sent <= body.len() as u64 * 12 / 10, "{sent}");
}

/// Yolda kayıp sürüyorsa her bağlantı ağır kalır (zlib.net'te görüldü): küçük dosyanın kalanını
/// taze bağlantıların hepsi bölüşür.
#[tokio::test(flavor = "multi_thread")]
async fn a_small_file_on_a_lossy_path_is_shared_by_eight() {
    let body = content(1500 * KB);
    let faults = Faults {
        rate: 4000 * KB,
        collapse_after: 16 * KB,
        collapse_rate: 70 * KB,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, r) = fetch(&lab, &body, &[]).await;
    assert!(r.peak.unwrap_or(0) >= 7, "{:?}", r.peak);
    assert!(took < Duration::from_millis(5000), "{took:?}");
    let sent = lab.sent.load(Ordering::SeqCst);
    assert!(sent <= body.len() as u64 * 13 / 10, "{sent}");
}

/// Hattı gerçekten yavaş olan kullanıcıya boşa trafik üretilmez.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_line_is_not_flooded_with_rescues() {
    let body = content(2800 * KB);
    // Paylaşılan dosyada ağır akış en çok sekiz bağlantıya tamamlanır (`REFRESH_TOTAL`).
    for (place, most) in [(nearer(), 4), (far(), download::DEFAULT_CONNECTIONS)] {
        let faults = Faults {
            rate: 300 * KB,
            ignore_open_range: true,
            ..place
        };
        let lab = start_tls(body.clone(), faults).await;
        let (_, r) = fetch(&lab, &body, &[]).await;
        // Hazır bağlantılar işi bölüşebilir; aynı veri ikinci kez istenmez.
        assert!(r.peak.unwrap_or(0) <= most, "{most}: {:?}", r.peak);
        let opened = lab.connections.load(Ordering::SeqCst);
        assert!(opened <= most, "{most}: {opened} bağlantı");
        let sent = lab.sent.load(Ordering::SeqCst);
        assert!(sent <= body.len() as u64 * 11 / 10, "{most}: {sent}");
    }
}

/// Tek akışla inen dosyada akış ilk saniyede çöküyor (python.org'da görüldü): geçmişteki iyi
/// hıza bakıp beklenmez, ikinci bağlantı hemen açılır.
#[tokio::test(flavor = "multi_thread")]
async fn a_collapsed_first_stream_gets_help_at_once() {
    let body = content(16 << 20);
    let faults = Faults {
        accept_delay: Duration::from_millis(40),
        latency: Duration::from_millis(20),
        rate: 3 << 20,
        collapse_after: 2 << 20,
        collapse_rate: 100 * KB,
        faults_first: 1,
        ..Default::default()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    assert!(lab.connections.load(Ordering::SeqCst) >= 2);
    assert!(took < Duration::from_secs(7), "{took:?}");
}

/// İkinci bağlantı denenip bırakıldıktan sonra kalan akış çöküyor: 128 MB'tan küçük dosyada
/// da yeniden denenir.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_collapsing_after_the_trial_is_not_left_alone() {
    let body = content(40 << 20);
    let faults = Faults {
        accept_delay: Duration::from_millis(40),
        latency: Duration::from_millis(20),
        // Hat 2 MB/sn: ikinci bağlantı toplam hızı artırmaz.
        rate: 2 << 20,
        crowd_over: 1,
        crowd_rate: 1 << 20,
        collapse_after: 12 << 20,
        collapse_rate: 100 * KB,
        faults_first: 1,
        ..Default::default()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    assert!(took < Duration::from_secs(24), "{took:?}");
}

/// İlk pencerede kayıp yaşayan akış hiç hızlanmıyor (sqlite.org'da görüldü): hazır bekleyen
/// bağlantıların hepsi işi hemen paylaşır.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_that_never_speeds_up_shares_its_work() {
    let body = content(3 << 20);
    let faults = Faults {
        collapse_after: 1,
        collapse_rate: 100 * KB,
        faults_first: 1,
        ..far()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, r) = fetch(&lab, &body, &[("Referer", "https://sayfa.example/")]).await;
    // Yalnız başına 30 sn sürerdi.
    assert!(took < Duration::from_secs(4), "{took:?}");
    assert!(r.peak.unwrap_or(0) >= 3, "{:?}", r.peak);
}

/// Aynısı yakın sunucuda (curl.se'de görüldü): orada hazır bağlantı yoktur, yenileri açılır.
#[tokio::test(flavor = "multi_thread")]
async fn a_near_stream_that_never_speeds_up_gets_new_connections() {
    let body = content(3 << 20);
    let faults = Faults {
        accept_delay: Duration::from_millis(40),
        latency: Duration::from_millis(40),
        collapse_after: 1,
        collapse_rate: 300 * KB,
        faults_first: 1,
        ..Default::default()
    };
    let lab = start_tls(body.clone(), faults).await;
    let (took, _) = fetch(&lab, &body, &[]).await;
    // Yalnız başına 10 sn sürerdi.
    assert!(took < Duration::from_secs(3), "{took:?}");
}
