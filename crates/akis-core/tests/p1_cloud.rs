//! #16: WebDAV (`dav://`, `davs://`) ve S3 (`s3://`) adresleri gerçek indirme yolundan iner.
//! Yerel test sunucusuna karşı; parolalar ve S3 gizli anahtarı bellekteki depoda.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use akis_core::manager::cloud::S3Profile;
use akis_core::manager::protocols::{S3Config, parse_webdav_multistatus, presign_s3_get};
use akis_core::secrets::MemoryStore;
use akis_core::{AddRequest, Event, Manager, Record, Status, Store};
use akis_lab::{Faults, content, start, start_tls};
use sha2::{Digest, Sha256};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-cloud-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn manager(dir: &std::path::Path) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.to_path_buf()).unwrap();
    m.set_secret_store(Arc::new(MemoryStore::default()));
    m
}

async fn add_and_wait(m: &Arc<Manager>, url: String) -> (Record, Record) {
    let mut rx = m.subscribe();
    let rec = m
        .add(AddRequest {
            url,
            ..Default::default()
        })
        .expect("ekleme");
    let done = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == rec.id
                && matches!(record.status, Status::Done | Status::Failed)
            {
                return record;
            }
        }
    })
    .await
    .expect("zaman aşımı");
    (rec, done)
}

