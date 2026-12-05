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
