//! Sıralı indirilen torrent dosyalarını yerel HTTP Range akışıyla VLC / mpv oynatıcılarına
//! sunan yerel akış sunucusu (§13 #31).
//!
//! - Yalnızca `127.0.0.1` üzerinde dinler ve harici web sayfalarının (`Origin`) erişimini 403 ile reddeder.
//! - `GET /stream/{torrent_id}/{file_index}` ve `HEAD` isteklerinde RFC 7233 `Range: bytes=start-end`
//!   (`206 Partial Content` + `Content-Range` + `Accept-Ranges: bytes`) destekler.
//! - İstenen torrenti otomatik olarak sıralı indirme (`sequential = true`) kipine alır.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use super::{Manager, ManagerError};

const STREAM_CHUNK: usize = 64 * 1024;

#[derive(Clone)]
pub struct TorrentStreamServer {
    pub addr: SocketAddr,
    stop_tx: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl TorrentStreamServer {
    pub fn stream_url(&self, torrent_id: u64, file_index: usize) -> String {
        format!("http://{}/stream/{torrent_id}/{file_index}", self.addr)
    }

    pub fn stop(&self) {
        if let Some(tx) = self.stop_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }
}

fn mime_for_path(p: &Path) -> &'static str {
    match p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

fn parse_byte_range(header: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (s_raw, e_raw) = first.split_once('-')?;
    if s_raw.is_empty() {
        let suffix: u64 = e_raw.parse().ok()?;
        let start = total.saturating_sub(suffix);
        Some((start, total - 1))
    } else {
        let start: u64 = s_raw.parse().ok()?;
        if start >= total {
            return None;
        }
        let end = if e_raw.is_empty() {
            total - 1
        } else {
            e_raw.parse::<u64>().ok()?.min(total - 1)
        };
        if end < start {
            None
        } else {
            Some((start, end))
        }
    }
}

impl Manager {
    /// §13 #31: Yalnızca localhost'ta dinleyen VLC / mpv uyumlu torrent HTTP Range akış sunucusunu başlatır.
    pub async fn start_torrent_stream_server(
        self: &Arc<Self>,
        port: u16,
    ) -> Result<TorrentStreamServer, ManagerError> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| ManagerError::Refused(format!("Torrent akış sunucusu açılamadı: {e}")))?;
        let addr = listener
            .local_addr()
            .map_err(|e| ManagerError::Refused(e.to_string()))?;
        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
        let mgr = Arc::clone(self);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else { break };
                        let m = mgr.clone();
                        tokio::spawn(async move {
                            let _ = handle_stream_req(m, stream).await;
                        });
                    }
                }
            }
        });

        Ok(TorrentStreamServer {
            addr,
            stop_tx: Arc::new(Mutex::new(Some(stop_tx))),
        })
    }
}

async fn handle_stream_req(mgr: Arc<Manager>, mut sock: TcpStream) -> Result<(), ()> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let head_end = loop {
        let n = tokio::time::timeout(Duration::from_secs(10), sock.read(&mut tmp))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 16 * 1024 {
            return Err(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]);
    let mut lines = head.lines();
    let first = lines.next().ok_or(())?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or(())?;
    let path = parts.next().ok_or(())?.split('?').next().unwrap_or("");
    let mut headers = HashMap::new();
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // Harici web sayfalarının yerel akışı okumasını engelle.
    if headers.contains_key("origin") {
        let _ = sock
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }

    if method != "GET" && method != "HEAD" {
        let _ = sock
            .write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }

    let Some(rest) = path.strip_prefix("/stream/") else {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };
    let mut segs = rest.split('/');
    let (Some(tid_s), Some(idx_s)) = (segs.next(), segs.next()) else {
        let _ = sock
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return Ok(());
    };
    let (Ok(tid), Ok(fidx)) = (tid_s.parse::<u64>(), idx_s.parse::<usize>()) else {
        let _ = sock
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return Ok(());
    };

    let Some(tor) = mgr.list_torrents().into_iter().find(|t| t.id == tid) else {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };
    let Some(file_entry) = tor.files.get(fidx) else {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    // Oynatma isteği geldiğinde torrenti sıralı indirme kipine al (ilk ve son parça önce).
    if !tor.sequential {
        let _ = mgr.set_torrent_sequential(tid, true);
    }

    let disk_path = tor.file_disk_path(file_entry);
    let Ok(meta) = std::fs::metadata(&disk_path) else {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };
    let total = meta.len();
    let mime = mime_for_path(&disk_path);

    let (status_line, start, end) = if let Some(rh) = headers.get("range") {
        let Some((s, e)) = parse_byte_range(rh, total) else {
            let msg = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(msg.as_bytes()).await;
            return Ok(());
        };
        ("206 Partial Content", s, e)
    } else {
        ("200 OK", 0, total.saturating_sub(1))
    };

    let len = if total == 0 { 0 } else { end - start + 1 };
    let mut resp_head = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\n"
    );
    if status_line.starts_with("206") {
        resp_head.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    resp_head.push_str("Connection: close\r\n\r\n");
    if sock.write_all(resp_head.as_bytes()).await.is_err() || method == "HEAD" || len == 0 {
        return Ok(());
    }

    let Ok(mut f) = File::open(disk_path) else {
        return Ok(());
    };
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Ok(());
    }
    let mut remaining = len;
    let mut chunk = vec![0u8; STREAM_CHUNK];
    while remaining > 0 {
        let want = (remaining as usize).min(STREAM_CHUNK);
        let Ok(n) = f.read(&mut chunk[..want]) else {
            break;
        };
        if n == 0 {
            break;
        }
        if sock.write_all(&chunk[..n]).await.is_err() {
            break;
        }
        remaining -= n as u64;
    }
    Ok(())
}
