//! Yalnızca 127.0.0.1'e bağlanan, hata enjekte eden HTTP/1.1 Range sunucusu.
//! MDM'in benchmark senaryolarını (hız, gecikme, yavaş bağlantı, bağlantı sınırı, kopma) üretir.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// Bağlantı başına hız (bayt/sn). 0 = sınırsız.
    pub rate: u64,
    /// Her yanıt öncesi gecikme.
    pub latency: Duration,
    /// Her `slow_every`'inci bağlantı `slow_rate` hızında.
    pub slow_every: usize,
    pub slow_rate: u64,
    /// Aynı anda en çok bu kadar bağlantı; fazlası 503 alır. 0 = sınırsız.
    pub max_conns: usize,
    /// Her `drop_every`'inci bağlantı `drop_after` bayttan sonra kesilir.
    pub drop_every: usize,
    pub drop_after: u64,
    /// Range başlığını yok say (200 ile tamamını gönder).
    pub ignore_ranges: bool,
}

pub struct Lab {
    pub addr: std::net::SocketAddr,
    pub sent: Arc<AtomicU64>,
    pub connections: Arc<AtomicUsize>,
}

impl Lab {
    pub fn url(&self, name: &str) -> String {
        format!("http://{}/{name}", self.addr)
    }
}

/// Deterministik içerik: bayt i = (i * 31 + 7) mod 251.
pub fn content(size: u64) -> Vec<u8> {
    (0..size).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

pub async fn start(body: Vec<u8>, faults: Faults) -> Lab {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let body = Arc::new(body);
    let sent = Arc::new(AtomicU64::new(0));
    let connections = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let (s, c) = (sent.clone(), connections.clone());
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                break;
            };
            let n = c.fetch_add(1, Ordering::SeqCst) + 1;
            let (body, faults, sent, active) =
                (body.clone(), faults.clone(), s.clone(), active.clone());
            tokio::spawn(async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = serve(sock, n, now, &body, &faults, &sent).await;
                active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Lab {
        addr,
        sent,
        connections,
    }
}

async fn serve(
    sock: TcpStream,
    n: usize,
    active: usize,
    body: &[u8],
    f: &Faults,
    sent: &AtomicU64,
) -> std::io::Result<()> {
    let (r, mut w) = sock.into_split();
    let mut r = BufReader::new(r);
    loop {
        let mut range = None;
        let mut line = String::new();
        if r.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).await? == 0 || h == "\r\n" {
                break;
            }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
                let v = v.trim();
                let (a, b) = v.split_once('-').unwrap_or((v, ""));
                range = Some((a.parse::<u64>().unwrap_or(0), b.parse::<u64>().ok()));
            }
        }
        if !f.latency.is_zero() {
            tokio::time::sleep(f.latency).await;
        }
        if f.max_conns > 0 && active > f.max_conns {
            w.write_all(b"HTTP/1.1 503 Service Unavailable\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            return Ok(());
        }
        let size = body.len() as u64;
        let (start, end, head) = match range {
            Some((a, b)) if !f.ignore_ranges && a < size => {
                let end = b.map(|b| b + 1).unwrap_or(size).min(size);
                (
                    a,
                    end,
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{}/{size}\r\n",
                        end - 1
                    ),
                )
            }
            _ => (0, size, "HTTP/1.1 200 OK\r\n".to_string()),
        };
        let head = format!(
            "{head}Content-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"lab-1\"\r\nContent-Type: application/octet-stream\r\n\r\n",
            end - start
        );
        w.write_all(head.as_bytes()).await?;
        let rate = if f.slow_every > 0 && n.is_multiple_of(f.slow_every) {
            f.slow_rate
        } else {
            f.rate
        };
        let drop_at = (f.drop_every > 0 && n.is_multiple_of(f.drop_every)).then_some(f.drop_after);
        let t0 = tokio::time::Instant::now();
        let mut off = start;
        let mut this = 0u64;
        while off < end {
            let chunk = (end - off).min(16 * 1024);
            w.write_all(&body[off as usize..(off + chunk) as usize])
                .await?;
            off += chunk;
            this += chunk;
            sent.fetch_add(chunk, Ordering::Relaxed);
            if drop_at.is_some_and(|d| this >= d) {
                return Ok(());
            }
            if rate > 0 {
                let due = Duration::from_secs_f64(this as f64 / rate as f64);
                tokio::time::sleep_until(t0 + due).await;
            }
        }
    }
}

/// Test proxy'si: kaç bağlantı geldiğini sayar.
pub struct ProxyLab {
    pub addr: std::net::SocketAddr,
    pub connections: Arc<AtomicUsize>,
}

/// Düz HTTP ileri proxy'si (mutlak biçimli istek). Hedef her zaman `127.0.0.1:<istekteki port>`.
pub async fn http_proxy() -> ProxyLab {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let c = connections.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut sock = BufReader::new(sock);
                let mut line = String::new();
                if sock.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                // "GET http://host:port/yol HTTP/1.1"
                let port = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|u| u.strip_prefix("http://"))
                    .and_then(|r| r.split('/').next())
                    .and_then(|hp| hp.rsplit_once(':'))
                    .and_then(|(_, p)| p.parse::<u16>().ok());
                let Some(port) = port else { return };
                let Ok(mut up) = TcpStream::connect(("127.0.0.1", port)).await else {
                    return;
                };
                if up.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
                // Okunmuş ama tüketilmemiş baytlar da iletilmeli.
                let buffered = sock.buffer().to_vec();
                let _ = up.write_all(&buffered).await;
                let mut inner = sock.into_inner();
                let _ = tokio::io::copy_bidirectional(&mut inner, &mut up).await;
            });
        }
    });
    ProxyLab { addr, connections }
}

/// En küçük SOCKS5 proxy'si (kimlik doğrulamasız, yalnızca CONNECT). Alan adı gelirse
/// `127.0.0.1`'e çözer: `socks5h` ile adın gerçekten proxy'de çözüldüğünü sınamak için.
pub async fn socks5_proxy() -> ProxyLab {
    use tokio::io::AsyncReadExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let c = connections.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                if sock.read_exact(&mut head).await.is_err() || head[0] != 5 {
                    return;
                }
                let mut methods = vec![0u8; head[1] as usize];
                if sock.read_exact(&mut methods).await.is_err()
                    || sock.write_all(&[5, 0]).await.is_err()
                {
                    return;
                }
                let mut req = [0u8; 4];
                if sock.read_exact(&mut req).await.is_err() || req[1] != 1 {
                    return;
                }
                let skip = match req[3] {
                    1 => 4,
                    4 => 16,
                    3 => {
                        let mut n = [0u8; 1];
                        if sock.read_exact(&mut n).await.is_err() {
                            return;
                        }
                        n[0] as usize
                    }
                    _ => return,
                };
                let mut rest = vec![0u8; skip + 2];
                if sock.read_exact(&mut rest).await.is_err() {
                    return;
                }
                let port = u16::from_be_bytes([rest[skip], rest[skip + 1]]);
                let Ok(mut up) = TcpStream::connect(("127.0.0.1", port)).await else {
                    let _ = sock.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                    return;
                };
                if sock
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut sock, &mut up).await;
            });
        }
    });
    ProxyLab { addr, connections }
}
