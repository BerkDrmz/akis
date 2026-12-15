//! §13 #13 SMTP: zorunlu STARTTLS, 465'te doğrudan TLS, AUTH PLAIN / LOGIN. Yalnızca 127.0.0.1;
//! sunucu kendinden imzalı sertifika kullanır, parmak izi site kuralıyla onaylanır.

use std::sync::{Arc, Mutex};

use akis_core::manager::pipeline::{NotifyChannel, NotifyChannelKind, SmtpEndpoint};
use akis_core::secrets::MemoryStore;
use akis_core::{Manager, Store};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Clone, Copy, Default)]
struct Opts {
    implicit: bool,
    starttls: bool,
    auth: &'static str,
    inject_after_starttls: bool,
}

type Log = Arc<Mutex<Vec<String>>>;

/// Bir oturum; istemci STARTTLS isterse 220 yazılıp alttaki akış geri verilir.
async fn session<S: AsyncRead + AsyncWrite + Unpin>(
    mut r: BufReader<S>,
    tls: bool,
    o: Opts,
    log: Log,
) -> Option<S> {
    let mut in_data = false;
    let mut login_step = 0;
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).await.unwrap_or(0) == 0 {
            return None;
        }
        log.lock().unwrap().push(format!(
            "{}{}",
            if tls { "[tls] " } else { "" },
            line.trim_end()
        ));
        let w = r.get_mut();
        if in_data {
            if line == ".\r\n" {
                in_data = false;
                w.write_all(b"250 kabul\r\n").await.ok()?;
            }
            continue;
        }
        if login_step > 0 {
            login_step += 1;
            let reply: &[u8] = if login_step == 2 {
                b"334 UGFzc3dvcmQ6\r\n"
            } else {
                login_step = 0;
                b"235 tamam\r\n"
            };
            w.write_all(reply).await.ok()?;
            continue;
        }
        let up = line.to_ascii_uppercase();
        if up.starts_with("EHLO") {
            let mut caps = String::from("250-deneme\r\n");
            if o.starttls && !tls {
                caps.push_str("250-STARTTLS\r\n");
            }
            if !o.auth.is_empty() {
                caps.push_str(&format!("250-AUTH {}\r\n", o.auth));
            }
            caps.push_str("250 8BITMIME\r\n");
            w.write_all(caps.as_bytes()).await.ok()?;
        } else if up.starts_with("STARTTLS") {
            let reply: &[u8] = if o.inject_after_starttls {
                b"220 hazir\r\n250 sahte\r\n"
            } else {
                b"220 hazir\r\n"
            };
            w.write_all(reply).await.ok()?;
            return Some(r.into_inner());
        } else if up.starts_with("AUTH LOGIN") {
            login_step = 1;
            w.write_all(b"334 VXNlcm5hbWU6\r\n").await.ok()?;
        } else if up.starts_with("AUTH PLAIN") {
            w.write_all(b"235 tamam\r\n").await.ok()?;
        } else if up.starts_with("DATA") {
            in_data = true;
            w.write_all(b"354 devam\r\n").await.ok()?;
        } else if up.starts_with("QUIT") {
            w.write_all(b"221 hosca kal\r\n").await.ok()?;
        } else {
            w.write_all(b"250 tamam\r\n").await.ok()?;
        }
    }
}

async fn server(o: Opts) -> (std::net::SocketAddr, Log, Vec<u8>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let (acceptor, der) = akis_lab::self_signed_acceptor();
    let log: Log = Arc::default();
    let lg = log.clone();
    tokio::spawn(async move {
        let Ok((tcp, _)) = l.accept().await else {
            return;
        };
        if o.implicit {
            let Ok(mut s) = acceptor.accept(tcp).await else {
                return;
            };
            if s.write_all(b"220 deneme ESMTP\r\n").await.is_err() {
                return;
            }
            session(BufReader::new(s), true, o, lg).await;
            return;
        }
        let mut tcp = tcp;
        if tcp.write_all(b"220 deneme ESMTP\r\n").await.is_err() {
            return;
        }
        if let Some(tcp) = session(BufReader::new(tcp), false, o, lg.clone()).await
            && let Ok(s) = acceptor.accept(tcp).await
        {
            session(BufReader::new(s), true, o, lg).await;
        }
    });
    (addr, log, der)
}

fn manager(endpoint: String, sender: Option<&str>, secret: Option<&str>) -> Arc<Manager> {
    let m = Manager::new(Arc::new(Store::in_memory().unwrap()), std::env::temp_dir()).unwrap();
    m.set_secret_store(Arc::new(MemoryStore::default()));
    m.save_notify_channel(
        NotifyChannel {
            id: "mail".into(),
            name: "Posta".into(),
            kind: NotifyChannelKind::Smtp,
            endpoint,
            target: Some("kisi@ornek.com".into()),
            has_secret: false,
            sender: sender.map(str::to_string),
        },
        secret,
    )
    .unwrap();
    m
}

fn trust(m: &Manager, der: &[u8]) {
    m.trust_certificate("127.0.0.1", &hex::encode(Sha256::digest(der)))
        .unwrap();
}

