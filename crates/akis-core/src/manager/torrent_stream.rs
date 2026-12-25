//! Sıralı indirilen torrent dosyalarını yerel HTTP Range akışıyla VLC / mpv oynatıcılarına
//! sunan yerel akış sunucusu (§13 #31).
//!
//! - Yalnızca `127.0.0.1` üzerinde dinler ve harici web sayfalarının (`Origin`) erişimini 403 ile reddeder.
//! - `GET /stream/{anahtar}/{torrent_id}/{file_index}` ve `HEAD` isteklerinde RFC 7233 `Range: bytes=start-end`
//!   (`206 Partial Content` + `Content-Range` + `Accept-Ranges: bytes`) destekler.
//! - İstenen torrenti otomatik olarak sıralı indirme (`sequential = true`) kipine alır.
//! - Yalnızca doğrulanıp diske yazılmış parçalar gönderilir: inmemiş parçada beklenir ve motor
//!   oynatıcının okuduğu yerden indirmeye geçer (ileri sarma). `PIECE_WAIT` boyunca yeni parça
//!   gelmezse bağlantı kapanır; oynatıcı yeniden ister.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use super::torrent::TorrentState;
use super::{Manager, ManagerError};

const STREAM_CHUNK: usize = 64 * 1024;
/// İnmemiş parça için en uzun bekleme.
const PIECE_WAIT: Duration = Duration::from_secs(60);
/// Parça hazır mı diye bakma aralığı.
const PIECE_POLL: Duration = Duration::from_millis(100);

/// "İzle" için dosyanın nasıl açılacağı.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchTarget {
    /// Bütün parçaları indi: dosyanın kendisi açılır.
    File(PathBuf),
    /// Hâlâ iniyor: akış adresi oynatıcıya verilir. İçindeki, dosyanın adı.
    Stream(String),
    /// Dosya seçilmemiş: parçaları hiç inmeyecek.
    NotSelected,
}

#[derive(Clone)]
pub struct TorrentStreamServer {
    pub addr: SocketAddr,
    /// Adresin tahmin edilemeyen parçası. Bir web sayfası `<video src>` ile `Origin` başlığı
    /// olmadan istek atabilir; anahtarı bilmeden hangi torrentin indiğini öğrenemez.
    key: Arc<str>,
    stop_tx: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl TorrentStreamServer {
    pub fn stream_url(&self, torrent_id: u64, file_index: usize) -> String {
        format!(
            "http://{}/stream/{}/{torrent_id}/{file_index}",
            self.addr, self.key
        )
    }

    /// Sonunda dosya adı olan adres: oynatıcı türü ve başlığı buradan tanır.
    pub fn named_url(&self, torrent_id: u64, file_index: usize, name: &str) -> String {
        let base = self.stream_url(torrent_id, file_index);
        let Ok(mut u) = url::Url::parse(&base) else {
            return base;
        };
        if let Ok(mut p) = u.path_segments_mut() {
            p.push(name);
        }
        u.into()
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
        "ts" | "m2ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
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
    /// "İzle": dosya tamsa kendisi, değilse akış. Duraklatılmış torrent sürdürülür; inerken
    /// izlenecekse sıralı kipe alınır.
    pub fn torrent_watch_target(
        &self,
        id: u64,
        file_index: usize,
    ) -> Result<WatchTarget, ManagerError> {
        let refuse = |s: &str| ManagerError::Refused(s.into());
        let tor = self
            .list_torrents()
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| refuse("Torrent bulunamadı."))?;
        let file = tor
            .files
            .get(file_index)
            .filter(|f| !f.pad && f.size > 0)
            .ok_or_else(|| refuse("Dosya bulunamadı."))?;
        let path = tor.file_disk_path(file);
        let start = super::bt_engine::file_starts(&tor)
            .get(file_index)
            .copied()
            .unwrap_or(0);
        let whole = tor.piece_length > 0
            && (start / tor.piece_length..=(start + file.size - 1) / tor.piece_length)
                .all(|p| tor.pieces_have.get(p as usize) == Some(&true));
        if whole && path.is_file() {
            return Ok(WatchTarget::File(path));
        }
        if !file.selected {
            return Ok(WatchTarget::NotSelected);
        }
        self.set_torrent_sequential(id, true)?;
        if matches!(tor.state, TorrentState::Paused | TorrentState::Error) {
            self.set_torrent_state(id, TorrentState::Downloading)?;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(WatchTarget::Stream(name))
    }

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
        let mut secret = [0u8; 16];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut secret)
            .map_err(|_| ManagerError::Refused("Rastgele anahtar üretilemedi.".into()))?;
        let key: Arc<str> = hex::encode(secret).into();
        let expected = key.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else { break };
                        let (m, key) = (mgr.clone(), expected.clone());
                        tokio::spawn(async move {
                            let _ = handle_stream_req(m, &key, stream).await;
                        });
                    }
                }
            }
        });

        Ok(TorrentStreamServer {
            addr,
            key,
            stop_tx: Arc::new(Mutex::new(Some(stop_tx))),
        })
    }
}

