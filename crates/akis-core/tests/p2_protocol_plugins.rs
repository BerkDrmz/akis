//! §13 #1 (HTTP/2 & Alt-Svc h3/h2 protokol öğrenme ve zarif geri düşme) ve
//! §13 #29 (WASM ikili doğrulama, Ed25519 imzalı katalog, yetenek sandbox'ı, sabitleme/geri alma).

use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::plugins::{
    enforce_http_capability, reference_plugins, resolve_ipfs_reference, sign_plugin_manifest,
    verify_signed_plugin,
};
use akis_core::manager::protocol_cache::{HttpProtocol, parse_alt_svc};
use akis_core::{Manager, Store};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-p2-protoplug-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn p0_alt_svc_protocol_learning_and_h3_downgrade() {
    let dir = tmp_dir("altsvc");
    let entries = parse_alt_svc(r#"h3=":443"; ma=86400, h2="cdn2.example:8443"; ma=3600"#);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].alpn, "h3");
    assert_eq!(entries[0].port, 443);
    assert_eq!(entries[0].max_age_secs, 86400);
    assert_eq!(entries[1].host.as_deref(), Some("cdn2.example"));
    assert_eq!(entries[1].port, 8443);
    assert!(parse_alt_svc("clear").is_empty());

    // Canlı HTTP sunucusuyla `Alt-Svc` yoklama ve h3 başarısızlığında geri düşme.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b).await;
            let _ = s
                .write_all(
                    b"HTTP/1.1 200 OK\r\nAlt-Svc: h3=\":443\"; ma=600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    });

    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    let prof = mgr
        .probe_host_protocol(&format!("http://{addr}/file.bin"))
        .await
        .unwrap();
    assert_eq!(prof.negotiated, HttpProtocol::Http1);
    assert_eq!(prof.preferred, HttpProtocol::Http3);
    assert_eq!(prof.alt_svc.len(), 1);

    let downgraded = mgr.record_h3_failure("127.0.0.1").unwrap().unwrap();
    assert_eq!(downgraded.preferred, HttpProtocol::Http1);
    assert_eq!(downgraded.h3_failures, 1);

    // Canlı HTTP indirme sırasında gelen `Alt-Svc` başlığı Manager::learn tarafından otomatik öğrenilir!
    let dl_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dl_addr = dl_listener.local_addr().unwrap();
    let payload = b"hello-alt-svc-payload";
    tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut s, _)) = dl_listener.accept().await else {
                break;
            };
            let mut b = [0u8; 2048];
            let _ = s.read(&mut b).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAlt-Svc: h3=\":443\"; ma=7200, h2=\":443\"; ma=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = s.write_all(hdr.as_bytes()).await;
            let _ = s.write_all(payload).await;
        }
    });
    let mgr2 = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    mgr2.allow_insecure_http
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let rec = mgr2
        .add(akis_core::AddRequest {
            url: format!("http://{dl_addr}/auto.bin"),
            dir: Some(dir.clone()),
            ..Default::default()
        })
        .unwrap();
    let mut ok = false;
    for _ in 0..80 {
        if mgr2
            .list()
            .unwrap()
            .into_iter()
            .any(|cur| cur.id == rec.id && cur.status == akis_core::Status::Done)
        {
            ok = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(ok, "indirme tamamlanmalı");
    let learned = mgr2.host_protocols();
    let auto_prof = learned.get("127.0.0.1").expect("Alt-Svc otomatik kaydedilmeli");
    assert_eq!(auto_prof.preferred, HttpProtocol::Http3);
    assert_eq!(auto_prof.alt_svc.len(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p2_wasm_signed_catalog_capabilities_pinning_and_rollback() {
    let dir = tmp_dir("plugins");
    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();

    // Ed25519 katalog imzalayıcı anahtarı üret.
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let trusted = vec![hex::encode(kp.public_key().as_ref())];

    // 3 referans eklenti (IPFS site çözücü, medya etiketleyici, Matrix bildirim kanalı).
    let refs = reference_plugins();
    assert_eq!(refs.len(), 3);

    for (manifest, wasm) in &refs {
        let env = sign_plugin_manifest(manifest.clone(), &kp).unwrap();
        let installed = mgr.install_signed_plugin(&env, wasm, &trusted).unwrap();
        assert!(installed.enabled);
    }
    assert_eq!(mgr.installed_plugins().len(), 3);

    // Kurcalanmış WASM ikilisi reddedilir!
    let (mut m0, mut bad_wasm) = refs[0].clone();
    bad_wasm.push(0x00);
    let env0 = sign_plugin_manifest(m0.clone(), &kp).unwrap();
    assert!(verify_signed_plugin(&env0, &bad_wasm, &trusted).is_err());

    // Güvenilmeyen imzacı reddedilir!
    assert!(verify_signed_plugin(&env0, &refs[0].1, &["00".repeat(32)]).is_err());

    // Yetenek tabanlı HTTP sandbox denetimi (ipfs.io & *.dweb.link izinli; başka site veya localhost reddedilir!).
    assert!(enforce_http_capability(&m0, "https://ipfs.io/ipfs/QmExample12345").is_ok());
    assert!(enforce_http_capability(&m0, "https://bafy.ipfs.dweb.link/a.bin").is_ok());
    assert!(enforce_http_capability(&m0, "https://evil.example/steal").is_err());
    assert!(enforce_http_capability(&m0, "https://127.0.0.1/secret").is_err());
    assert!(enforce_http_capability(&m0, "http://ipfs.io/plain").is_err());

    // IPFS örnek çözücü.
    assert_eq!(
        resolve_ipfs_reference("ipfs://QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG/readme", "https://ipfs.io").unwrap(),
        "https://ipfs.io/ipfs/QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG/readme"
    );

    // Sürüm güncelleme, sabitleme ve geri alma (rollback).
    m0.version = "1.1.0".into();
    let env_v11 = sign_plugin_manifest(m0.clone(), &kp).unwrap();
    let upd = mgr
        .install_signed_plugin(&env_v11, &refs[0].1, &trusted)
        .unwrap();
    assert_eq!(upd.manifest.version, "1.1.0");
    assert_eq!(
        upd.previous_manifest.as_ref().map(|p| p.version.as_str()),
        Some("1.0.0")
    );

    // 1.1.0 sürümüne sabitle → 1.2.0 kurulumu engellenir!
    mgr.pin_plugin_version(&m0.id, Some("1.1.0".into())).unwrap();
    let mut m_v12 = m0.clone();
    m_v12.version = "1.2.0".into();
    let env_v12 = sign_plugin_manifest(m_v12, &kp).unwrap();
    assert!(mgr.install_signed_plugin(&env_v12, &refs[0].1, &trusted).is_err());

    // Önceki sürüme geri al (rollback → 1.0.0).
    let rolled = mgr.rollback_plugin(&m0.id).unwrap();
    assert_eq!(rolled.manifest.version, "1.0.0");

    let _ = fs::remove_dir_all(&dir);
}
