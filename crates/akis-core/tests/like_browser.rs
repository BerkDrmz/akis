//! Tarayıcının sorunsuz indirdiği alışılmadık sunucular: Akış da indirebilmeli.
//! Hepsi yerel test sunucusuna karşı.

use std::io::Write as _;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akis_core::{AddRequest, Event, Manager, Record, Status, Store};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

mod support;

/// İstek: yol, `Range` ve `Cookie`.
#[derive(Clone, Debug)]
struct Ask {
    path: String,
    range: Option<(usize, Option<usize>)>,
    cookie: String,
    /// Bu yola gelen kaçıncı istek (1'den).
    nth: usize,
}

struct Reply {
    status: u16,
    headers: Vec<(&'static str, Vec<u8>)>,
    body: Vec<u8>,
}

fn reply(status: u16, headers: &[(&'static str, &str)], body: &[u8]) -> Reply {
    Reply {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| (*k, v.as_bytes().to_vec()))
            .collect(),
        body: body.to_vec(),
    }
}

/// `Range`'e uyan yanıt.
fn ranged(q: &Ask, body: &[u8]) -> Reply {
    match q.range {
        Some((a, b)) if a < body.len() => {
            let end = b.map_or(body.len(), |b| (b + 1).min(body.len()));
            let cr = format!("bytes {a}-{}/{}", end - 1, body.len());
            reply(206, &[("Content-Range", &cr)], &body[a..end])
        }
        _ => reply(200, &[], body),
    }
}

type Log = Arc<Mutex<Vec<Ask>>>;

async fn serve(f: impl Fn(&Ask) -> Reply + Send + Sync + 'static) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let (f, log) = (Arc::new(f), Log::default());
    let seen = log.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let (f, seen) = (f.clone(), seen.clone());
            tokio::spawn(async move {
                let mut s = BufReader::new(sock);
                loop {
                    let mut lines = Vec::new();
                    loop {
                        let mut l = String::new();
                        if s.read_line(&mut l).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if l == "\r\n" {
                            break;
                        }
                        lines.push(l.trim_end().to_string());
                    }
                    let get = |name: &str| {
                        lines.iter().skip(1).find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
                        })
                    };
                    let path = lines[0].split(' ').nth(1).unwrap().to_string();
                    let q = {
                        let mut all = seen.lock().unwrap();
                        let q = Ask {
                            nth: all.iter().filter(|o: &&Ask| o.path == path).count() + 1,
                            path,
                            range: get("range").and_then(|r| {
                                let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
                                Some((a.parse().ok()?, b.parse().ok()))
                            }),
                            cookie: get("cookie").unwrap_or_default(),
                        };
                        all.push(q.clone());
                        q
                    };
                    let r = f(&q);
                    let mut out = format!(
                        "HTTP/1.1 {} X\r\nContent-Length: {}\r\n",
                        r.status,
                        r.body.len()
                    )
                    .into_bytes();
                    for (k, v) in &r.headers {
                        out.extend(k.as_bytes());
                        out.extend(b": ");
                        out.extend(v);
                        out.extend(b"\r\n");
                    }
                    out.extend(b"\r\n");
                    out.extend(&r.body);
                    if s.write_all(&out).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (root, log)
}

fn data(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

fn gz(body: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(body).unwrap();
    e.finish().unwrap()
}

/// İndirir; biten kaydı ve dosyanın içeriğini döndürür.
async fn get(url: String) -> (Record, Vec<u8>, Arc<Manager>, support::Fixture) {
    let fixture = support::fixture("like-browser");
    let m = Manager::new(
        Arc::new(Store::in_memory().unwrap()),
        fixture.path().to_path_buf(),
    )
    .unwrap();
    m.allow_insecure_http.store(true, Ordering::Relaxed);
    let mut rx = m.subscribe();
    let id = m
        .add(AddRequest {
            url,
            ..Default::default()
        })
        .unwrap()
        .id;
    let rec = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(Event::Updated { record }) = rx.recv().await
                && record.id == id
                && matches!(record.status, Status::Done | Status::Failed)
            {
                return record;
            }
        }
    })
    .await
    .expect("indirme bitmedi");
    let body = rec
        .path
        .as_ref()
        .filter(|_| rec.status == Status::Done)
        .map(|p| std::fs::read(p).unwrap())
        .unwrap_or_default();
    (rec, body, m, fixture)
}

async fn arrives(url: String, want: &[u8]) -> Record {
    let (rec, body, ..) = get(url.clone()).await;
    assert_eq!(rec.status, Status::Done, "{url}: {:?}", rec.error);
    assert!(body == want, "{url}: {} bayt", body.len());
    assert_eq!(rec.size, Some(want.len() as u64), "{url}");
    rec
}

/// Aralıklı isteği reddeden sunucuda ve boş dosyada aralıksız istenir.
#[tokio::test(flavor = "multi_thread")]
async fn servers_that_refuse_ranges_still_deliver() {
    let body = data(300_000);
    let b = body.clone();
    let (root, _) = serve(move |q| {
        let status: u16 = q.path[1..4].parse().unwrap();
        match q.range {
            Some(_) => reply(status, &[], b""),
            None if q.path.ends_with("bos.zip") => reply(200, &[], b""),
            None => reply(200, &[], &b),
        }
    })
    .await;
    for status in [400, 403, 416, 500, 501] {
        arrives(format!("{root}/{status}/a.zip"), &body).await;
    }
    arrives(format!("{root}/416/bos.zip"), b"").await;
}

/// Gerçekten yasak ya da olmayan dosyada hata aynı kalır, sunucu boşuna yoklanmaz.
#[tokio::test(flavor = "multi_thread")]
async fn real_refusals_stay_refusals() {
    let (root, log) = serve(|q| reply(q.path[1..4].parse().unwrap(), &[], b"")).await;
    for (status, asked) in [(403, 2), (404, 1), (410, 1)] {
        log.lock().unwrap().clear();
        let (rec, ..) = get(format!("{root}/{status}/a.zip")).await;
        assert_eq!(rec.status, Status::Failed);
        assert!(rec.error.unwrap().contains(&status.to_string()));
        assert_eq!(log.lock().unwrap().len(), asked, "{status}");
    }
}

/// Dosya ancak yönlendirmede verilen çerezle geliyor; çerez sonraki parçalara da gider.
#[tokio::test(flavor = "multi_thread")]
async fn cookies_given_on_the_way_are_sent_back() {
    let body = data(5_000_000);
    let b = body.clone();
    let (root, log) = serve(move |q| match q.cookie.as_str() {
        "gec=1" => ranged(q, &b),
        _ => reply(
            302,
            &[("Set-Cookie", "gec=1; Path=/"), ("Location", &q.path)],
            b"",
        ),
    })
    .await;
    arrives(format!("{root}/a.zip"), &body).await;
    let log = log.lock().unwrap();
    assert!(log.len() > 2, "parçalı inmeli");
    assert!(log[1..].iter().all(|q| q.cookie == "gec=1"));
}

/// Başka sunucuya yönlendirmede çerez taşınmaz; sonsuz yönlendirme hemen hata verir.
#[tokio::test(flavor = "multi_thread")]
async fn cookies_stay_home_and_loops_end() {
    let body = data(1000);
    let b = body.clone();
    let (other, log) = serve(move |q| ranged(q, &b)).await;
    // Aynı makine, başka ad: `localhost` ile `127.0.0.1` ayrı sitedir.
    let to = format!("{}/a.zip", other.replace("127.0.0.1", "localhost"));
    let (root, _) = serve(move |q| match q.path.as_str() {
        "/dongu.zip" => reply(302, &[("Location", "/dongu.zip")], b""),
        _ => reply(302, &[("Set-Cookie", "gizli=1"), ("Location", &to)], b""),
    })
    .await;
    arrives(format!("{root}/a.zip"), &body).await;
    assert!(log.lock().unwrap().iter().all(|q| q.cookie.is_empty()));
    let t = std::time::Instant::now();
    let (rec, ..) = get(format!("{root}/dongu.zip")).await;
    assert_eq!(rec.status, Status::Failed);
    assert!(t.elapsed() < Duration::from_secs(5));
}

/// Yolda sıkıştırılan dosya açılmış iner; dosyanın kendisi `.gz` ise dokunulmaz.
#[tokio::test(flavor = "multi_thread")]
async fn forced_compression_is_undone() {
    let body = data(3_000_000);
    let packed = gz(&body);
    let (b, p) = (body.clone(), packed.clone());
    let (root, _) = serve(move |q| {
        let mut r = match q.path.as_str() {
            // Depoda sıkıştırılmış nesne (S3): aralık da verir.
            "/s3.csv" | "/a.tar.gz" => ranged(q, &p),
            // Başlık yanlış, içerik düz.
            "/yalan.zip" => reply(200, &[], &b),
            "/yarim.zip" => reply(200, &[], &p[..p.len() / 2]),
            _ => reply(200, &[], &p),
        };
        r.headers.push(("Content-Encoding", b"gzip".to_vec()));
        r
    })
    .await;
    for name in ["a.zip", "s3.csv", "yalan.zip"] {
        arrives(format!("{root}/{name}"), &body).await;
    }
    arrives(format!("{root}/a.tar.gz"), &packed).await;
    let (rec, ..) = get(format!("{root}/yarim.zip")).await;
    assert_eq!(rec.status, Status::Failed, "yarım dosya bitmiş sayılmamalı");
}

/// Eski Türkçe kodlamayla ve yüzde kodlarıyla yollanan adlar okunur iner.
#[tokio::test(flavor = "multi_thread")]
async fn file_names_are_readable() {
    let (root, _) = serve(|q| {
        let mut r = ranged(q, b"veri");
        let name: &[u8] = match q.path.as_str() {
            "/eski" => b"attachment; filename=\"\xd6dev \xfeablon\xfd.zip\"",
            _ => b"attachment; filename=\"%C3%96dev%20%C5%9Fablon%C4%B1.zip\"",
        };
        r.headers.push(("Content-Disposition", name.to_vec()));
        r
    })
    .await;
    for p in ["eski", "yuzde"] {
        let rec = arrives(format!("{root}/{p}"), b"veri").await;
        assert_eq!(rec.name.as_deref(), Some("Ödev şablonı.zip"));
    }
}

/// Tek kullanımlık adres: sunucu ilk istekten sonra her şeyi reddeder. Dosyanın tamamı ilk
/// yanıttan okunur (tarayıcı gibi); uzantıya "sunucu başka isteği de kabul etti" denmez.
#[tokio::test(flavor = "multi_thread")]
async fn single_use_address_finishes_on_the_first_response() {
    for (size, delay) in [(6_000_000, 0), (6_000_000, 300), (40_000_000, 30)] {
        let body = data(size);
        let want = body.clone();
        let (root, _) = serve(move |q| match q.nth {
            1 => ranged(q, &body),
            _ => {
                std::thread::sleep(Duration::from_millis(delay));
                reply(403, &[], b"")
            }
        })
        .await;
        let fixture = support::fixture("like-browser-once");
        let m = Manager::new(
            Arc::new(Store::in_memory().unwrap()),
            fixture.path().to_path_buf(),
        )
        .unwrap();
        m.allow_insecure_http.store(true, Ordering::Relaxed);
        let id = m
            .add(AddRequest {
                url: format!("{root}/a.zip?token=1"),
                ..Default::default()
            })
            .unwrap()
            .id;
        let find = || m.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        let mut done = None;
        for _ in 0..4000 {
            let confirmed = m.server_confirmed(id);
            let r = find();
            if r.status == Status::Done {
                done = r.path;
                break;
            }
            assert!(r.error.is_none(), "{size}/{delay}: {:?}", r.error);
            assert!(r.downloaded == 0 || !confirmed, "{} bayt", r.downloaded);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let got = std::fs::read(done.expect("bitmedi")).unwrap();
        assert!(got == want, "{size}/{delay}: içerik farklı");
    }
}

/// Açık aralığa (`bytes=0-`) 200 dönen ama parça da veren sunucuda çok bağlantı korunur.
#[tokio::test(flavor = "multi_thread")]
async fn server_that_ignores_only_the_open_range_still_gets_split() {
    let body = data(12_000_000);
    let want = body.clone();
    let (root, log) = serve(move |q| {
        if q.range == Some((0, None)) {
            return reply(200, &[("Accept-Ranges", "bytes")], &body);
        }
        std::thread::sleep(Duration::from_millis(20));
        ranged(q, &body)
    })
    .await;
    arrives(format!("{root}/a.zip?token=1"), &want).await;
    assert!(log.lock().unwrap().len() > 3, "tek bağlantıya düştü");
}