async fn handle_stream_req(mgr: Arc<Manager>, key: &str, mut sock: TcpStream) -> Result<(), ()> {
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

    let Some(rest) = path
        .strip_prefix("/stream/")
        .and_then(|p| p.strip_prefix(key))
        .and_then(|p| p.strip_prefix('/'))
    else {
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

    // Seçilmemiş dosyanın parçaları hiç inmez; beklemek yerine hemen söylenir.
    if !file_entry.selected || file_entry.pad {
        let _ = sock
            .write_all(b"HTTP/1.1 409 Conflict\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }
    if tor.piece_length == 0 {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }
    let disk_path = tor.file_disk_path(file_entry);
    // Dosyanın torrent bayt alanındaki başlangıcı: parça = (başlangıç + konum) / parça boyu.
    let file_start = super::bt_engine::file_starts(&tor)
        .get(fidx)
        .copied()
        .unwrap_or(0);
    let piece_len = tor.piece_length;
    // Boyut diskten değil torrentten: dosya henüz yok ya da seyrek olabilir.
    let total = file_entry.size;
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

    let mut file: Option<File> = None;
    let mut pos = start;
    let mut chunk = vec![0u8; STREAM_CHUNK];
    while pos <= end {
        // Bu konumun parçası inene kadar bekle; o parçanın sonunu aşma.
        let abs = file_start + pos;
        let piece = (abs / piece_len) as usize;
        if !wait_piece(&mgr, tid, piece, &sock).await {
            break;
        }
        let piece_end = (piece as u64 + 1) * piece_len - file_start; // dosya içi, hariç
        let want = (end + 1)
            .min(piece_end)
            .saturating_sub(pos)
            .min(STREAM_CHUNK as u64) as usize;
        if file.is_none() {
            let Ok(mut f) = File::open(&disk_path) else {
                break;
            };
            if f.seek(SeekFrom::Start(pos)).is_err() {
                break;
            }
            file = Some(f);
        }
        let f = file.as_mut().unwrap();
        let Ok(n) = f.read(&mut chunk[..want]) else {
            break;
        };
        if n == 0 {
            break;
        }
        if sock.write_all(&chunk[..n]).await.is_err() {
            break;
        }
        pos += n as u64;
    }
    Ok(())
}

/// Parça doğrulanıp diske yazılana dek bekler; beklerken motor bu parçadan indirir.
/// Torrent ya da parça yoksa, oynatıcı bağlantıyı kapattıysa (ileri sarınca) ya da `PIECE_WAIT`
/// dolarsa `false`: terk edilen istek odağı yeni istekten geri çekmemeli.
async fn wait_piece(mgr: &Arc<Manager>, tid: u64, piece: usize, sock: &TcpStream) -> bool {
    let deadline = tokio::time::Instant::now() + PIECE_WAIT;
    loop {
        match mgr.torrent_piece_ready(tid, piece) {
            Some(true) => return true,
            None => return false,
            Some(false) => {}
        }
        // Her turda: torrent beklerken başlamış olabilir, başka bir istek odağı kaydırmış olabilir.
        mgr.set_torrent_stream_focus(tid, piece);
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        match tokio::time::timeout(PIECE_POLL, sock.peek(&mut [0u8; 1])).await {
            Ok(Ok(0) | Err(_)) => return false,
            Ok(Ok(_)) => tokio::time::sleep(PIECE_POLL).await,
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use crate::manager::torrent::{TorrentAddOptions, create_torrent};

    #[tokio::test]
    async fn abandoned_request_stops_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("film.mp4");
        std::fs::write(&src, vec![7u8; 200_000]).unwrap();
        let (bytes, _) = create_torrent(&src, &[], Some(65_536), false, None).unwrap();
        let dl = dir.path().join("inen");
        std::fs::create_dir_all(&dl).unwrap();
        let m = Manager::new(Arc::new(Store::in_memory().unwrap()), dl.clone()).unwrap();
        let opts = TorrentAddOptions {
            save_dir: Some(dl),
            ..Default::default()
        };
        let id = m.add_torrent_bytes(&bytes, opts).unwrap().id;

        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        let (server, _) = l.accept().await.unwrap();
        // Oynatıcı bağlıyken inmemiş parça beklenir.
        let short = Duration::from_millis(400);
        assert!(
            tokio::time::timeout(short, wait_piece(&m, id, 1, &server))
                .await
                .is_err()
        );
        // Kapatınca bekleme hemen biter.
        drop(client);
        let r = tokio::time::timeout(Duration::from_secs(5), wait_piece(&m, id, 1, &server)).await;
        assert_eq!(r, Ok(false));
    }
}
