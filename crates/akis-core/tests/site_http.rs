//! Hata kartındaki "Bu siteye izin ver": genel ayar kapalıyken yalnızca o sitede şifresiz HTTP
//! (yalnızca 127.0.0.1).

use std::sync::Arc;
use std::time::{Duration, Instant};

use akis_core::explain::{Code, Fix, explain};
use akis_core::{AddRequest, Manager, Status, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const BODY: &[u8] = b"sifresiz ama izinli";

async fn http_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    got.extend_from_slice(&buf[..n]);
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    BODY.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                if !String::from_utf8_lossy(&got).starts_with("HEAD") {
                    let _ = s.write_all(BODY).await;
                }
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allow_this_site_permits_plain_http_only_there() {
    let dir = tempfile::Builder::new()
        .prefix("akis-sitehttp-")
        .tempdir()
        .unwrap();
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        dir.path().to_path_buf(),
    )
    .unwrap();
    let port = http_server().await;
    let url = format!("http://127.0.0.1:{port}/dosya.txt");

    // Kartın birincil önerisi.
    let x = explain(Code::Insecure);
    assert_eq!(x.fixes[0].kind, Fix::AllowSite);
    assert_eq!(x.fixes[0].label, "Bu siteye izin ver");

    // Genel ayar kapalı: eklenmez.
    let req = || AddRequest {
        url: url.clone(),
        ..Default::default()
    };
    assert!(m.add(req()).is_err());

    m.allow_http_site("127.0.0.1").unwrap();
    m.allow_http_site("127.0.0.1").unwrap();
    let rules = m.site_rules();
    assert_eq!(rules.len(), 1, "ikinci kez kural açılmaz");
    assert!(rules[0].allow_http);
    assert!(
        !m.allow_insecure_http
            .load(std::sync::atomic::Ordering::Relaxed),
        "genel ayar kapalı kalır"
    );

    // Başka site hâlâ reddedilir.
    let other = format!("http://localhost:{port}/dosya.txt");
    assert!(
        m.add(AddRequest {
            url: other,
            ..Default::default()
        })
        .is_err()
    );

    // İzinli sitede iner.
    let rec = m.add(req()).unwrap();
    let t0 = Instant::now();
    loop {
        let r = m
            .list()
            .unwrap()
            .into_iter()
            .find(|r| r.id == rec.id)
            .unwrap();
        if r.status == Status::Done {
            assert_eq!(std::fs::read(r.path.unwrap()).unwrap(), BODY);
            break;
        }
        assert!(
            r.status != Status::Failed,
            "indirme düştü: {:?} {:?}",
            r.error_code,
            r.error
        );
        assert!(t0.elapsed() < Duration::from_secs(15), "indirme bitmedi");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Kural kalkınca yine reddedilir.
    let mut rules = m.site_rules();
    rules[0].allow_http = false;
    m.set_site_rules(rules).unwrap();
    assert!(m.add(req()).is_err());
}
