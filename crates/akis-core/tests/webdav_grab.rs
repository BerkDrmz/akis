//! #16: bağlantı toplayıcıda WebDAV klasörü (`dav://`) taraması; elle yazılmış yerel sunucu
//! (yalnızca 127.0.0.1).

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use akis_core::manager::grabber::GrabOptions;
use akis_core::{AddRequest, Manager, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Klasör yolu → (girdi href'i, klasör mü, boyut). href'ler sunucunun yazdığı gibi: küçük
/// harfli yüzde kodu, mutlak yol; biri klasör dışına, biri başka sunucuya işaret eder.
fn tree() -> HashMap<&'static str, Vec<(&'static str, bool, u64)>> {
    let mut t = HashMap::new();
    t.insert(
        "/paylasim/",
        vec![
            ("/paylasim/", true, 0),
            ("/paylasim/oku%20beni.txt", false, 11),
            ("/paylasim/notlar.md", false, 5),
            ("/paylasim/m%c3%bczik%20klas%c3%b6r%c3%bc/", true, 0),
            ("/baska/gizli.txt", false, 3),
            ("http://evil.example/x.bin", false, 3),
        ],
    );
    t.insert(
        "/paylasim/müzik klasörü/",
        vec![
            ("/paylasim/m%c3%bczik%20klas%c3%b6r%c3%bc/", true, 0),
            (
                "/paylasim/m%c3%bczik%20klas%c3%b6r%c3%bc/%c5%9fark%c4%b1.mp3",
                false,
                7,
            ),
            ("/paylasim/m%c3%bczik%20klas%c3%b6r%c3%bc/alt/", true, 0),
        ],
    );
    t.insert(
        "/paylasim/müzik klasörü/alt/",
        vec![
            ("/paylasim/m%c3%bczik%20klas%c3%b6r%c3%bc/alt/", true, 0),
            (
                "/paylasim/m%c3%bczik%20klas%c3%b6r%c3%bc/alt/derin.bin",
                false,
                4,
            ),
        ],
    );
    t
}

fn multistatus(entries: &[(&str, bool, u64)]) -> String {
    let mut x =
        String::from(r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#);
    for (href, dir, size) in entries {
        let rt = if *dir { "<D:collection/>" } else { "" };
        let len = if *dir {
            String::new()
        } else {
            format!("<D:getcontentlength>{size}</D:getcontentlength>")
        };
        x.push_str(&format!(
            "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype>{rt}</D:resourcetype>{len}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
        ));
    }
    x.push_str("</D:multistatus>");
    x
}

/// İstek kaydı: (yöntem, çözülmüş yol, Depth).
type Log = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

async fn dav_server() -> (u16, Log) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let log: Log = Arc::default();
    let log2 = log.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let log = log2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = s.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..p]).to_string();
                        let clen: usize = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        while buf.len() < p + 4 + clen {
                            let n = s.read(&mut tmp).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                        }
                        let mut first = head.lines().next().unwrap().split(' ');
                        let method = first.next().unwrap().to_string();
                        let raw_path = first.next().unwrap();
                        let path = percent_encoding::percent_decode_str(raw_path)
                            .decode_utf8_lossy()
                            .into_owned();
                        let depth = head.lines().find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("depth:")
                                .map(|v| v.trim().to_string())
                        });
                        log.lock()
                            .unwrap()
                            .push((method.clone(), path.clone(), depth));
                        let resp = match (method.as_str(), tree().get(path.as_str())) {
                            ("PROPFIND", Some(entries)) => {
                                let body = multistatus(entries);
                                format!(
                                    "HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                )
                            }
                            ("GET", None) if path.ends_with("oku beni.txt") => {
                                "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nmerhaba dav".to_string()
                            }
                            _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                        };
                        let _ = s.write_all(resp.as_bytes()).await;
                        return;
                    }
                }
            });
        }
    });
    (port, log)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webdav_folder_is_crawled_into_folder_packages() {
    let dir = tempfile::Builder::new()
        .prefix("akis-davgrab-")
        .tempdir()
        .unwrap();
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        dir.path().to_path_buf(),
    )
    .unwrap();
    let (port, log) = dav_server().await;
    let start = format!("dav://127.0.0.1:{port}/paylasim/");

    // Şifresiz HTTP izni yokken taranmaz (indirme eklemeyle aynı kural).
    let refused = m.grab_links(&start, GrabOptions::default()).await;
    assert!(refused.is_err(), "düz HTTP izinsiz reddedilir");
    assert!(log.lock().unwrap().is_empty(), "izinsiz istek gönderilmedi");

    m.allow_insecure_http.store(true, Ordering::Relaxed);
    // Parola şifresiz HTTP'de gönderilmez.
    let with_pass = format!("dav://kim:gizli@127.0.0.1:{port}/paylasim/");
    assert!(
        m.grab_links(&with_pass, GrabOptions::default())
            .await
            .is_err()
    );
    assert!(log.lock().unwrap().is_empty());

    let res = m.grab_links(&start, GrabOptions::default()).await.unwrap();
    let mut got: Vec<(String, String, Option<u64>)> = res
        .packages
        .iter()
        .flat_map(|p| {
            p.items
                .iter()
                .map(move |i| (p.name.clone(), i.name.clone(), i.size))
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            ("alt".into(), "derin.bin".into(), Some(4)),
            ("müzik klasörü".into(), "şarkı.mp3".into(), Some(7)),
            ("paylasim".into(), "notlar.md".into(), Some(5)),
            ("paylasim".into(), "oku beni.txt".into(), Some(11)),
        ],
        "klasör dışı ve başka sunucudaki girdiler alınmadı; alt klasörler tarandı"
    );
    let reqs = log.lock().unwrap().clone();
    assert!(
        reqs.iter()
            .all(|(m, _, d)| m == "PROPFIND" && d.as_deref() == Some("1"))
    );
    assert_eq!(reqs.len(), 3, "her klasör bir kez: {reqs:?}");
    assert!(
        !reqs.iter().any(|(_, p, _)| p.starts_with("/baska")),
        "klasör dışına çıkılmadı"
    );

    // Derinlik ve uzantı süzgeci.
    log.lock().unwrap().clear();
    let shallow = m
        .grab_links(
            &start,
            GrabOptions {
                depth: Some(1),
                extensions: vec!["mp3".into(), "bin".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let names: Vec<String> = shallow
        .packages
        .iter()
        .flat_map(|p| p.items.iter().map(|i| i.name.clone()))
        .collect();
    assert_eq!(names, vec!["şarkı.mp3".to_string()]);

    // Toplanan adres normal indirme olarak iner.
    let item = res
        .packages
        .iter()
        .flat_map(|p| &p.items)
        .find(|i| i.name == "oku beni.txt")
        .unwrap();
    let rec = m
        .add(AddRequest {
            url: item.url.clone(),
            name: Some(item.name.clone()),
            ..Default::default()
        })
        .unwrap();
    let t0 = std::time::Instant::now();
    loop {
        let r = m
            .list()
            .unwrap()
            .into_iter()
            .find(|r| r.id == rec.id)
            .unwrap();
        if r.status == akis_core::Status::Done {
            assert_eq!(std::fs::read(r.path.unwrap()).unwrap(), b"merhaba dav");
            break;
        }
        assert!(
            t0.elapsed().as_secs() < 15,
            "indirme bitmedi: {:?}",
            r.status
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
