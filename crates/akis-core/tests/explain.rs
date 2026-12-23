//! Hata açıklayıcı ve "Neden indiremiyorum?" teşhisi (§13 madde 10). Hepsi yerel test
//! sunucusuna karşı; internete istek gitmez.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::explain::{Code, Fix, explain};
use akis_core::manager::{Step, StepState};
use akis_core::{AddRequest, Event, Manager, NetworkConfig, Proxy, Record, Status, Store};
use akis_lab::{Faults, content, start, start_tls};
use tokio::sync::broadcast::Receiver;

mod support;

fn manager(dir: &std::path::Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m
}

async fn until(rx: &mut Receiver<Event>, id: i64, want: &[Status]) -> Record {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
                && want.contains(&record.status)
            {
                return record;
            }
        }
    })
    .await
    .expect("beklenen durum gelmedi")
}

/// Adımların son hâlleri, sırayla.
async fn diagnose(m: &Manager, url: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    m.diagnose(url, &mut |s: Step| {
        if s.state != StepState::Running {
            steps.push(s);
        }
    })
    .await;
    steps
}

fn state(steps: &[Step], id: &str) -> StepState {
    steps
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("{id} adımı yok: {steps:?}"))
        .state
}

#[tokio::test(flavor = "multi_thread")]
async fn failure_keeps_its_code_and_success_clears_it() {
    let lab = start(
        content(10_000),
        Faults {
            require_auth: Some("Basic eDp5".into()),
            ..Default::default()
        },
    )
    .await;
    let fixture = support::fixture("explain-code");
    let m = manager(fixture.path());
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url: lab.url("a.bin"),
            ..Default::default()
        })
        .unwrap();
    let failed = until(&mut rx, rec.id, &[Status::Failed, Status::Done]).await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.error_code, Some(Code::Auth), "{:?}", failed.error);
    // Kod yeniden açılışta da okunur ve açıklaması giriş önerir.
    let stored = m.store().get(rec.id).unwrap();
    assert_eq!(stored.error_code, Some(Code::Auth));
    assert_eq!(explain(Code::Auth).fixes[0].kind, Fix::SignIn);

    // Bilgi iletisi (ör. durum değişikliği) kodu siler.
    m.store()
        .set_status(rec.id, Status::Paused, Some("bilgi"))
        .unwrap();
    assert_eq!(m.store().get(rec.id).unwrap().error_code, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn diagnosis_of_a_working_link_passes_every_step() {
    let lab = start(content(5_000), Faults::default()).await;
    let fixture = support::fixture("explain-ok");
    let m = manager(fixture.path());
    let steps = diagnose(&m, &lab.url("a.bin")).await;
    assert_eq!(steps.len(), 8, "{steps:?}");
    assert_eq!(state(&steps, "route"), StepState::Skip); // yerel adres
    assert_eq!(state(&steps, "dns"), StepState::Skip); // IP
    assert_eq!(state(&steps, "connect"), StepState::Ok);
    assert_eq!(state(&steps, "tls"), StepState::Warn); // şifresiz
    assert_eq!(state(&steps, "http"), StepState::Ok, "{steps:?}");
    let http = steps.iter().find(|s| s.id == "http").unwrap();
    assert!(http.detail.contains("5,0 KB"), "{}", http.detail);
}

#[tokio::test(flavor = "multi_thread")]
async fn diagnosis_names_the_failing_step_and_its_fix() {
    let fixture = support::fixture("explain-fail");
    let m = manager(fixture.path());

    // Kapalı kapı: TCP adımı reddedilir, sonrakiler atlanır.
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let steps = diagnose(&m, &format!("http://127.0.0.1:{closed}/a")).await;
    assert_eq!(state(&steps, "connect"), StepState::Fail);
    assert_eq!(
        steps
            .iter()
            .find(|s| s.id == "connect")
            .unwrap()
            .fix
            .as_ref()
            .map(|f| f.kind),
        Some(Fix::Retry)
    );
    assert_eq!(state(&steps, "http"), StepState::Skip);

    // Giriş isteyen sunucu: yanıt adımı giriş önerir.
    let lab = start(
        content(100),
        Faults {
            require_auth: Some("Basic eDp5".into()),
            ..Default::default()
        },
    )
    .await;
    let steps = diagnose(&m, &lab.url("a")).await;
    let http = steps.iter().find(|s| s.id == "http").unwrap();
    assert_eq!(http.state, StepState::Fail);
    assert_eq!(http.fix.as_ref().map(|f| f.kind), Some(Fix::SignIn));

    // Dosya yerine web sayfası.
    let html = start(
        content(100),
        Faults {
            html: true,
            ..Default::default()
        },
    )
    .await;
    let steps = diagnose(&m, &html.url("a")).await;
    assert_eq!(state(&steps, "http"), StepState::Warn);

    // Onaysız kendi imzalı sertifika: güvenli bağlantı adımı sertifikayı gösterir.
    let tls = start_tls(content(100), Faults::default()).await;
    let steps = diagnose(&m, &tls.url("a")).await;
    let t = steps.iter().find(|s| s.id == "tls").unwrap();
    assert_eq!(t.state, StepState::Fail, "{steps:?}");
    assert_eq!(t.fix.as_ref().map(|f| f.kind), Some(Fix::Certificate));
    assert_eq!(state(&steps, "http"), StepState::Skip);
}

#[tokio::test(flavor = "multi_thread")]
async fn diagnosis_stops_at_a_dead_proxy() {
    let fixture = support::fixture("explain-proxy");
    let m = manager(fixture.path());
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    m.set_network(NetworkConfig {
        proxy: Proxy::Manual {
            url: format!("socks5h://127.0.0.1:{closed}"),
        },
        ..Default::default()
    })
    .unwrap();
    let steps = diagnose(&m, "https://example.invalid/a").await;
    let p = steps.iter().find(|s| s.id == "proxy").unwrap();
    assert_eq!(p.state, StepState::Fail, "{steps:?}");
    assert_eq!(p.fix.as_ref().map(|f| f.kind), Some(Fix::NetworkSettings));
    // Proxy'den sonra hiçbir şey denenmez (internete istek gitmez).
    for id in ["dns", "connect", "tls", "http"] {
        assert_eq!(state(&steps, id), StepState::Skip, "{id}");
    }
}
