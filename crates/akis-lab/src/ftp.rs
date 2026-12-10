//! Yalnızca 127.0.0.1'de dinleyen FTP / FTPS test sunucusu (A14).
//!
//! Komutlar: USER, PASS, AUTH TLS, PBSZ, PROT, SYST, FEAT, PWD, CWD, TYPE, SIZE, MDTM,
//! EPSV, PASV, EPRT, PORT, REST, RETR, ABOR, NOOP, OPTS, QUIT. Giriş klasörü `/home/akis`;
//! göreli yollar oradan, `/` ile başlayanlar kökten çözülür.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub const HOME: &str = "/home/akis";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tls {
    /// Şifresiz; AUTH TLS reddedilir.
    #[default]
    None,
    /// AUTH TLS ile isteğe bağlı şifreleme (ftpes / ftp).
    Explicit,
    /// AUTH TLS ve PROT P olmadan giriş ve veri yok.
    Required,
    /// Bağlanır bağlanmaz TLS (ftps://, 990).
    Implicit,
}

#[derive(Debug, Clone, Default)]
pub struct FtpFaults {
    /// Kullanıcı adı ve parola; `None` ise anonim giriş.
    pub login: Option<(String, String)>,
    pub tls: Tls,
    /// PASV / EPSV kapalı (yalnızca etkin kip).
    pub no_passive: bool,
    /// Yalnızca EPSV kapalı: istemci PASV'a düşmeli (PASV yanıtındaki IP sahte).
    pub no_epsv: bool,
    /// Aynı anda en çok bu kadar oturum; fazlası 421. 0 = sınırsız.
    pub max_sessions: usize,
    /// Veri bağlantısı başına hız (bayt/sn). 0 = sınırsız.
    pub rate: u64,
    /// MDTM yanıtı (`YYYYMMDDHHMMSS`); boşsa `20250101120000`.
    pub mtime: Option<String>,
    /// İlk veri bağlantısı bu kadar bayttan sonra kesilir.
    pub drop_first_after: Option<u64>,
}

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

pub struct FtpLab {
    pub port: u16,
    files: Files,
    faults: Arc<Mutex<FtpFaults>>,
    commands: Arc<Mutex<Vec<String>>>,
    /// Aynı anda açık en çok oturum.
    pub peak: Arc<AtomicUsize>,
    pub cert_der: Vec<u8>,
}

impl FtpLab {
    /// `ftp://127.0.0.1:port/<yol>` (şema `scheme`).
    pub fn url(&self, scheme: &str, path: &str) -> String {
        format!("{scheme}://127.0.0.1:{}/{path}", self.port)
    }

    /// Dosyayı ekler ya da değiştirir (mutlak yol).
    pub fn put(&self, path: &str, body: Vec<u8>) {
        self.files.lock().unwrap().insert(path.into(), body);
    }

    pub fn set_mtime(&self, m: &str) {
        self.faults.lock().unwrap().mtime = Some(m.into());
    }

