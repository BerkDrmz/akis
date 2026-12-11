//! §13 #18 (içerik SHA-256 kopya tespiti) ve #19 (yan dosyadan SHA256SUMS/.sha256/.minisig keşfi) testleri.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::manager::integrity::{
    SignatureStatus, compute_file_sha256, parse_checksum_manifest,
};
use akis_core::{Manager, Store};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

#[tokio::test]
async fn p1_content_hash_dedupe_and_sidecar_checksum_signature_discovery() {
    // 1. GNU, BSD ve çıplak .sha256 ayrıştırıcıları
    let fake_hash = "a".repeat(64);
    let gnu = format!("{fake_hash}  app-1.0.tar.gz\n");
    assert_eq!(
        parse_checksum_manifest(&gnu, "app-1.0.tar.gz", false).as_deref(),
        Some(fake_hash.as_str())
    );
    assert_eq!(parse_checksum_manifest(&gnu, "other.tar.gz", false), None);

    let bsd = format!("SHA256 (app-1.0.tar.gz) = {fake_hash}\n");
    assert_eq!(
        parse_checksum_manifest(&bsd, "app-1.0.tar.gz", false).as_deref(),
        Some(fake_hash.as_str())
    );
    assert_eq!(
        parse_checksum_manifest(&fake_hash, "app-1.0.tar.gz", true).as_deref(),
        Some(fake_hash.as_str())
    );
    assert_eq!(
        parse_checksum_manifest(&fake_hash, "app-1.0.tar.gz", false),
        None
    );

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("akis-p1-int-{stamp}"));
    std::fs::create_dir_all(&tmp).unwrap();

    let payload = b"AKIS-RELEASE-ARCHIVE-BYTES-2026";
    let f1 = tmp.join("app-1.0.tar.gz");
    let f2 = tmp.join("kopya-mirror.tar.gz");
    std::fs::write(&f1, payload).unwrap();
    std::fs::write(&f2, payload).unwrap();
    let real_sha = compute_file_sha256(&f1).unwrap();

    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), tmp.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);

    // 2. §13 #18: İçerik özetiyle kopya tespiti (farklı URL & farklı ad → aynı SHA-256!)
    let (sha1, dups1) = mgr
        .index_and_find_content_duplicates(
            10,
            "https://mirror-a.example/app-1.0.tar.gz",
            "app-1.0.tar.gz",
            &f1,
        )
        .unwrap();
    assert_eq!(sha1, real_sha);
    assert!(dups1.is_empty());

    let (sha2, dups2) = mgr
        .index_and_find_content_duplicates(
            11,
            "https://mirror-b.example/kopya-mirror.tar.gz",
            "kopya-mirror.tar.gz",
            &f2,
        )
        .unwrap();
    assert_eq!(sha2, real_sha);
    assert_eq!(dups2.len(), 1);
    assert_eq!(dups2[0].other_id, 10);
    assert!(!dups2[0].same_url); // farklı bağlantı, birebir aynı içerik!

    // 3. §13 #19: Canlı yerel sunucuda SHA256SUMS + .minisig otomatik keşfi ve doğrulama!
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let sums_body = Arc::new(format!("{real_sha}  app-1.0.tar.gz\n"));
    let sums_c = sums_body.clone();
    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let sb = sums_c.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let resp = match path {
                    "/rel/SHA256SUMS" => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        sb.len(),
                        sb
                    ),
                    "/rel/app-1.0.tar.gz.minisig" => {
                        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nuntrusted\n".into()
                    }
                    _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let dl_url = format!("http://{addr}/rel/app-1.0.tar.gz");
    let rep = mgr.discover_sidecar_integrity(&dl_url, &f1).await.unwrap();
    assert_eq!(rep.checksum_matched, Some(true));
    assert!(
        rep.checksum_source_url
            .as_deref()
            .unwrap()
            .ends_with("/rel/SHA256SUMS")
    );
    assert_eq!(rep.signature_status, SignatureStatus::FoundUnverified);
    assert!(rep.signature_url.as_deref().unwrap().ends_with(".minisig"));

    // Bozulmuş dosya → uyuşmazlık tespit edilmeli!
    let tampered = tmp.join("app-1.0.tar.gz");
    std::fs::write(&tampered, b"CORRUPTED-BYTES").unwrap();
    let bad = mgr
        .discover_sidecar_integrity(&dl_url, &tampered)
        .await
        .unwrap();
    assert_eq!(bad.checksum_matched, Some(false));

    srv.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}
