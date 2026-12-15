//! M6 (N01–N03) uzaktan kontrol ve Cihaza Gönder entegrasyon testleri:
//! - LAN IP kısıtlaması (WAN reddi)
//! - Çapraz köken web sayfası 403 engeli
//! - 6 haneli tek kullanımlık kod + QR URI + parmak izi
//! - Eşleşme kaldırma ve `/api/forget-self` ile anında 401 iptali
//! - 4 MiB parçalı, kaldığı yerden devam eden ve SHA-256 doğrulamalı `/api/file` aktarımı

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::manager::remote::{SEND_CHUNK_BYTES, is_lan_ip};
use akis_core::{Manager, Store};
use sha2::{Digest as _, Sha256};

#[tokio::test]
async fn n01_n03_remote_pairing_lan_origin_revocation_and_resumable_4mb_file_transfer() {
    // 1. N01: LAN IP süzgeci (WAN reddedilir)
    assert!(is_lan_ip("127.0.0.1".parse::<IpAddr>().unwrap()));
    assert!(is_lan_ip("192.168.1.42".parse::<IpAddr>().unwrap()));
    assert!(is_lan_ip("10.0.0.5".parse::<IpAddr>().unwrap()));
    assert!(is_lan_ip("172.16.8.1".parse::<IpAddr>().unwrap()));
    assert!(is_lan_ip("::1".parse::<IpAddr>().unwrap()));
    assert!(is_lan_ip("fd12:3456:789a::1".parse::<IpAddr>().unwrap()));
    assert!(!is_lan_ip("8.8.8.8".parse::<IpAddr>().unwrap()));
    assert!(!is_lan_ip("1.1.1.1".parse::<IpAddr>().unwrap()));
    assert!(!is_lan_ip(
        "2001:4860:4860::8888".parse::<IpAddr>().unwrap()
    ));

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let recv_dir = std::env::temp_dir().join(format!("akis-m6-recv-{stamp}"));
    let send_dir = std::env::temp_dir().join(format!("akis-m6-send-{stamp}"));
    std::fs::create_dir_all(&recv_dir).unwrap();
    std::fs::create_dir_all(&send_dir).unwrap();

    let receiver = Manager::new(Arc::new(Store::in_memory().unwrap()), recv_dir.clone()).unwrap();
    receiver.allow_insecure_http.store(true, Ordering::Relaxed);
    let sender = Manager::new(Arc::new(Store::in_memory().unwrap()), send_dir.clone()).unwrap();
    sender.allow_insecure_http.store(true, Ordering::Relaxed);

    // 2. Sunucuyu başlat (varsayılan kapalı ayarı koruyarak test portunda)
    assert!(!receiver.remote_config().enabled);
    let srv = receiver.start_remote_server("127.0.0.1", 0).await.unwrap();
    let base = format!("https://{}", srv.addr);

    // N03 keşif penceresi varsayılan kapalı, açılınca etkinleşir
    assert!(!srv.discovery_state().active);
    let disc = srv.set_send_window_open(true);
    assert!(disc.active);
    assert_eq!(disc.service_type, "_akis._tcp.local.");
    assert!(disc.ephemeral_id.starts_with("akis-"));

    // Ham API çağrıları için test istemcisi; Akış'ın kendi istemcileri parmak izine sabitler.
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();

    // 3. Çapraz köken web sayfası 403 ile engellenmeli
    let cors_resp = http
        .get(format!("{base}/api/about"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(cors_resp.status().as_u16(), 403);

    // 4. Yetkisiz istek 401 dönmeli
    let unauth = http
        .get(format!("{base}/api/downloads"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // 5. 6 haneli kod + QR URI üret ve gönderici cihazla eşleştir
    let pair_info = srv.generate_pairing_code(Some("127.0.0.1"));
    assert_eq!(pair_info.code.len(), 6);
    assert!(pair_info.qr_uri.contains(&pair_info.code));
    assert!(pair_info.qr_uri.contains(&pair_info.fingerprint));

    let peer = sender
        .pair_with_remote(&base, &pair_info.code, Some("Gönderen Dizüstü"), None)
        .await
        .unwrap();
    assert_eq!(peer.fingerprint, pair_info.fingerprint);
    assert_eq!(receiver.list_paired_devices().len(), 1);

    // Aynı kod ikinci kez reddedilmeli (tek kullanımlık)
    assert!(
        sender
            .pair_with_remote(&base, &pair_info.code, Some("İkinci"), None)
            .await
            .is_err()
    );

    // 6. N03: 4 MiB'tan büyük (4.5 MiB → 2 parça) dosyayı SHA-256 doğrulamasıyla gönder!
    let payload_len = SEND_CHUNK_BYTES + 512 * 1024;
    let payload: Vec<u8> = (0..payload_len)
        .map(|i| ((i * 31 + 7) % 251) as u8)
        .collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let src_file = send_dir.join("buyuk-paket.bin");
    std::fs::write(&src_file, &payload).unwrap();

    let send_out = sender
        .send_to_peer(&peer.id, src_file.to_str().unwrap())
        .await
        .unwrap();
    assert_eq!(send_out.mode, "file");
    assert_eq!(send_out.bytes_sent, payload_len as u64);
    assert_eq!(send_out.sha256.as_deref(), Some(expected_sha.as_str()));

    let saved_path = std::path::PathBuf::from(send_out.remote_id.unwrap());
    assert!(saved_path.is_file());
    let received_bytes = std::fs::read(&saved_path).unwrap();
    assert_eq!(hex::encode(Sha256::digest(&received_bytes)), expected_sha);

    // 7. Bozuk SHA-256 ile gönderilen dosya 422 ile reddedilmeli!
    let pair2 = srv.generate_pairing_code(Some("127.0.0.1"));
    let p2_resp = http
        .post(format!("{base}/api/pair"))
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "code": pair2.code, "name": "Telefon" }).to_string())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let p2_val: serde_json::Value = serde_json::from_str(&p2_resp).unwrap();
    let phone_tok = p2_val["token"].as_str().unwrap().to_string();

    let bad_file = http
        .post(format!("{base}/api/file"))
        .header("Authorization", format!("Bearer {phone_tok}"))
        .header("X-Transfer-Id", "tx-corrupt-test")
        .header("X-File-Name", "bozuk.bin")
        .header("X-Total-Size", "4")
        .header("X-Chunk-Offset", "0")
        .header(
            "X-File-Sha256",
            "0000000000000000000000000000000000000000000000000000000000000000",
        )
        .body(b"TEST".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(bad_file.status().as_u16(), 422);

    // 8. N01: Telefondan "Bu cihazı unut" (`/api/forget-self`) -> sonraki istek ANINDA 401!
    let forget = http
        .post(format!("{base}/api/forget-self"))
        .header("Authorization", format!("Bearer {phone_tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(forget.status().as_u16(), 200);
    let after_forget = http
        .get(format!("{base}/api/downloads"))
        .header("Authorization", format!("Bearer {phone_tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_forget.status().as_u16(), 401);

    // 9. N01: Sunucudan cihaz kaldırınca (`unpair_device`) -> gönderici bir sonraki istekte 401!
    let devs = receiver.list_paired_devices();
    assert_eq!(devs.len(), 1);
    assert!(receiver.unpair_device(&devs[0].id).unwrap());
    assert!(
        sender
            .send_to_peer(
                &peer.id,
                "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
            )
            .await
            .is_err()
    );

    srv.stop();
    let _ = std::fs::remove_dir_all(&recv_dir);
    let _ = std::fs::remove_dir_all(&send_dir);
}

/// N01: taşıma TLS; düz HTTP'de hiçbir uç çalışmaz; eşleştirme sertifikayı sabitler.
#[tokio::test]
async fn n01_remote_transport_is_tls_and_pairing_pins_the_certificate() {
    let dir = std::env::temp_dir().join(format!("akis-m6-tls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let receiver = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    let sender = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    let srv = receiver.start_remote_server("127.0.0.1", 0).await.unwrap();
    let addr = srv.addr;

    // Parmak izi gerçekten sunulan sertifikanın SHA-256'sı ve yeniden başlatınca değişmiyor.
    let seen = akis_core::net::certificate(&sender.network(), &format!("https://{addr}/"))
        .await
        .unwrap();
    assert_eq!(
        seen.sha256,
        srv.fingerprint.replace(':', "").to_ascii_lowercase()
    );
    assert!(!seen.valid, "kendinden imzalı");
    assert_eq!(receiver.remote_fingerprint(), srv.fingerprint);

    // Düz HTTP: API 426, tarayıcı https'e yönlenir; eşleştirme kodu işlenmez.
    let mut code = srv.generate_pairing_code(Some("127.0.0.1"));
    let plain = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let r = plain
        .post(format!("http://{addr}/api/pair"))
        .body(serde_json::json!({ "code": code.code, "name": "x" }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 426);
    let r = plain.get(format!("http://{addr}/")).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 301);
    assert_eq!(
        r.headers()["location"].to_str().unwrap(),
        format!("https://{addr}/")
    );
    assert!(receiver.list_paired_devices().is_empty());

    // Yanlış parmak izi verilirse eşleştirme yapılmaz (kod da harcanmaz).
    let wrong = "00".repeat(32);
    let e = sender
        .pair_with_remote(&format!("https://{addr}"), &code.code, None, Some(&wrong))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("parmak iziyle aynı değil"), "{e}");
    assert!(receiver.list_paired_devices().is_empty());

    // QR adresiyle (kod + parmak izi içinde) eşleşme; eski http:// adresi https'e döner.
    let peer = sender
        .pair_with_remote(&code.qr_uri, "", Some("Dizüstü"), None)
        .await
        .unwrap();
    assert_eq!(peer.fingerprint, srv.fingerprint);
    assert_eq!(peer.base_url, format!("https://{addr}"));
    let out = sender
        .send_to_peer(
            &peer.id,
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
        )
        .await
        .unwrap();
    assert_eq!(out.mode, "magnet");

    // Aynı adreste başka sertifikalı bir sunucu (ör. araya giren cihaz) → gönderim reddedilir.
    srv.stop();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let impostor = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    if let Ok(fake) = impostor.start_remote_server("127.0.0.1", addr.port()).await {
        code = fake.generate_pairing_code(None);
        let _ = code;
        let e = sender
            .send_to_peer(&peer.id, "https://ornek.com/a.bin")
            .await
            .unwrap_err();
        assert!(e.to_string().contains("ulaşılamadı"), "{e}");
        fake.stop();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