#[tokio::test(flavor = "multi_thread")]
async fn davs_link_downloads_with_password_kept_out_of_the_list() {
    let body = content(400_000);
    let lab = start_tls(
        body.clone(),
        Faults {
            require_auth: Some(akis_core::secrets::basic_auth("ayse", "p@ss:w0rd")),
            ..Default::default()
        },
    )
    .await;
    let d = dir("davs");
    let m = manager(&d);
    m.trust_certificate("127.0.0.1", &hex::encode(Sha256::digest(&lab.cert_der)))
        .unwrap();
    let url = lab
        .url("paylasim/rapor.bin")
        .replace("https://", "davs://ayse:p%40ss%3Aw0rd@");
    let (rec, done) = add_and_wait(&m, url).await;
    assert!(rec.url.starts_with("https://127.0.0.1:"), "{}", rec.url);
    assert!(
        !rec.url.contains("w0rd") && !rec.url.contains("ayse"),
        "{}",
        rec.url
    );
    assert_eq!(m.login_for(&rec.url).as_deref(), Some("ayse"));
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(d.join("rapor.bin")).unwrap(), body);
    // Sunucu kimliksiz isteği reddeder; her istek Authorization taşıdı.
    assert!(
        lab.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.header("authorization").is_some())
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test(flavor = "multi_thread")]
async fn dav_link_over_plain_http_refuses_password() {
    let lab = start(content(10), Faults::default()).await;
    let d = dir("dav");
    let m = manager(&d);
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    let url = lab.url("a.bin").replace("http://", "dav://ali:gizli@");
    let e = m
        .add(AddRequest {
            url,
            ..Default::default()
        })
        .unwrap_err();
    assert!(e.to_string().contains("şifresiz HTTP"), "{e}");
    // Parolasız dav:// düz HTTP gibi (şifresiz HTTP izniyle) iner.
    let (rec, done) =
        add_and_wait(&m, lab.url("Rapor%202026.bin").replace("http://", "dav://")).await;
    assert!(rec.url.starts_with("http://"));
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert!(d.join("Rapor 2026.bin").exists(), "dosya adı çözülmüş");
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_link_downloads_through_fresh_presigned_url() {
    let body = content(700_000);
    let lab = start(body.clone(), Faults::default()).await;
    let d = dir("s3");
    let m = manager(&d);
    m.allow_insecure_http.store(true, Ordering::Relaxed);

    // Profil yokken anlaşılır hata.
    let e = m
        .add(AddRequest {
            url: "s3://kova/klasor/veri dosyasi.bin".into(),
            ..Default::default()
        })
        .unwrap_err();
    assert!(e.to_string().contains("S3 profili"), "{e}");

    let endpoint = format!("http://{}", lab.addr);
    // Uzak düz HTTP uç noktası reddedilir; yalnızca bu bilgisayar.
    assert!(
        m.set_s3_profile(
            S3Profile {
                endpoint: "http://s3.example.com".into(),
                region: "us-east-1".into(),
                access_key: "AKIDTEST".into(),
                path_style: true,
            },
            Some("gizli")
        )
        .is_err()
    );
    m.set_s3_profile(
        S3Profile {
            endpoint: endpoint.clone(),
            region: "eu-central-1".into(),
            access_key: "AKIDTEST".into(),
            path_style: true,
        },
        Some("cok-gizli-anahtar"),
    )
    .unwrap();
    let raw = "s3://kova/klasor/veri dosyasi.bin";
    let (rec, done) = add_and_wait(&m, raw.into()).await;
    assert!(
        rec.url.starts_with("s3://kova/"),
        "kayıtta imzalı adres yok: {}",
        rec.url
    );
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(done.url, rec.url);
    assert_eq!(
        std::fs::read(d.join("veri dosyasi.bin")).unwrap(),
        body,
        "ad anahtarın son parçası"
    );

    // Sunucuya gelen her istek geçerli bir SigV4 imzası taşır (aynı tarihle yeniden hesaplanır).
    let reqs = lab.requests.lock().unwrap().clone();
    assert!(!reqs.is_empty());
    for r in &reqs {
        let (path, query) = r.path.split_once('?').expect("imzalı sorgu");
        assert_eq!(path, "/kova/klasor/veri%20dosyasi.bin");
        let q: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let get = |k: &str| {
            q.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        assert!(get("X-Amz-Credential").starts_with("AKIDTEST/"));
        assert!(
            r.header("authorization").is_none(),
            "imzalı adrese başlık eklenmez"
        );
        let cfg = S3Config {
            endpoint: endpoint.clone(),
            region: "eu-central-1".into(),
            bucket: "kova".into(),
            access_key: "AKIDTEST".into(),
            secret_key: "cok-gizli-anahtar".into(),
            session_token: None,
            path_style: true,
        };
        let want = presign_s3_get(
            &cfg,
            "klasor/veri dosyasi.bin",
            get("X-Amz-Expires").parse().unwrap(),
            &get("X-Amz-Date"),
        )
        .unwrap();
        assert!(
            want.ends_with(&format!("X-Amz-Signature={}", get("X-Amz-Signature"))),
            "imza uyuşmuyor"
        );
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// AWS'nin belgelediği imzalı adres örneği (sigv4-query-string-auth): bağımsız doğrulama.
#[test]
fn presigned_url_matches_aws_documented_example() {
    let cfg = S3Config {
        endpoint: "https://s3.amazonaws.com".into(),
        region: "us-east-1".into(),
        bucket: "examplebucket".into(),
        access_key: "AKIAIOSFODNN7EXAMPLE".into(),
        secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        session_token: None,
        path_style: false,
    };
    let u = presign_s3_get(&cfg, "test.txt", 86400, "20130524T000000Z").unwrap();
    assert!(
        u.starts_with("https://examplebucket.s3.amazonaws.com/test.txt?"),
        "{u}"
    );
    assert!(
        u.ends_with(
            "X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        ),
        "{u}"
    );
}

/// Uç noktanın yol öneki (ters vekil arkasındaki MinIO / Ceph) korunur; imza da onu kapsar.
#[test]
fn s3_endpoint_path_prefix_is_kept() {
    let cfg = |endpoint: &str, path_style| S3Config {
        endpoint: endpoint.into(),
        region: "us-east-1".into(),
        bucket: "kova".into(),
        access_key: "AKIDTEST".into(),
        secret_key: "gizli".into(),
        session_token: None,
        path_style,
    };
    let at = "20261216T120000Z";
    let p = presign_s3_get(&cfg("https://depo.ornek/s3/", true), "a b.bin", 60, at).unwrap();
    assert!(
        p.starts_with("https://depo.ornek/s3/kova/a%20b.bin?"),
        "{p}"
    );
    let v = presign_s3_get(&cfg("https://s3.ornek/onek", false), "a b.bin", 60, at).unwrap();
    assert!(
        v.starts_with("https://kova.s3.ornek/onek/a%20b.bin?"),
        "{v}"
    );
    // Önek imzaya girer: öneksiz adresin imzası farklıdır.
    let plain = presign_s3_get(&cfg("https://depo.ornek", true), "a b.bin", 60, at).unwrap();
    let sig = |u: &str| u.rsplit_once("X-Amz-Signature=").unwrap().1.to_string();
    assert_ne!(sig(&p), sig(&plain));
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_endpoint_with_path_prefix_downloads() {
    let body = content(50_000);
    let lab = start(body.clone(), Faults::default()).await;
    let d = dir("s3-onek");
    let m = manager(&d);
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    m.set_s3_profile(
        S3Profile {
            endpoint: format!("http://{}/depo/", lab.addr),
            region: "eu-central-1".into(),
            access_key: "AKIDTEST".into(),
            path_style: true,
        },
        Some("gizli"),
    )
    .unwrap();
    let (_, done) = add_and_wait(&m, "s3://kova/yedek/arşiv.bin".into()).await;
    assert_eq!(done.status, Status::Done, "{:?}", done.error);
    assert_eq!(std::fs::read(d.join("arşiv.bin")).unwrap(), body);
    for r in lab.requests.lock().unwrap().iter() {
        assert!(
            r.path.starts_with("/depo/kova/yedek/ar%C5%9Fiv.bin?"),
            "{}",
            r.path
        );
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// WebDAV listesinde `displayname` yoksa ad adresten gelir; yüzde kodu çözülür.
#[test]
fn webdav_names_are_decoded() {
    let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/dosyalar/Rapor%202026%20%C3%B6zet.pdf</d:href>
    <d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength></d:prop></d:propstat></d:response>
  <d:response><d:href>/dosyalar/Yeni%20Kl%C3%A2s%C3%B6r/</d:href>
    <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
  <d:response><d:href>/dosyalar/b.txt</d:href>
    <d:propstat><d:prop><d:displayname>Görünen Ad.txt</d:displayname></d:prop></d:propstat></d:response>
</d:multistatus>"#;
    let e = parse_webdav_multistatus(xml, "https://dav.ornek/dosyalar/");
    let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        ["Rapor 2026 özet.pdf", "Yeni Klâsör", "Görünen Ad.txt"]
    );
    assert!(e[1].is_dir);
    assert_eq!(
        e[0].url,
        "https://dav.ornek/dosyalar/Rapor%202026%20%C3%B6zet.pdf"
    );
}

#[test]
fn scp_and_smb_links_explain_what_to_do() {
    // sftp:// artık iner (tests/sftp_local.rs); scp:// için sftp:// önerilir.
    let d = dir("sftp");
    let m = manager(&d);
    for (url, want) in [
        ("scp://sunucu/dosya.bin", "sftp://"),
        ("smb://sunucu/paylasim/dosya.bin", "SMB"),
    ] {
        let e = m
            .add(AddRequest {
                url: url.into(),
                ..Default::default()
            })
            .unwrap_err();
        assert!(e.to_string().contains(want), "{e}");
    }
    let _ = std::fs::remove_dir_all(&d);
}
