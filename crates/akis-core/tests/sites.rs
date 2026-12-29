//! Site kuralları, sunucu profili, aynalar, nezaket, süresi dolan bağlantı ve sertifika onayı
//! (MDM C06, C08, C09, C10, §4.2). Hepsi yerel test sunucusuna karşı.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use akis_core::rules::RuleProxy;
use akis_core::{
    AddRequest, DownloadError, DownloadOptions, DownloadSettings, Event, MAIN_QUEUE, Manager,
    ManagerError, Record, SiteRule, Status, Store, download,
};
use akis_lab::{Faults, Lab, content, start, start_tls};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::Receiver;

const MB: u64 = 1 << 20;

mod support;

fn manager(dir: &std::path::Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

/// `id` için `want` durumlarından biri gelene kadar bekler.
async fn until(rx: &mut Receiver<Event>, id: i64, want: &[Status]) -> Record {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
            {
                if std::env::var_os("AKIS_TEST_TRACE").is_some() {
                    eprintln!(
                        "[{id}] {:?} {:?} {}",
                        record.status, record.error, record.downloaded
                    );
                }
                if want.contains(&record.status) {
                    return record;
                }
            }
        }
    })
    .await
    .expect("beklenen durum gelmedi")
}

async fn finished(rx: &mut Receiver<Event>, id: i64) -> Record {
    until(rx, id, &[Status::Done, Status::Failed, Status::Paused]).await
}

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn host_of(lab: &Lab) -> String {
    format!("127.0.0.1:{}", lab.addr.port())
}