fn b64(s: &str) -> String {
    akis_core::links::base64_encode(s.as_bytes())
}

fn lines(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

#[tokio::test]
async fn starttls_then_auth_plain_and_sender() {
    let (addr, log, der) = server(Opts {
        starttls: true,
        auth: "LOGIN PLAIN",
        ..Default::default()
    })
    .await;
    let m = manager(
        format!("smtp://{addr}"),
        Some("ben@ornek.com"),
        Some("gizli parola"),
    );
    trust(&m, &der);
    let ok = m
        .send_channel_notification("mail", "Bitti", "ileti")
        .await
        .unwrap();
    assert!(ok.contains("kisi@ornek.com"));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let got = lines(&log);
    let auth_at = got.iter().position(|l| l.contains("AUTH")).unwrap();
    let tls_at = got.iter().position(|l| l.starts_with("[tls] ")).unwrap();
    assert!(tls_at < auth_at, "parola TLS'ten önce gitmemeli: {got:?}");
    assert!(
        got.contains(&format!(
            "[tls] AUTH PLAIN {}",
            b64("\0ben@ornek.com\0gizli parola")
        )),
        "{got:?}"
    );
    assert!(got.contains(&"[tls] MAIL FROM:<ben@ornek.com>".to_string()));
    assert!(got.contains(&"[tls] From: ben@ornek.com".to_string()));
    // TLS'ten sonra EHLO yeniden gönderildi; şifresiz kısımda ileti yok.
    assert!(got.contains(&"[tls] EHLO akis.local".to_string()));
    assert!(
        !got.iter()
            .any(|l| !l.starts_with("[tls]") && l.contains("MAIL"))
    );
}

#[tokio::test]
async fn implicit_tls_on_smtps_and_auth_login() {
    let (addr, log, der) = server(Opts {
        implicit: true,
        auth: "LOGIN",
        ..Default::default()
    })
    .await;
    let m = manager(
        format!("smtps://{addr}"),
        Some("ben@ornek.com"),
        Some("p4ss"),
    );
    trust(&m, &der);
    m.send_channel_notification("mail", "t", "m").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let got = lines(&log);
    assert!(got.iter().all(|l| l.starts_with("[tls] ")), "{got:?}");
    assert!(got.contains(&format!("[tls] {}", b64("ben@ornek.com"))));
    assert!(got.contains(&format!("[tls] {}", b64("p4ss"))));
}

#[tokio::test]
async fn untrusted_certificate_is_refused() {
    let (addr, log, _) = server(Opts {
        starttls: true,
        auth: "PLAIN",
        ..Default::default()
    })
    .await;
    let m = manager(format!("{addr}"), Some("ben@ornek.com"), Some("gizli"));
    let e = m
        .send_channel_notification("mail", "t", "m")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("güvenli bağlantı"), "{e}");
    assert!(!lines(&log).iter().any(|l| l.contains("AUTH")));
}

#[tokio::test]
async fn data_smuggled_after_starttls_is_refused() {
    let (addr, _, der) = server(Opts {
        starttls: true,
        inject_after_starttls: true,
        ..Default::default()
    })
    .await;
    let m = manager(format!("{addr}"), None, None);
    trust(&m, &der);
    let e = m
        .send_channel_notification("mail", "t", "m")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("beklenmedik veri"), "{e}");
}

#[tokio::test]
async fn password_needs_sender_and_server_auth() {
    let m = manager("127.0.0.1:9".into(), None, Some("gizli"));
    let e = m
        .send_channel_notification("mail", "t", "m")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("gönderen adresi"), "{e}");

    let (addr, _, der) = server(Opts {
        starttls: true,
        ..Default::default()
    })
    .await;
    let m = manager(format!("{addr}"), Some("ben@ornek.com"), Some("gizli"));
    trust(&m, &der);
    let e = m
        .send_channel_notification("mail", "t", "m")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("AUTH PLAIN / LOGIN"), "{e}");
}

#[test]
fn endpoint_forms_and_plaintext_policy() {
    let p = |s: &str| SmtpEndpoint::parse(s).unwrap();
    assert_eq!(
        p("smtp.gmail.com"),
        SmtpEndpoint {
            host: "smtp.gmail.com".into(),
            port: 587,
            implicit_tls: false
        }
    );
    assert!(p("smtp.gmail.com:465").implicit_tls);
    assert!(p("smtps://smtp.mail.me.com").implicit_tls);
    assert_eq!(p("smtps://smtp.mail.me.com").port, 465);
    assert_eq!(p("smtp://smtp.office365.com:587/").port, 587);
    assert!(!p("smtp.gmail.com:587").plaintext_allowed());
    assert!(p("127.0.0.1:25").plaintext_allowed());
    assert!(p("localhost:2525").plaintext_allowed());
    assert!(p("[::1]:25").plaintext_allowed());
    for bad in ["http://x:25", "ali@smtp.x.com:25", "smtp.x.com:25/yol", ""] {
        assert!(SmtpEndpoint::parse(bad).is_err(), "{bad}");
    }
}
