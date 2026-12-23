//! Bağlantı toplayıcı, indirmeyle aynı site kurallarını kullanır: siteye özel güvenilen
//! sertifika, siteye özel şifresiz HTTP izni ve kayıtlı giriş (yalnızca 127.0.0.1).

use std::sync::Arc;

use akis_core::manager::grabber::{GrabOptions, LinkStatus};
use akis_core::secrets::{MemoryStore, basic_auth};
use akis_core::{Manager, Store};
use akis_lab::{Faults, Lab, content, start, start_tls};
use sha2::{Digest, Sha256};

const MULTISTATUS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
<D:response><D:href>/paylasim/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/paylasim/rapor.pdf</D:href><D:propstat><D:prop><D:resourcetype/><D:getcontentlength>12</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
</D:multistatus>"#;

fn manager() -> (Arc<Manager>, tempfile::TempDir) {
    let dir = tempfile::Builder::new()
        .prefix("akis-grabkural-")
        .tempdir()
        .unwrap();
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        dir.path().to_path_buf(),
    )
    .unwrap();
    m.set_secret_store(Arc::new(MemoryStore::default()));
    (m, dir)
}

fn trust(m: &Manager, lab: &Lab) {
    m.trust_certificate("127.0.0.1", &hex::encode(Sha256::digest(&lab.cert_der)))
        .unwrap();
}

fn with_login() -> Faults {
    Faults {
        require_auth: Some(basic_auth("ayse", "gizli")),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn webdav_folder_uses_the_trusted_certificate() {
    let lab = start_tls(MULTISTATUS.as_bytes().to_vec(), with_login()).await;
    let (m, _dir) = manager();
    let url = lab
        .url("paylasim/")
        .replace("https://", "davs://ayse:gizli@");

    let err = m
        .grab_links(&url, GrabOptions::default())
        .await
        .expect_err("güvenilmeyen sertifika reddedilir")
        .to_string();
    assert!(err.contains("sertifika"), "neden söylenir: {err}");

    trust(&m, &lab);
    let res = m.grab_links(&url, GrabOptions::default()).await.unwrap();
    let names: Vec<_> = res
        .packages
        .iter()
        .flat_map(|p| p.items.iter().map(|i| i.name.clone()))
        .collect();
    assert_eq!(names, ["rapor.pdf"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn webdav_wrong_password_is_explained() {
    let lab = start_tls(MULTISTATUS.as_bytes().to_vec(), with_login()).await;
    let (m, _dir) = manager();
    trust(&m, &lab);
    let url = lab
        .url("paylasim/")
        .replace("https://", "davs://ayse:yanlis@");
    let err = m
        .grab_links(&url, GrabOptions::default())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("parola"), "{err}");
    assert!(!err.contains("yanlis"), "parola iletiye girmez: {err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn page_and_link_check_use_the_trusted_certificate_and_login() {
    let lab = start_tls(content(5_000), with_login()).await;
    let (m, _dir) = manager();
    let url = lab.url("dosya.bin");

    let before = m.check_grab_links(vec![url.clone()]).await;
    assert_eq!(before[&url].status, LinkStatus::Unchecked);

    trust(&m, &lab);
    let no_login = m.check_grab_links(vec![url.clone()]).await;
    assert_eq!(no_login[&url].status, LinkStatus::LoginRequired);

    m.save_login(&url, "ayse", "gizli").unwrap();
    let ok = m.check_grab_links(vec![url.clone()]).await;
    assert_eq!(ok[&url].status, LinkStatus::Online);
    m.grab_links(&url, GrabOptions::default()).await.unwrap();
    // Sayfa isteği de kayıtlı girişle gitti.
    assert!(
        lab.requests
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .header("authorization")
            .is_some()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn page_and_link_check_use_the_site_http_permission() {
    let target = start(content(5_000), Faults::default()).await;
    let root = target.url("").trim_end_matches('/').to_string();
    let lab = start(
        content(5_000),
        Faults {
            redirect_to: Some(root),
            ..Default::default()
        },
    )
    .await;
    let (m, _dir) = manager();
    // Şifresiz adrese yönlendirme izinsiz izlenmez.
    let url = lab.url("go/dosya.bin");
    assert!(m.grab_links(&url, GrabOptions::default()).await.is_err());

    // Genel ayar kapalı kalır, yalnızca bu siteye izin verilir.
    m.allow_http_site("127.0.0.1").unwrap();
    m.grab_links(&url, GrabOptions::default()).await.unwrap();
    let ok = m.check_grab_links(vec![url.clone()]).await;
    assert_eq!(ok[&url].status, LinkStatus::Online);
}

/// Kurallar adres adres çözülür: bir sitenin girişi ve güvenilen sertifikası, aynı denetimdeki
/// başka siteye uygulanmaz.
#[tokio::test(flavor = "multi_thread")]
async fn link_check_keeps_each_site_apart() {
    let a = start_tls(content(5_000), with_login()).await;
    let b = start_tls(content(5_000), Faults::default()).await;
    let (m, _dir) = manager();
    trust(&m, &a);
    let url_a = a.url("a.bin");
    let url_b = b.url("b.bin").replace("127.0.0.1", "localhost");
    m.save_login(&url_a, "ayse", "gizli").unwrap();

    let got = m.check_grab_links(vec![url_a.clone(), url_b.clone()]).await;
    assert_eq!(got[&url_a].status, LinkStatus::Online);
    assert_eq!(
        got[&url_b].status,
        LinkStatus::Unchecked,
        "sertifikasına güvenilmeyen site"
    );

    // İkinci siteye de güvenilince istek gider ama ilk sitenin girişini taşımaz.
    m.trust_certificate("localhost", &hex::encode(Sha256::digest(&b.cert_der)))
        .unwrap();
    let got = m.check_grab_links(vec![url_a, url_b.clone()]).await;
    assert_eq!(got[&url_b].status, LinkStatus::Online);
    assert_no_login(&b);
}

/// Başka sunucuya yönlendirmede kayıtlı giriş gitmez (sayfa taraması ve denetim).
#[tokio::test(flavor = "multi_thread")]
async fn login_does_not_follow_a_redirect_to_another_server() {
    let target = start_tls(content(5_000), Faults::default()).await;
    let root = target.url("").trim_end_matches('/').to_string();
    let lab = start_tls(
        content(5_000),
        Faults {
            redirect_to: Some(root),
            ..Default::default()
        },
    )
    .await;
    let (m, _dir) = manager();
    trust(&m, &lab);
    trust(&m, &target);
    let url = lab.url("go/dosya.bin");
    m.save_login(&url, "ayse", "gizli").unwrap();

    m.grab_links(&url, GrabOptions::default()).await.unwrap();
    let got = m.check_grab_links(vec![url.clone()]).await;
    assert_eq!(got[&url].status, LinkStatus::Online);
    assert!(
        lab.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.header("authorization").is_some()),
        "asıl siteye girişle gidildi"
    );
    assert_no_login(&target);
}

fn assert_no_login(lab: &Lab) {
    let reqs = lab.requests.lock().unwrap();
    assert!(!reqs.is_empty(), "istek ulaştı");
    assert!(
        reqs.iter().all(|r| r.header("authorization").is_none()),
        "giriş başka sunucuya gitti"
    );
}