#[tokio::test(flavor = "multi_thread")]
async fn site_rule_sets_user_agent_and_headers_and_own_settings_win() {
    let body = content(2 * MB);
    let lab = start(body.clone(), Faults::default()).await;
    let fixture = support::fixture("sites-rule");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    m.set_site_rules(vec![
        SiteRule {
            site: "*.example.org".into(),
            user_agent: Some("Yanlış/0".into()),
            ..Default::default()
        },
        SiteRule {
            site: host_of(&lab),
            user_agent: Some("Kural/1".into()),
            headers: vec![
                ("X-Api-Key".into(), "gizli".into()),
                ("Accept-Language".into(), "de".into()),
            ],
            connections: Some(2),
            ..Default::default()
        },
    ])
    .unwrap();
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            settings: DownloadSettings {
                headers: vec![("accept-language".into(), "tr".into())],
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
    let reqs = lab.requests();
    assert!(!reqs.is_empty());
    for r in &reqs {
        assert_eq!(r.header("user-agent"), Some("Kural/1"));
        assert_eq!(r.header("x-api-key"), Some("gizli"));
        // İndirmenin kendi başlığı kuralınkinin yerine geçer.
        assert_eq!(r.header("accept-language"), Some("tr"));
    }
    // Kuralın bağlantı sayısı: sondaya ek olarak en çok 2 bağlantı.
    assert!(
        lab.connections.load(Ordering::SeqCst) <= 2,
        "{}",
        lab.connections.load(Ordering::SeqCst)
    );
    // Kayıtlar kalıcı ve geçersiz kural reddedilir.
    assert_eq!(m.site_rules().len(), 2);
    assert!(
        m.set_site_rules(vec![SiteRule {
            site: "a b".into(),
            ..Default::default()
        }])
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rule_proxy_direct_bypasses_global_proxy() {
    let body = content(MB);
    let lab = start(body.clone(), Faults::default()).await;
    let proxy = akis_lab::http_proxy().await;
    let fixture = support::fixture("sites-direct");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    m.set_network(akis_core::NetworkConfig {
        proxy: akis_core::Proxy::Manual {
            url: format!("http://{}", proxy.addr),
        },
        ..Default::default()
    })
    .unwrap();
    m.set_site_rules(vec![SiteRule {
        site: host_of(&lab),
        proxy: Some(RuleProxy::Direct),
        ..Default::default()
    }])
    .unwrap();
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(proxy.connections.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn server_connection_limit_is_learned_and_respected_next_time() {
    let body = content(16 * MB);
    let lab = start(
        body.clone(),
        Faults {
            max_conns: 3,
            rate: 4 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-limit");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let hosts = m.hosts().unwrap();
    let learned = hosts[0].max_connections.expect("sınır öğrenilmeli");
    assert!((1..=3).contains(&learned), "{learned}");
    assert_eq!(hosts[0].ranges, Some(true));
    assert!(hosts[0].ttfb_ms.is_some() && hosts[0].protocol.is_some());
    let kinds: Vec<_> = m
        .store()
        .history(rec.id)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(kinds.contains(&"server_limit".to_string()), "{kinds:?}");

    // İkinci indirme öğrenilen sınırla başlar: sunucu hiç reddetmez.
    let before = lab.requests().len();
    let rec = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let second = lab.requests().len() - before;
    assert!(second <= learned + 2, "ikinci indirmede {second} istek");
    // Unutulunca varsayılana döner.
    assert!(m.forget_host("127.0.0.1").unwrap());
}

/// Hetzner hız sunucuları gibi: 2 bağlantıdan fazlasına 429, kabul edilenlerin ilk baytından
/// önce. Bağlantılar aynı anda açıldığı için retlerde henüz veri alan bağlantı yoktur.
#[tokio::test(flavor = "multi_thread")]
async fn early_429s_retire_extra_connections_and_finish() {
    let body = content(12 * MB);
    let lab = start(
        body.clone(),
        Faults {
            max_conns: 2,
            limit_status: Some(429),
            refuse_fast: true,
            latency: Duration::from_millis(150),
            rate: 4 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-limit429");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    // Kademeli açılış 4 bağlantıyla başlar: sınır 2 olduğu için ikisi hemen 429 alır.
    let rec = m
        .add(AddRequest {
            url: lab.url("h.bin"),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    let t = std::time::Instant::now();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    // 2 bağlantı × 4 MB/s ile 12 MB ~1,5 sn; geri çekilip beklemek (2/8/30 sn) olmamalı.
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    let learned = m.hosts().unwrap()[0].max_connections;
    assert!(matches!(learned, Some(1..=2)), "{learned:?}");
}

/// OVH gibi: sınırın üstündeki bağlantılar hiç yanıt almaz. 30 sn takılmak yerine ek
/// bağlantılar 5 sn sonra çekilir, iş yanıt alan bağlantılarla biter.
#[tokio::test(flavor = "multi_thread")]
async fn hanging_extra_connections_retire_and_finish() {
    let body = content(12 * MB);
    let lab = start(
        body.clone(),
        Faults {
            max_conns: 3,
            hang_over_limit: true,
            rate: 2 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-limithang");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("o.bin"),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    let t = std::time::Instant::now();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());
    let learned = m.hosts().unwrap()[0].max_connections;
    assert!(matches!(learned, Some(1..=3)), "{learned:?}");
    assert_eq!(m.hosts().unwrap()[0].proven_connections, None);
    // Kademeli açılış 4 bağlantıyla başlar: sınır 3 iken yalnızca bir fazla bağlantı
    // açılır (aynı anda 8 açmak 5 asılı bağlantı demekti; OVH bunda IP'yi engelliyor).
    let opened = lab.connections.load(Ordering::SeqCst);
    assert!(opened <= 5, "{opened} bağlantı açıldı");
}

/// Kademeli açılış hız kaybettirmemeli: bağlantı başına sınırlı ama bağlantı sayısı sınırsız
/// sunucuda kısa sürede istenen sayıya çıkılır; sunucu bir kez görülünce doğrudan açılır.
#[tokio::test(flavor = "multi_thread")]
async fn ramp_reaches_full_connections_quickly() {
    let body = content(32 * MB);
    let lab = start(
        body.clone(),
        Faults {
            rate: 2 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-ramp");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let mut times = Vec::new();
    for name in ["r1.bin", "r2.bin"] {
        let rec = m
            .add(AddRequest {
                url: lab.url(name),
                expected_sha256: Some(sha(&body)),
                ..Default::default()
            })
            .unwrap();
        let t = Instant::now();
        let done = finished(&mut rx, rec.id).await;
        assert_eq!(done.status, Status::Done, "{:?}", done.error);
        times.push(t.elapsed());
    }
    // 8 × 2 MB/s ile 32 MB ~2 sn (+ kademe ölçümü); 4 bağlantıda kalsaydı 4 sn. Sınır
    // öğrenilmediği için ikinci indirme de kademeli açılır.
    for (i, t) in times.iter().enumerate() {
        assert!(*t < Duration::from_millis(3500), "{i}. indirme: {t:?}");
    }
    let h = &m.hosts().unwrap()[0];
    assert_eq!(h.max_connections, None);
    // Sunucu 8 bağlantıyı sınırsız kaldırdı: sonraki indirmeler basamaksız açılır.
    assert_eq!(h.proven_connections, Some(8));
}

/// Yoklama dosyanın başını da ister: küçük dosya tek istekte iner, büyük dosyada ilk parça
/// ayrı bir istek beklemez (başı yeniden istenmez).
#[tokio::test(flavor = "multi_thread")]
async fn probe_brings_the_start_of_the_file() {
    let small = content(300 << 10);
    let lab = start(small.clone(), Faults::default()).await;
    let fixture = support::fixture("sites-head");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("s.bin"),
            expected_sha256: Some(sha(&small)),
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let ranges: Vec<_> = lab
        .requests()
        .iter()
        .filter_map(|r| r.header("range").map(str::to_string))
        .collect();
    assert_eq!(ranges.len(), 1, "{ranges:?}");

    let big = content(8 * MB);
    let lab = start(big.clone(), Faults::default()).await;
    let rec = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            expected_sha256: Some(sha(&big)),
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let starts: Vec<_> = lab
        .requests()
        .iter()
        .filter_map(|r| r.header("range").map(str::to_string))
        .filter(|r| r.starts_with("bytes=0-"))
        .collect();
    assert_eq!(starts.len(), 1, "{starts:?}");
}

/// Sunucu 4'ten fazla bağlantıyı cezalandırıyor (her biri 50 KB/s'e düşüyor). Kademe
/// 8'e çıkınca toplam hız çöker; Akış 4'e döner, sınırı öğrenir, ikinci indirme
/// doğrudan 4 bağlantıyla açılır.
#[tokio::test(flavor = "multi_thread")]
async fn ramp_backs_off_when_more_connections_slow_down() {
    let body = content(8 * MB);
    let lab = start(
        body.clone(),
        Faults {
            rate: 2 * MB,
            crowd_over: 4,
            crowd_rate: 50 << 10,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-crowd");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    for name in ["c1.bin", "c2.bin"] {
        let rec = m
            .add(AddRequest {
                url: lab.url(name),
                expected_sha256: Some(sha(&body)),
                ..Default::default()
            })
            .unwrap();
        let t = Instant::now();
        let done = finished(&mut rx, rec.id).await;
        assert_eq!(done.status, Status::Done, "{:?}", done.error);
        // 4 × 2 MB/s ile ~1 sn; 8 bağlantıda kalsaydı 8 × 50 KB/s ile ~20 sn.
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "{name}: {:?}",
            t.elapsed()
        );
        assert_eq!(m.hosts().unwrap()[0].max_connections, Some(4));
    }
}

/// İlk parça zaten yeterince hızlıysa tarayıcıdan gelen indirme tek bağlantıyla tamamlanır.
#[tokio::test(flavor = "multi_thread")]
async fn automatic_tls_download_uses_one_connection_when_already_fast() {
    let body = content(12 * MB);
    let lab = start_tls(
        body.clone(),
        Faults {
            rate: 8 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto-fast");
    let m = manager(fixture.path());
    m.trust_certificate("127.0.0.1", &sha(&lab.cert_der))
        .unwrap();
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("fast.zip"),
            // Tarayıcıdan gelen başlıklar otomatik bağlantı kararını kapatmaz.
            settings: DownloadSettings {
                user_agent: Some("Browser".into()),
                headers: vec![("Referer".into(), "https://example.org/".into())],
                ..Default::default()
            },
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    // İkinci bir istek yok. Uzantı dosyanın tamamlanmasını beklememeli.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Progress {
                id,
                downloaded,
                detail,
                ..
            }) = rx.recv().await
                && id == rec.id
                && downloaded > 0
            {
                assert!(downloaded < 12 * MB);
                let live = detail.expect("ilk akışın aralığı");
                assert_eq!(live.conns.len(), 1);
                assert_eq!(live.conns[0].end, 12 * MB);
                assert!(m.server_confirmed(id));
                break;
            }
        }
    })
    .await
    .expect("indirme sırasında ilerleme bildirimi gelmedi");
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
    assert_eq!(lab.connections.load(Ordering::SeqCst), 1);
    let asks = lab.requests();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].header("range"), Some("bytes=0-"));
    assert_eq!(lab.sent.load(Ordering::Relaxed), 12 * MB);
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_full_response_hashes_the_written_stream_without_extra_requests() {
    let body = content(2 * MB + 333);
    let lab = start_tls(
        body.clone(),
        Faults {
            ignore_ranges: true,
            rate: 4 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto-hash-whole");
    let mut o = DownloadOptions::new(lab.url("full.bin"), fixture.path());
    o.trusted_certs = vec![sha(&lab.cert_der)];
    o.auto_max = Some(16);
    let out = download::run(o, None, Arc::default()).await.unwrap();
    assert_eq!(out.sha256, sha(&body));
    assert_eq!(std::fs::read(out.path).unwrap(), body);
    assert_eq!(lab.requests().len(), 1);
    assert_eq!(lab.sent.load(Ordering::Relaxed), body.len() as u64);
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_full_response_discards_prefix_after_a_broken_first_transfer() {
    let body = content(3 * MB + 777);
    let lab = start_tls(
        body.clone(),
        Faults {
            ignore_ranges: true,
            rate: 6 * MB,
            drop_every: 1,
            drop_after: 2 * MB,
            faults_first: 1,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto-hash-retry");
    let mut o = DownloadOptions::new(lab.url("interrupted.bin"), fixture.path());
    o.trusted_certs = vec![sha(&lab.cert_der)];
    o.auto_max = Some(16);
    let out = download::run(o, None, Arc::default()).await.unwrap();
    assert_eq!(lab.requests().len(), 2);
    assert_eq!(lab.sent.load(Ordering::Relaxed), 2 * MB + body.len() as u64);
    assert_eq!(out.sha256, sha(&body));
    assert_eq!(std::fs::read(out.path).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_tls_download_keeps_a_whole_response_when_ranges_are_ignored() {
    let body = content(6 * MB);
    let lab = start_tls(
        body.clone(),
        Faults {
            ignore_ranges: true,
            rate: 12 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto-whole");
    let mut o = DownloadOptions::new(lab.url("whole.bin"), fixture.path());
    o.trusted_certs = vec![sha(&lab.cert_der)];
    o.auto_max = Some(16);
    o.expected_sha256 = Some(sha(&body));
    let (tx, mut rx) = tokio::sync::watch::channel(akis_core::Progress::default());
    let observe = async {
        let mut counts = Vec::new();
        while rx.changed().await.is_ok() {
            counts.push(rx.borrow_and_update().downloaded);
        }
        counts
    };
    let (out, counts) = tokio::join!(download::run(o, Some(tx), Arc::default()), observe);
    let out = out.unwrap();
    assert!(counts.iter().any(|n| *n > 0 && *n < 6 * MB));
    assert_eq!(counts.last(), Some(&(6 * MB)));
    assert!(counts.len() <= 20, "her blokta bildirim: {}", counts.len());
    assert_eq!(std::fs::read(out.path).unwrap(), body);
    assert_eq!(lab.requests().len(), 1);
    assert_eq!(lab.sent.load(Ordering::Relaxed), 6 * MB);
}

/// İlk saniyeden sonra yaklaşık 13 saniyelik işi kalan hızlı aktarım,
/// ikinci bir istek ya da sonradan doldurulması gereken boşluk oluşturmaz.
#[tokio::test(flavor = "multi_thread")]
async fn automatic_tls_fast_stream_keeps_one_request_and_hashes_the_complete_file() {
    let body = content(72 * MB);
    let lab = start_tls(
        body.clone(),
        Faults {
            rate: 5 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto-continuous");
    let mut o = DownloadOptions::new(lab.url("continuous.bin"), fixture.path());
    o.trusted_certs = vec![sha(&lab.cert_der)];
    o.auto_max = Some(16);
    o.ramp = true;
    let out = download::run(o, None, Arc::default()).await.unwrap();
    assert_eq!(out.sha256, sha(&body));
    assert_eq!(std::fs::read(out.path).unwrap(), body);
    assert_eq!(lab.requests().len(), 1);
    assert_eq!(lab.sent.load(Ordering::Relaxed), 72 * MB);
}

#[tokio::test(flavor = "multi_thread")]
async fn small_auto_tls_hashes_a_partial_final_buffer_in_one_request() {
    let body = content(2 * MB + 37_019);
    let lab = start_tls(
        body.clone(),
        Faults {
            rate: 3 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-small-hash");
    let mut o = DownloadOptions::new(lab.url("small.bin"), fixture.path());
    o.trusted_certs = vec![sha(&lab.cert_der)];
    o.auto_max = Some(16);
    let out = download::run(o, None, Arc::default()).await.unwrap();
    assert_eq!(out.sha256, sha(&body));
    assert_eq!(std::fs::read(out.path).unwrap(), body);
    assert_eq!(lab.requests().len(), 1);
    assert_eq!(lab.sent.load(Ordering::Relaxed), 2 * MB + 37_019);
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_tls_download_can_expand_or_fall_back_to_one() {
    // Aynı boy ve ilk hız. Bir sunucu her bağlantıya ayrı hız verirken
    // diğerinin toplam hızı iki bağlantıyla artmaz.
    for shared in [false, true] {
        let body = content(16 * MB);
        let lab = start_tls(
            body.clone(),
            Faults {
                rate: MB,
                crowd_over: usize::from(shared),
                crowd_rate: MB / 2,
                ..Default::default()
            },
        )
        .await;
        let fixture = support::fixture("sites-auto-compare");
        let mut o = DownloadOptions::new(lab.url("large.bin"), fixture.path());
        o.trusted_certs = vec![sha(&lab.cert_der)];
        o.auto_max = Some(16);
        o.ramp = true;
        o.expected_sha256 = Some(sha(&body));
        let report = o.report.clone();
        let out = download::run(o, None, Arc::default()).await.unwrap();
        assert_eq!(std::fs::read(out.path).unwrap(), body);
        let sent = lab.sent.load(Ordering::Relaxed);
        assert!(sent <= 16 * MB * 101 / 100, "{shared}: {sent}");
        let r = report.lock().unwrap();
        assert!(r.peak.unwrap_or_default() >= 2, "{r:?}");
        if shared {
            assert_eq!(r.best, Some(1), "{r:?}");
            assert_eq!(r.limit, None);
        } else {
            assert!(r.best.is_some_and(|n| n >= 2), "{r:?}");
        }
    }
}

/// Otomatik kip: bağlantı başına sınırlı sunucuda bağlantı eklemek hızı artırır; 8'den 16'ya
/// çıkılır, sayı hatırlanır ve sonraki indirme 16 ile başlar. Kullanıcının verdiği sayı değişmez.
#[tokio::test(flavor = "multi_thread")]
async fn auto_adds_connections_while_they_help() {
    let body = content(64 * MB);
    let lab = start(
        body.clone(),
        Faults {
            rate: MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let mut times = Vec::new();
    for (name, connections) in [("a1.bin", None), ("a2.bin", None), ("a3.bin", Some(8))] {
        let rec = m
            .add(AddRequest {
                url: lab.url(name),
                expected_sha256: Some(sha(&body)),
                settings: DownloadSettings {
                    connections,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        let t = Instant::now();
        let done = finished(&mut rx, rec.id).await;
        assert_eq!(done.status, Status::Done, "{:?}", done.error);
        times.push(t.elapsed());
        let h = &m.hosts().unwrap()[0];
        assert_eq!((h.best_connections, h.max_connections), (Some(16), None));
    }
    // 8 × 1 MB/s ile 8 sn, 16 ile 4 sn.
    assert!(times[0] < Duration::from_millis(7000), "{times:?}");
    assert!(times[1] < Duration::from_millis(5500), "{times:?}");
    assert!(times[2] > Duration::from_millis(7000), "{times:?}");
}

/// Otomatik kip: 8'den fazlasını cezalandıran sunucuda deneme hemen bırakılır, 8'e dönülür ve
/// sınır öğrenilir.
#[tokio::test(flavor = "multi_thread")]
async fn auto_goes_back_when_more_connections_hurt() {
    let body = content(64 * MB);
    let lab = start(
        body.clone(),
        Faults {
            rate: MB,
            crowd_over: 8,
            crowd_rate: 50 << 10,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-auto-crowd");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    let t = Instant::now();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    // 16'da kalsaydı 16 × 50 KB/s ile ~60 sn.
    assert!(t.elapsed() < Duration::from_secs(13), "{:?}", t.elapsed());
    let h = &m.hosts().unwrap()[0];
    assert_eq!((h.best_connections, h.max_connections), (None, Some(8)));
}

/// Uzak sunucuda kademe 8'den başlar: 4'ten fazlasını cezalandıran sunucuda dayanak, ilk
/// bağlantının tek başına aldığı hızdır; yine 4'e dönülür ve sınır öğrenilir.
#[tokio::test(flavor = "multi_thread")]
async fn far_ramp_backs_off_below_its_first_step() {
    let body = content(12 * MB);
    let lab = start(
        body.clone(),
        Faults {
            rate: 2 * MB,
            latency: Duration::from_millis(150),
            crowd_over: 4,
            crowd_rate: 50 << 10,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-far-crowd");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("f.bin"),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    let t = Instant::now();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    // 4 × 2 MB/s ile ~1,5 sn (+ geri çekilme); 8'de kalsaydı 8 × 50 KB/s ile ~30 sn.
    assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
    assert_eq!(m.hosts().unwrap()[0].max_connections, Some(4));
}

#[tokio::test(flavor = "multi_thread")]
async fn good_mirror_shares_the_work_and_gets_no_site_headers() {
    let body = content(16 * MB);
    let f = Faults {
        rate: 2 * MB,
        ..Default::default()
    };
    let main = start(body.clone(), f.clone()).await;
    let mirror = start(body.clone(), f).await;
    let other = start(content(16 * MB + 1), Faults::default()).await;
    let page = start(
        body.clone(),
        Faults {
            html: true,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-mirror");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(main.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    o.connections = 4;
    o.expected_sha256 = Some(sha(&body));
    o.headers = vec![
        ("Referer".into(), "https://site.example/".into()),
        ("Cookie".into(), "oturum=1".into()),
    ];
    o.mirrors = vec![
        mirror.url("kopya.bin"),
        other.url("baska.bin"),
        page.url("sayfa"),
        "http://127.0.0.1:9/yok".into(),
    ];
    let report = o.report.clone();
    let out = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    let r = report.lock().unwrap().clone();
    let used: Vec<_> = r.mirrors.iter().filter(|m| m.used).collect();
    assert_eq!(used.len(), 1, "{:?}", r.mirrors);
    assert!(used[0].bytes > 2 * MB, "aynadan {} bayt", used[0].bytes);
    let note = |u: &str| {
        r.mirrors
            .iter()
            .find(|m| m.url == u)
            .and_then(|m| m.note.clone())
            .unwrap_or_default()
    };
    assert!(note(&other.url("baska.bin")).contains("boyutu farklı"));
    assert!(
        note(&page.url("sayfa")).contains("web sayfası")
            || note(&page.url("sayfa")).contains("aralık")
    );
    assert!(!note("http://127.0.0.1:9/yok").is_empty());
    // Aynaya sitenin çerezi ve Referer'ı gitmez.
    for q in mirror.requests() {
        assert_eq!(q.header("cookie"), None);
        assert_eq!(q.header("referer"), None);
    }
    assert!(
        main.requests()
            .iter()
            .all(|q| q.header("cookie") == Some("oturum=1"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mirror_with_same_size_but_other_bytes_is_refused() {
    let body = content(4 * MB);
    let mut other = body.clone();
    other[(2 * MB) as usize] ^= 0xff;
    let main = start(body.clone(), Faults::default()).await;
    let fake = start(other, Faults::default()).await;
    let fixture = support::fixture("sites-fake");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(main.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    o.mirrors = vec![fake.url("a.bin")];
    let report = o.report.clone();
    let out = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    let r = report.lock().unwrap().clone();
    assert!(!r.mirrors[0].used);
    assert!(
        r.mirrors[0]
            .note
            .as_deref()
            .unwrap()
            .contains("içeriği farklı"),
        "{:?}",
        r.mirrors
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn breaking_mirror_is_dropped_and_download_finishes() {
    let body = content(16 * MB);
    let main = start(
        body.clone(),
        Faults {
            rate: 4 * MB,
            ..Default::default()
        },
    )
    .await;
    let flaky = start(
        body.clone(),
        Faults {
            drop_every: 1,
            drop_after: 64 * 1024,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-flaky");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(main.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    o.connections = 4;
    o.expected_sha256 = Some(sha(&body));
    o.mirrors = vec![flaky.url("a.bin")];
    let report = o.report.clone();
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        download::run(o, None, Arc::new(AtomicBool::new(false))),
    )
    .await
    .expect("süre")
    .expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    let r = report.lock().unwrap().clone();
    assert!(
        r.mirrors[0]
            .note
            .as_deref()
            .unwrap_or("")
            .contains("bırakıldı"),
        "{:?}",
        r.mirrors
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn quiet_connection_near_the_end_is_taken_over() {
    let size = 16 * MB;
    let body = content(size);
    // Her üçüncü bağlantı 512 KB'tan sonra susar (bağlantı açık kalır).
    let lab = start(
        body.clone(),
        Faults {
            rate: 8 * MB,
            stall_every: 3,
            stall_after: 512 * 1024,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-stall");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(lab.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    o.connections = 4;
    o.expected_sha256 = Some(sha(&body));
    let report = o.report.clone();
    let t = Instant::now();
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        download::run(o, None, Arc::new(AtomicBool::new(false))),
    )
    .await
    .expect("susan bağlantı indirmeyi bekletmemeli")
    .expect("indirme");
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    let r = report.lock().unwrap().clone();
    assert!(r.reopened >= 1, "{r:?}");
    let sent = lab.sent.load(Ordering::Relaxed);
    let over = (sent as f64 - size as f64) / size as f64;
    assert!(over <= 0.01, "fazla indirme {over}");
    // 4 × 8 MB/sn ile ~0,5 sn; susanları bekleyen bir indirme 30 sn'yi bulurdu.
    assert!(t.elapsed() < Duration::from_secs(12), "{:?}", t.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn far_slower_connection_is_reopened() {
    let size = 24 * MB;
    let body = content(size);
    let lab = start(
        body.clone(),
        Faults {
            rate: 4 * MB,
            slow_every: 2,
            slow_rate: 96 * 1024,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-slow");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(lab.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    o.connections = 4;
    o.expected_sha256 = Some(sha(&body));
    // İş çalma kapalı: yavaş bağlantının işi bölünerek de bitebilir; burada yeniden açma
    // mekanizması tek başına denenir.
    o.plan.min_steal_eta = f64::INFINITY;
    let report = o.report.clone();
    let out = download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    assert!(report.lock().unwrap().reopened >= 1);
    let sent = lab.sent.load(Ordering::Relaxed);
    assert!((sent as f64 - size as f64) / (size as f64) <= 0.01);
}

#[tokio::test(flavor = "multi_thread")]
async fn retry_after_is_honoured() {
    let body = content(MB);
    let lab = start(
        body.clone(),
        Faults {
            refuse_first: 1,
            retry_after: Some("1".into()),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-retry");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(lab.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    let report = o.report.clone();
    let t = Instant::now();
    download::run(o, None, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    assert!(
        t.elapsed() >= Duration::from_millis(900),
        "{:?}",
        t.elapsed()
    );
    let r = report.lock().unwrap().clone();
    assert!(r.rate_limited);
    assert_eq!(r.retry_after_secs, Some(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn too_long_retry_after_stops_at_once() {
    // Sunucu bir saat beklenmesini istiyor: otomatik deneme yapılmaz, hemen bildirilir.
    let lab = start(
        content(MB),
        Faults {
            refuse_first: 1000,
            retry_after: Some("Wed, 21 Oct 2099 07:28:00 GMT".into()),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-longwait");
    let dir = fixture.path().to_path_buf();
    let mut o = DownloadOptions::new(lab.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    let t = Instant::now();
    let e = download::run(o, None, Arc::default()).await.unwrap_err();
    assert!(
        matches!(
            e,
            DownloadError::RateLimited {
                status: 429,
                wait: Some(_)
            }
        ),
        "{e}"
    );
    assert!(t.elapsed() < Duration::from_secs(1));
    assert_eq!(lab.requests().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn refusing_site_is_rested_before_the_next_download() {
    let lab = start(
        content(MB),
        Faults {
            refuse_first: 1000,
            retry_after: Some("0".into()),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-rest");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let a = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            ..Default::default()
        })
        .unwrap();
    let failed = finished(&mut rx, a.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert!(failed.error.unwrap().contains("429"));
    let host = &m.hosts().unwrap()[0];
    assert!(host.backoff_until.unwrap() > akis_core::state::now_ms() + 20_000);
    assert_eq!(host.backoff_level, 1);

    // Aynı siteden yeni indirme sırada bekler; isteği sunucuya gitmez.
    let before = lab.requests().len();
    let b = m
        .add(AddRequest {
            url: lab.url("b.bin"),
            ..Default::default()
        })
        .unwrap();
    let waiting = until(&mut rx, b.id, &[Status::Queued]).await;
    assert!(waiting.error.unwrap().contains("dinlendiriliyor"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(lab.requests().len(), before);
    assert!(m.pause(b.id));
    assert_eq!(
        until(&mut rx, b.id, &[Status::Paused]).await.status,
        Status::Paused
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_link_waits_and_continues_from_a_verified_new_one() {
    let size = 8 * MB;
    let body = content(size);
    let lab = start(
        body.clone(),
        Faults {
            rate: MB,
            drop_every: 1,
            drop_after: 256 * 1024,
            ..Default::default()
        },
    )
    .await;
    let wrong = start(content(size + 10), Faults::default()).await;
    let page = start(
        body.clone(),
        Faults {
            html: true,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-expired");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("eski.bin"),
            name: Some("dosya.bin".into()),
            connections: Some(2),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    lab.revoke("eski.bin");
    let waiting = finished(&mut rx, rec.id).await;
    assert_eq!(waiting.status, Status::Paused, "{:?}", waiting.error);
    assert!(waiting.needs_link, "{:?}", waiting.error);
    assert!(waiting.error.unwrap().contains("süresi dolmuş"));

    // Başka dosya ve web sayfası reddedilir; kayıt beklemeye devam eder.
    let e = m
        .refresh_link(rec.id, &wrong.url("x.bin"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("boyutu farklı"), "{e}");
    let e = m.refresh_link(rec.id, &page.url("x")).await.unwrap_err();
    assert!(e.to_string().contains("web sayfası"), "{e}");
    assert!(m.store().get(rec.id).unwrap().needs_link);

    let fresh = lab.url("yeni.bin?imza=2");
    m.refresh_link(rec.id, &fresh).await.unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(done.url, fresh);
    assert_eq!(std::fs::read(done.path.unwrap()).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_file_stops_resume_unless_only_mtime_differs_and_that_is_ignored() {
    let size = 8 * MB;
    let body = content(size);
    let slow = Faults {
        rate: MB,
        no_etag: true,
        last_modified: Some("Mon, 01 Jan 2024 00:00:00 GMT".into()),
        ..Default::default()
    };
    let first = start(body.clone(), slow).await;
    let fixture = support::fixture("sites-changed");
    let dir = fixture.path().to_path_buf();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut o = DownloadOptions::new(first.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    o.connections = 2;
    let (progress, mut observed) = tokio::sync::watch::channel(akis_core::Progress::default());
    let pause_after_progress = async {
        // İki doğrulama yoklaması da sunucunun gönderilen bayt sayacına girer.
        // Kalan veri ve yoklamaların toplamını ölçmek için yeterince ilerle.
        if observed
            .wait_for(|p| p.downloaded >= size * 3 / 4)
            .await
            .is_ok()
        {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let (paused, ()) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(
            download::run(o, Some(progress), cancel.clone()),
            pause_after_progress
        )
    })
    .await
    .expect("indirme ilerleyip duraklamalı");
    assert!(matches!(paused, Err(DownloadError::Paused)));

    // Aynı içerik, yeni değişiklik tarihi (ör. sunucuya yeniden yüklenmiş).
    let touched = start(
        body.clone(),
        Faults {
            no_etag: true,
            last_modified: Some("Tue, 02 Jan 2024 00:00:00 GMT".into()),
            ..Default::default()
        },
    )
    .await;
    let mut o = DownloadOptions::new(touched.url("a.bin"), &dir);
    o.allow_insecure_http = true;
    assert!(matches!(
        download::run(o.clone(), None, Arc::default()).await,
        Err(DownloadError::Changed)
    ));
    // Eldeki kısım silinmedi.
    assert!(dir.join("a.bin.akis.part").exists());
    o.ignore_mtime = true;
    o.expected_sha256 = Some(sha(&body));
    let out = download::run(o, None, Arc::default()).await.unwrap();
    assert_eq!(std::fs::read(&out.path).unwrap(), body);
    // Kalanı indirdi, baştan değil.
    assert!(touched.sent.load(Ordering::Relaxed) < size);
}

#[tokio::test(flavor = "multi_thread")]
async fn self_signed_certificate_is_refused_until_its_fingerprint_is_trusted() {
    let body = content(2 * MB);
    let lab = start_tls(body.clone(), Faults::default()).await;
    let fp = sha(&lab.cert_der);
    let url = lab.url("a.bin");
    let fixture = support::fixture("sites-cert");
    let dir = fixture.path().to_path_buf();

    let o = DownloadOptions::new(url.clone(), &dir);
    let e = download::run(o, None, Arc::default()).await.unwrap_err();
    assert!(matches!(e, DownloadError::Unreachable(..)), "{e}");
    assert!(e.to_string().contains("sertifika"), "{e}");

    let c = akis_core::net::certificate(&Default::default(), &url)
        .await
        .unwrap();
    assert!(!c.valid);
    assert_eq!(c.sha256, fp);

    // Başka bir parmak izi işe yaramaz.
    let mut o = DownloadOptions::new(url.clone(), &dir);
    o.trusted_certs = vec!["0".repeat(64)];
    assert!(download::run(o, None, Arc::default()).await.is_err());

    let m = manager(&dir);
    m.trust_certificate("127.0.0.1", &fp.to_uppercase())
        .unwrap();
    assert_eq!(m.site_rules()[0].trusted_certs, std::slice::from_ref(&fp));
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url,
            connections: Some(3),
            expected_sha256: Some(sha(&body)),
            ..Default::default()
        })
        .unwrap();
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_downloads_wait_until_the_queue_starts() {
    let body = content(MB);
    let lab = start(body.clone(), Faults::default()).await;
    let fixture = support::fixture("sites-queue");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            queue: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rec.status, Status::Queued);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(lab.requests().is_empty());
    assert_eq!(m.start_queue(MAIN_QUEUE).unwrap(), 1);
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(m.start_queue(MAIN_QUEUE).unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopped_download_takes_new_settings_when_it_goes_on() {
    let body = content(4 * MB);
    let lab = start(
        body.clone(),
        Faults {
            rate: MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-settings");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            ..Default::default()
        })
        .unwrap();
    assert!(matches!(
        m.update_settings(rec.id, DownloadSettings::default()),
        Err(ManagerError::Busy)
    ));
    tokio::time::sleep(Duration::from_millis(500)).await;
    m.pause(rec.id);
    finished(&mut rx, rec.id).await;
    let before = lab.requests().len();
    let r = m
        .update_settings(
            rec.id,
            DownloadSettings {
                user_agent: Some("Kendi/1".into()),
                headers: vec![("X-Token".into(), "t".into())],
                connections: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(r.connections, 2);
    m.resume(rec.id).unwrap();
    let done = until(&mut rx, rec.id, &[Status::Done, Status::Failed]).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let after: Vec<_> = lab.requests().into_iter().skip(before).collect();
    assert!(!after.is_empty());
    assert!(
        after
            .iter()
            .all(|q| q.header("user-agent") == Some("Kendi/1") && q.header("x-token") == Some("t"))
    );
}

/// F03 / F04: sunucu tarihi açıkken dosyanın tarihi `Last-Modified` olur; işaret kapalıyken
/// karantina yazılmaz, açıkken (varsayılan) yazılır.
#[tokio::test(flavor = "multi_thread")]
async fn server_time_and_origin_mark_follow_preferences() {
    let body = content(64 << 10);
    let lab = start(
        body.clone(),
        Faults {
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".into()),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-times");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let get = async |m: &Arc<Manager>, rx: &mut Receiver<Event>, name: &str| {
        let rec = m
            .add(AddRequest {
                url: lab.url(name),
                ..Default::default()
            })
            .unwrap();
        let done = finished(rx, rec.id).await;
        assert_eq!(done.status, Status::Done, "{:?}", done.error);
        done.path.unwrap()
    };
    let want = std::time::UNIX_EPOCH + Duration::from_secs(1_445_412_480);

    // Varsayılan: tarih indirme anı, işaret var.
    let a = get(&m, &mut rx, "a.bin").await;
    assert_ne!(std::fs::metadata(&a).unwrap().modified().unwrap(), want);
    #[cfg(target_os = "macos")]
    assert!(has_quarantine(&a));

    m.set_preferences(akis_core::Preferences {
        server_time: true,
        mark_origin: false,
        ..m.preferences()
    })
    .unwrap();
    let b = get(&m, &mut rx, "b.bin").await;
    let meta = std::fs::metadata(&b).unwrap();
    assert_eq!(meta.modified().unwrap(), want);
    #[cfg(target_os = "macos")]
    {
        assert_eq!(meta.created().unwrap(), want);
        assert!(!has_quarantine(&b));
    }
}

#[cfg(target_os = "macos")]
fn has_quarantine(p: &std::path::Path) -> bool {
    std::process::Command::new("xattr")
        .args(["-p", "com.apple.quarantine"])
        .arg(p)
        .output()
        .unwrap()
        .status
        .success()
}

/// C02: sonu olmayan akış "durdur ve sakla" ile durunca gelen kısım bitmiş dosya olur
/// (gövde baştan yinelendiği için içerik onun öneki). Boyutu bilinen indirmede komut
/// reddedilir; düz duraklatma akışı duraklatır.
#[tokio::test(flavor = "multi_thread")]
async fn endless_stream_is_stopped_and_kept() {
    let body = content(256 << 10);
    let lab = start(
        body.clone(),
        Faults {
            endless: true,
            rate: 2 * MB,
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("sites-endless");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("radyo.mp3"),
            ..Default::default()
        })
        .unwrap();
    // Yarım MB gelene kadar bekle.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Progress { id, downloaded, .. }) = rx.recv().await
                && id == rec.id
                && downloaded >= 512 << 10
            {
                break;
            }
        }
    })
    .await
    .expect("akış başlamadı");
    assert!(m.stop_and_keep(rec.id));
    let done = finished(&mut rx, rec.id).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    let got = std::fs::read(done.path.unwrap()).unwrap();
    assert!(got.len() >= 512 << 10, "{}", got.len());
    assert_eq!(done.size, Some(got.len() as u64));
    let mut expected = Vec::new();
    while expected.len() < got.len() {
        expected.extend_from_slice(&body);
    }
    assert!(got == expected[..got.len()], "içerik gövdenin öneki değil");

    // Boyutu bilinen indirmede reddedilir.
    let fixed = content(4 * MB);
    let lab2 = start(
        fixed.clone(),
        Faults {
            rate: MB,
            ..Default::default()
        },
    )
    .await;
    let rec2 = m
        .add(AddRequest {
            url: lab2.url("sabit.bin"),
            ..Default::default()
        })
        .unwrap();
    until(&mut rx, rec2.id, &[Status::Running]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!m.stop_and_keep(rec2.id));
    assert!(m.pause(rec2.id));
    let paused = until(&mut rx, rec2.id, &[Status::Paused]).await;
    assert_eq!(paused.status, Status::Paused);
}

/// Aynı klasöre aynı anda başlayan, aynı adı alan (sunucu ad vermiyor: "indirme") üç farklı
/// indirme ayrı geçici dosyaya yazar; üçü de kendi içeriğiyle, ayrı adla biter.
#[tokio::test(flavor = "multi_thread")]
async fn same_name_downloads_at_once_do_not_share_a_part_file() {
    let fixture = support::fixture("sites-samename");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let mut rx = m.subscribe();
    let mut labs = Vec::new();
    let mut pending = std::collections::HashSet::new();
    for i in 0..3u64 {
        let body = content(2 * MB + i * 4096);
        let lab = start(
            body.clone(),
            Faults {
                rate: 4 * MB,
                ..Default::default()
            },
        )
        .await;
        labs.push((lab, body));
    }
    for (lab, body) in &labs {
        let rec = m
            .add(AddRequest {
                url: lab.url(""),
                expected_sha256: Some(sha(body)),
                ..Default::default()
            })
            .unwrap();
        pending.insert(rec.id);
    }
    let mut paths = tokio::time::timeout(Duration::from_secs(60), async {
        let mut paths = Vec::new();
        while !pending.is_empty() {
            if let Event::Updated { record } = rx.recv().await.expect("indirme olayı")
                && matches!(
                    record.status,
                    Status::Done | Status::Failed | Status::Paused
                )
                && pending.remove(&record.id)
            {
                assert_eq!(record.status, Status::Done, "{:?}", record.error);
                paths.push(record.path.unwrap());
            }
        }
        paths
    })
    .await
    .expect("üç indirme de bitmeli");
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 3, "{paths:?}");
}

/// Test için küçük ZIP: `(yol, içerik, deflate mi)`.
fn make_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use std::io::Write;
    let (mut out, mut cd) = (Vec::new(), Vec::new());
    for (path, data, deflate) in files {
        let body = if *deflate {
            let mut e =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        } else {
            data.to_vec()
        };
        let crc = crc32fast::hash(data);
        let method: u16 = if *deflate { 8 } else { 0 };
        let offset = out.len() as u32;
        let common = |v: &mut Vec<u8>| {
            v.extend(0u16.to_le_bytes()); // bayrak
            v.extend(method.to_le_bytes());
            v.extend([0u8; 4]); // saat, tarih
            v.extend(crc.to_le_bytes());
            v.extend((body.len() as u32).to_le_bytes());
            v.extend((data.len() as u32).to_le_bytes());
            v.extend((path.len() as u16).to_le_bytes());
        };
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(20u16.to_le_bytes());
        common(&mut out);
        out.extend(3u16.to_le_bytes()); // yerel ek alan, merkezdekinden farklı uzunlukta
        out.extend(path.as_bytes());
        out.extend([0u8; 3]);
        out.extend(&body);
        cd.extend(0x0201_4b50u32.to_le_bytes());
        cd.extend([20u8, 0, 20, 0]);
        common(&mut cd);
        cd.extend([0u8; 12]); // ek alan, yorum, disk, öznitelikler
        cd.extend(offset.to_le_bytes());
        cd.extend(path.as_bytes());
    }
    let cd_off = out.len() as u32;
    out.extend(&cd);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((cd.len() as u32).to_le_bytes());
    out.extend(cd_off.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

#[tokio::test]
async fn zip_preview_lists_and_extracts_only_chosen_files() {
    let big = content(3 * MB);
    let text = b"merhaba arsiv ".repeat(5000);
    let mut zip = make_zip(&[
        ("belgeler/", b"", false),
        ("belgeler/not.txt", &text, true),
        ("veri/buyuk.bin", &big, false),
        ("../kacak.txt", b"dikkat", true),
    ]);
    let lab = start(zip.clone(), Faults::default()).await;
    let fixture = support::fixture("sites-zip");
    let dir = fixture.path().to_path_buf();
    let m = manager(&dir);
    let url = lab.url("arsiv.zip");

    let list = m.zip_list(&url).await.unwrap();
    assert_eq!(list.size, zip.len() as u64);
    let names: Vec<_> = list.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        names,
        [
            "belgeler/",
            "belgeler/not.txt",
            "veri/buyuk.bin",
            "../kacak.txt"
        ]
    );
    assert!(list.entries[0].dir && !list.entries[0].supported);
    assert_eq!(list.entries[1].size, text.len() as u64);
    assert!(list.entries[1].compressed < list.entries[1].size);
    // Liste okunurken arşivin büyük kısmı istenmedi.
    let asked: u64 = lab
        .requests()
        .iter()
        .filter_map(|r| r.header("range"))
        .filter_map(|v| {
            let (a, b) = v.strip_prefix("bytes=")?.split_once('-')?;
            Some(b.parse::<u64>().ok()? - a.parse::<u64>().ok()? + 1)
        })
        .sum();
    assert!(asked < 200 << 10, "liste için {asked} bayt istendi");

    let got = m
        .zip_extract(&url, &[1, 3], None, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(std::fs::read(dir.join("not.txt")).unwrap(), text);
    // Arşivdeki `../` klasör dışına çıkamaz.
    assert_eq!(got[1].path, dir.join("kacak.txt"));
    assert_eq!(std::fs::read(&got[1].path).unwrap(), b"dikkat");
    assert!(!dir.join("buyuk.bin").exists());

    // Bozuk veri: CRC tutmaz, yarım dosya kalmaz.
    let start_of_big = zip
        .windows(14)
        .position(|w| w == b"veri/buyuk.bin")
        .unwrap()
        + "veri/buyuk.bin".len()
        + 3;
    zip[start_of_big + 1000] ^= 0xFF;
    let bad = start(zip, Faults::default()).await;
    let err = m
        .zip_extract(&bad.url("arsiv.zip"), &[2], None, &|_, _| {})
        .await
        .unwrap_err();
    assert!(err.to_string().contains("CRC-32"), "{err}");
    assert!(!dir.join("buyuk.bin").exists());
    assert!(std::fs::read_dir(&dir).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".akis.part")
    }));
    // Vazgeçilince yarım dosya kalmaz.
    let slow = start(
        make_zip(&[("yavas.bin", &content(2 * MB), false)]),
        Faults {
            rate: 256 << 10,
            ..Default::default()
        },
    )
    .await;
    let (m2, slow_url) = (m.clone(), slow.url("yavas.zip"));
    let job = tokio::spawn(async move { m2.zip_extract(&slow_url, &[0], None, &|_, _| {}).await });
    tokio::time::sleep(Duration::from_millis(800)).await;
    m.cancel_zip();
    let err = job.await.unwrap().unwrap_err();
    assert!(
        matches!(err, ManagerError::Download(DownloadError::Paused)),
        "{err}"
    );
    assert!(std::fs::read_dir(&dir).unwrap().all(|e| {
        let n = e.unwrap().file_name().to_string_lossy().into_owned();
        n != "yavas.bin" && !n.ends_with(".akis.part")
    }));
    // Aralık desteklemeyen sunucu: açık bir hata, indirme yok.
    let plain = start(
        make_zip(&[("a.txt", b"a", false)]),
        Faults {
            ignore_ranges: true,
            ..Default::default()
        },
    )
    .await;
    let err = m.zip_list(&plain.url("a.zip")).await.unwrap_err();
    assert!(err.to_string().contains("aralık"), "{err}");
}