    /// Gelen komutlar (PASS değeri gizli).
    pub fn commands(&self) -> Vec<String> {
        self.commands.lock().unwrap().clone()
    }
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

pub async fn start(files: Vec<(&str, Vec<u8>)>, faults: FtpFaults) -> FtpLab {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
        .expect("sertifika");
    let der = ck.cert.der().to_vec();
    let key = rustls::pki_types::PrivateKeyDer::try_from(ck.signing_key.serialize_der()).unwrap();
    #[allow(deprecated)]
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![der.clone().into()], key)
    .expect("tls");
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().unwrap().port();
    let files: Files = Arc::new(Mutex::new(
        files.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ));
    let faults = Arc::new(Mutex::new(faults));
    let commands = Arc::new(Mutex::new(Vec::new()));
    let peak = Arc::new(AtomicUsize::new(0));
    let live = Arc::new(AtomicUsize::new(0));
    let data_conns = Arc::new(AtomicUsize::new(0));
    {
        let (files, faults, commands, peak) = (
            files.clone(),
            faults.clone(),
            commands.clone(),
            peak.clone(),
        );
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let s = Session {
                    files: files.clone(),
                    faults: faults.lock().unwrap().clone(),
                    commands: commands.clone(),
                    acceptor: acceptor.clone(),
                    data_conns: data_conns.clone(),
                };
                let (live, peak) = (live.clone(), peak.clone());
                tokio::spawn(async move {
                    let n = live.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(n, Ordering::SeqCst);
                    let _ = s.run(sock, n).await;
                    live.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }
    FtpLab {
        port,
        files,
        faults,
        commands,
        peak,
        cert_der: der,
    }
}

struct Session {
    files: Files,
    faults: FtpFaults,
    commands: Arc<Mutex<Vec<String>>>,
    acceptor: tokio_rustls::TlsAcceptor,
    data_conns: Arc<AtomicUsize>,
}

enum Data {
    None,
    Passive(TcpListener),
    Active(SocketAddr),
}

async fn reply(w: &mut (impl AsyncWrite + Unpin), line: &str) -> std::io::Result<()> {
    w.write_all(format!("{line}\r\n").as_bytes()).await?;
    w.flush().await
}

impl Session {
    async fn run(self, sock: TcpStream, n: usize) -> std::io::Result<()> {
        let mut ctl: Box<dyn Io> = if self.faults.tls == Tls::Implicit {
            Box::new(self.acceptor.accept(sock).await?)
        } else {
            Box::new(sock)
        };
        if self.faults.max_sessions > 0 && n > self.faults.max_sessions {
            return reply(&mut ctl, "421 Too many connections from this IP").await;
        }
        reply(&mut ctl, "220 Akis lab FTP").await?;
        let mut secure = self.faults.tls == Tls::Implicit;
        let mut prot_p = false;
        let mut user: Option<String> = None;
        let mut logged = false;
        let mut cwd = HOME.to_string();
        let mut rest = 0u64;
        let mut data = Data::None;
        let mut r = BufReader::new(ctl);
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            let line = line.trim_end().to_string();
            let (cmd, arg) = line.split_once(' ').unwrap_or((&line, ""));
            let cmd = cmd.to_ascii_uppercase();
            self.commands.lock().unwrap().push(if cmd == "PASS" {
                "PASS ***".into()
            } else {
                line.clone()
            });
            let w = r.get_mut();
            let need_tls = self.faults.tls == Tls::Required && !secure;
            match cmd.as_str() {
                "AUTH" if arg.eq_ignore_ascii_case("TLS") || arg.eq_ignore_ascii_case("SSL") => {
                    if self.faults.tls == Tls::None || secure {
                        reply(w, "502 AUTH not supported").await?;
                        continue;
                    }
                    reply(w, "234 Proceed with negotiation").await?;
                    let inner = r.into_inner();
                    let tls: Box<dyn Io> = Box::new(self.acceptor.accept(inner).await?);
                    r = BufReader::new(tls);
                    secure = true;
                }
                "PBSZ" => reply(w, "200 PBSZ=0").await?,
                "PROT" => {
                    prot_p = arg.eq_ignore_ascii_case("P");
                    if !prot_p && self.faults.tls == Tls::Required {
                        reply(w, "521 Data must be protected").await?;
                    } else {
                        reply(w, "200 PROT ok").await?;
                    }
                }
                "USER" if need_tls => reply(w, "530 Use AUTH TLS first").await?,
                "USER" => {
                    user = Some(arg.to_string());
                    reply(w, "331 Password required").await?;
                }
                "PASS" => {
                    let ok = match &self.faults.login {
                        None => true,
                        Some((u, p)) => user.as_deref() == Some(u) && arg == p,
                    };
                    logged = ok;
                    reply(
                        w,
                        if ok {
                            "230 Logged in"
                        } else {
                            "530 Login incorrect"
                        },
                    )
                    .await?;
                }
                "QUIT" => return reply(w, "221 Bye").await,
                "NOOP" => reply(w, "200 NOOP ok").await?,
                "OPTS" => reply(w, "200 OPTS ok").await?,
                "FEAT" => {
                    let auth = if self.faults.tls == Tls::None {
                        ""
                    } else {
                        " AUTH TLS\r\n PBSZ\r\n PROT\r\n"
                    };
                    let text = format!(
                        "211-Features:\r\n{auth} SIZE\r\n MDTM\r\n REST STREAM\r\n EPSV\r\n UTF8\r\n211 End"
                    );
                    reply(w, &text).await?;
                }
                _ if !logged => reply(w, "530 Please login").await?,
                "SYST" => reply(w, "215 UNIX Type: L8").await?,
                "PWD" => reply(w, &format!("257 \"{cwd}\"")).await?,
                "CWD" => {
                    cwd = resolve(&cwd, arg);
                    reply(w, "250 OK").await?;
                }
                "TYPE" => reply(w, "200 Type set").await?,
                "SIZE" => {
                    let len = self
                        .files
                        .lock()
                        .unwrap()
                        .get(&resolve(&cwd, arg))
                        .map(Vec::len);
                    match len {
                        Some(n) => reply(w, &format!("213 {n}")).await?,
                        None => reply(w, "550 No such file").await?,
                    }
                }
                "MDTM" => {
                    let exists = self.files.lock().unwrap().contains_key(&resolve(&cwd, arg));
                    if exists {
                        let m = self
                            .faults
                            .mtime
                            .clone()
                            .unwrap_or_else(|| "20250101120000".into());
                        reply(w, &format!("213 {m}")).await?;
                    } else {
                        reply(w, "550 No such file").await?;
                    }
                }
                "EPSV" | "PASV" if self.faults.no_passive => {
                    reply(w, "502 Passive mode disabled").await?
                }
                "EPSV" if self.faults.no_epsv => reply(w, "502 EPSV disabled").await?,
                "EPSV" | "PASV" => {
                    let l = TcpListener::bind("127.0.0.1:0").await?;
                    let p = l.local_addr()?.port();
                    data = Data::Passive(l);
                    if cmd == "EPSV" {
                        reply(w, &format!("229 Entering Extended Passive Mode (|||{p}|)")).await?;
                    } else {
                        // Başka bir adres bildir: istemci kontrol bağlantısının adresini kullanmalı.
                        reply(
                            w,
                            &format!(
                                "227 Entering Passive Mode (10,9,8,7,{},{})",
                                p >> 8,
                                p & 255
                            ),
                        )
                        .await?;
                    }
                }
                "PORT" => {
                    let v: Vec<u16> = arg
                        .split(',')
                        .filter_map(|x| x.trim().parse().ok())
                        .collect();
                    if v.len() == 6 {
                        let ip = format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3]);
                        data = Data::Active(format!("{ip}:{}", v[4] * 256 + v[5]).parse().unwrap());
                        reply(w, "200 PORT ok").await?;
                    } else {
                        reply(w, "501 Bad PORT").await?;
                    }
                }
                "EPRT" => {
                    let parts: Vec<&str> = arg.split('|').collect();
                    match (
                        parts.get(2),
                        parts.get(3).and_then(|p| p.parse::<u16>().ok()),
                    ) {
                        (Some(ip), Some(p)) => {
                            let ip = if ip.contains(':') {
                                format!("[{ip}]")
                            } else {
                                ip.to_string()
                            };
                            data = Data::Active(format!("{ip}:{p}").parse().unwrap());
                            reply(w, "200 EPRT ok").await?;
                        }
                        _ => reply(w, "501 Bad EPRT").await?,
                    }
                }
                "REST" => {
                    rest = arg.trim().parse().unwrap_or(0);
                    reply(w, &format!("350 Restarting at {rest}")).await?;
                }
                "ABOR" => reply(w, "225 No transfer to abort").await?,
                "RETR" => {
                    let body = self.files.lock().unwrap().get(&resolve(&cwd, arg)).cloned();
                    let Some(body) = body else {
                        reply(w, "550 No such file").await?;
                        continue;
                    };
                    if self.faults.tls == Tls::Required && !prot_p {
                        reply(w, "521 PROT P required").await?;
                        continue;
                    }
                    let sock = match std::mem::replace(&mut data, Data::None) {
                        Data::None => {
                            reply(w, "425 Use PASV or PORT first").await?;
                            continue;
                        }
                        Data::Passive(l) => {
                            reply(w, "150 Opening BINARY data connection").await?;
                            match tokio::time::timeout(Duration::from_secs(10), l.accept()).await {
                                Ok(Ok((s, _))) => s,
                                _ => {
                                    reply(r.get_mut(), "425 No data connection").await?;
                                    continue;
                                }
                            }
                        }
                        Data::Active(addr) => {
                            reply(w, "150 Opening BINARY data connection").await?;
                            match TcpStream::connect(addr).await {
                                Ok(s) => s,
                                Err(_) => {
                                    reply(r.get_mut(), "425 Cannot open data connection").await?;
                                    continue;
                                }
                            }
                        }
                    };
                    let nth = self.data_conns.fetch_add(1, Ordering::SeqCst);
                    let limit = (nth == 0).then_some(self.faults.drop_first_after).flatten();
                    let start = (rest as usize).min(body.len());
                    rest = 0;
                    let mut out: Box<dyn Io> = if prot_p {
                        match self.acceptor.accept(sock).await {
                            Ok(t) => Box::new(t),
                            Err(_) => continue,
                        }
                    } else {
                        Box::new(sock)
                    };
                    // Veri gönderilirken denetim bağlantısı da okunur: ABOR gelirse durulur.
                    let mut aborted = false;
                    let mut next = String::new();
                    let finished = {
                        let send = send_body(&mut out, &body[start..], self.faults.rate, limit);
                        tokio::pin!(send);
                        loop {
                            tokio::select! {
                                res = &mut send => break res,
                                n = r.read_line(&mut next) => {
                                    if n.unwrap_or(0) == 0 { return Ok(()); }
                                    if next.trim().eq_ignore_ascii_case("ABOR") {
                                        self.commands.lock().unwrap().push("ABOR".into());
                                        aborted = true;
                                        break Err(std::io::Error::other("abor"));
                                    }
                                    next.clear();
                                }
                            }
                        }
                    };
                    drop(out);
                    let w = r.get_mut();
                    match (finished, aborted) {
                        (_, true) => {
                            reply(w, "426 Transfer aborted").await?;
                            reply(w, "226 ABOR successful").await?;
                        }
                        (Ok(()), false) => reply(w, "226 Transfer complete").await?,
                        (Err(_), false) => {
                            reply(w, "426 Connection closed; transfer aborted").await?
                        }
                    }
                }
                _ => reply(w, "502 Command not implemented").await?,
            }
        }
    }
}

async fn send_body(
    out: &mut Box<dyn Io>,
    body: &[u8],
    rate: u64,
    limit: Option<u64>,
) -> std::io::Result<()> {
    let chunk = if rate > 0 {
        (rate / 20).clamp(1024, 64 << 10) as usize
    } else {
        64 << 10
    };
    let mut sent = 0u64;
    for piece in body.chunks(chunk) {
        if let Some(l) = limit
            && sent + piece.len() as u64 > l
        {
            let n = (l - sent) as usize;
            out.write_all(&piece[..n]).await?;
            return Err(std::io::Error::other("kesildi"));
        }
        out.write_all(piece).await?;
        sent += piece.len() as u64;
        if rate > 0 {
            tokio::time::sleep(Duration::from_secs_f64(piece.len() as f64 / rate as f64)).await;
        }
    }
    out.shutdown().await
}

fn resolve(cwd: &str, arg: &str) -> String {
    let arg = arg.trim();
    if arg.starts_with('/') {
        arg.to_string()
    } else {
        format!("{}/{arg}", cwd.trim_end_matches('/'))
    }
}
