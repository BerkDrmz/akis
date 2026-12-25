//! Basic dışındaki girişler (Digest, NTLM) indirmenin bütün bağlantılarında çalışır. Yerel sunucu.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use akis_core::{DownloadError, DownloadOptions, run};
use md5::{Digest as _, Md5};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

mod support;

const SIZE: usize = 24_000_000;

#[derive(Default)]
struct Seen {
    refused: AtomicUsize,
    served: AtomicUsize,
    /// Parola ağdan okunabilir biçimde geçti mi.
    readable: AtomicBool,
    /// Kullanılan Digest sayaçları: sunucu aynı sayacı iki kez kabul etmez.
    counts: Mutex<Vec<String>>,
}

fn md5(s: String) -> String {
    hex::encode(Md5::digest(s))
}

fn param(h: &str, k: &str) -> String {
    let at = h.find(&format!("{k}=")).map(|i| &h[i + k.len() + 1..]);
    let v = at.unwrap_or("").split(',').next().unwrap_or("");
    v.trim().trim_matches('"').to_string()
}

/// `ntlm`: bağlantı üç adımda girer, sonra başlıksız kabul edilir. Değilse Digest.
async fn server(ntlm: bool) -> (String, Arc<Seen>, Arc<Vec<u8>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", l.local_addr().unwrap());
    let body: Arc<Vec<u8>> = Arc::new((0..SIZE).map(|i| (i * 31 % 251) as u8).collect());
    let seen = Arc::new(Seen::default());
    let (b, s) = (body.clone(), seen.clone());
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let (body, seen) = (b.clone(), s.clone());
            tokio::spawn(async move {
                let mut s = BufReader::new(sock);
                let mut entered = false;
                loop {
                    let (mut auth, mut range) = (String::new(), None);
                    loop {
                        let mut l = String::new();
                        if s.read_line(&mut l).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if l == "\r\n" {
                            break;
                        }
                        let Some((k, v)) = l.trim_end().split_once(": ") else {
                            continue;
                        };
                        match k.to_ascii_lowercase().as_str() {
                            "authorization" => auth = v.to_string(),
                            "range" => {
                                let (a, b) = v[6..].split_once('-').unwrap();
                                range = Some((
                                    a.parse::<usize>().unwrap(),
                                    b.parse::<usize>().map_or(SIZE, |b| (b + 1).min(SIZE)),
                                ));
                            }
                            _ => {}
                        }
                    }
                    if auth.starts_with("Basic ") {
                        seen.readable.store(true, Ordering::SeqCst);
                    }
                    let mut ask = String::new();
                    if ntlm {
                        // 1. ve 3. iletinin değişmeyen başları.
                        if auth.starts_with("NTLM TlRMTVNTUAAB") {
                            ask = "NTLM TlRMTVNTUAACAAAAAAAAADgAAAAFgomiASNFZ4mrze8AAAAAAAAAAAAAAAA4AAAA".into();
                        } else if auth.starts_with("NTLM TlRMTVNTUAAD") {
                            entered = true;
                        } else if !entered {
                            ask = "NTLM".into();
                        }
                    } else {
                        let ha1 = md5("veli:depo:gizli".into());
                        let ha2 = md5(format!("GET:{}", param(&auth, "uri")));
                        let (nc, cn) = (param(&auth, "nc"), param(&auth, "cnonce"));
                        let ok = param(&auth, "response")
                            == md5(format!("{ha1}:n1:{nc}:{cn}:auth:{ha2}"))
                            && auth.starts_with("Digest ")
                            && !seen.counts.lock().unwrap().contains(&nc);
                        if ok {
                            seen.counts.lock().unwrap().push(nc);
                        } else {
                            ask = "Digest realm=\"depo\", nonce=\"n1\", qop=\"auth\"".into();
                        }
                    }
                    let head = if ask.is_empty() {
                        seen.served.fetch_add(1, Ordering::SeqCst);
                        let (a, b) = range.unwrap_or((0, SIZE));
                        format!(
                            "HTTP/1.1 206 X\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{}/{SIZE}\r\n\r\n",
                            b - a,
                            b - 1
                        )
                    } else {
                        seen.refused.fetch_add(1, Ordering::SeqCst);
                        format!(
                            "HTTP/1.1 401 X\r\nContent-Length: 4\r\nWWW-Authenticate: {ask}\r\n\r\nhayr"
                        )
                    };
                    if s.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    if ask.is_empty() {
                        let (a, b) = range.unwrap_or((0, SIZE));
                        if s.write_all(&body[a..b]).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (root, seen, body)
}

async fn get(url: String, user: &str, dir: &std::path::Path) -> Result<Vec<u8>, DownloadError> {
    let mut o = DownloadOptions::new(url, dir);
    o.allow_insecure_http = true;
    o.headers.push((
        "Authorization".into(),
        akis_core::secrets::basic_auth(user, "gizli"),
    ));
    let out = run(o, None, Arc::new(AtomicBool::new(false))).await?;
    Ok(std::fs::read(out.path).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn digest_login_covers_every_connection() {
    let (root, seen, body) = server(false).await;
    let f = support::fixture("login-digest");
    let got = get(format!("{root}/a%20b.bin?x=1&y=2"), "veli", f.path()).await;
    assert!(got.unwrap() == *body);
    // Yalnızca ilk istek sorulur; öğrenilen soru öteki bağlantılarda baştan yanıtlanır.
    assert_eq!(seen.refused.load(Ordering::SeqCst), 1);
    assert!(seen.served.load(Ordering::SeqCst) > 2);
    assert!(
        !seen.readable.load(Ordering::SeqCst),
        "şifresiz bağlantıda parola sorulmadan gönderildi"
    );
    let bad = get(format!("{root}/b.bin"), "ali", f.path()).await;
    assert!(matches!(bad, Err(DownloadError::Status(401))), "{bad:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn ntlm_login_covers_every_connection() {
    let (root, seen, body) = server(true).await;
    let f = support::fixture("login-ntlm");
    let got = get(format!("{root}/a.bin"), "SIRKET\\veli", f.path()).await;
    assert!(got.unwrap() == *body);
    assert!(seen.served.load(Ordering::SeqCst) > 2);
}

/// Şifresiz sunucu yalnızca Basic biliyorsa parola ancak o sorunca gider ve indirme yine olur.
#[tokio::test(flavor = "multi_thread")]
async fn plain_basic_is_sent_only_when_asked() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", l.local_addr().unwrap());
    let log: Arc<Mutex<Vec<bool>>> = Arc::default();
    let seen = log.clone();
    let good = akis_core::secrets::basic_auth("veli", "gizli");
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let (seen, good) = (seen.clone(), good.clone());
            tokio::spawn(async move {
                let mut s = BufReader::new(sock);
                let (mut auth, mut l) = (String::new(), String::new());
                while s.read_line(&mut l).await.unwrap_or(0) > 2 {
                    if let Some(v) = l.trim_end().strip_prefix("authorization: ") {
                        auth = v.into();
                    }
                    l.clear();
                }
                seen.lock().unwrap().push(!auth.is_empty());
                let answer = if auth == good {
                    "HTTP/1.1 200 X\r\nContent-Length: 5\r\nConnection: close\r\n\r\ntamam"
                } else {
                    "HTTP/1.1 401 X\r\nContent-Length: 0\r\nWWW-Authenticate: Basic realm=\"x\"\r\nConnection: close\r\n\r\n"
                };
                let _ = s.write_all(answer.as_bytes()).await;
            });
        }
    });
    let f = support::fixture("login-basic");
    let got = get(format!("{root}/a.bin"), "veli", f.path()).await;
    assert_eq!(got.unwrap(), b"tamam");
    assert_eq!(*log.lock().unwrap(), [false, true]);
    let bad = get(format!("{root}/b.bin"), "ali", f.path()).await;
    assert!(matches!(bad, Err(DownloadError::Status(401))), "{bad:?}");
}
