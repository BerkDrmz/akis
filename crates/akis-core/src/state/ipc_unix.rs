//! Yerel soket: `/tmp` altında, yalnız kullanıcının açabildiği klasörde.
use super::*;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
const SOCKET: &str = "native-1.sock";
pub(in crate::state) fn private_dir(path: &Path) -> io::Result<()> {
    let m = path.symlink_metadata()?;
    // SAFETY: geteuid has no preconditions.
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(io::Error::other("a private profile directory is required"));
    }
    Ok(())
}
// Darwin limits sockaddr_un paths. Use the profile directory identity rather
// than truncating a path or sharing a predictable, world-writable socket.
fn socket_path(path: &Path, start: bool) -> io::Result<PathBuf> {
    let m = path.symlink_metadata()?;
    let dir = PathBuf::from("/tmp").join(format!("ak16-{:x}-{:x}-{:x}", m.uid(), m.dev(), m.ino()));
    if start {
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    private_dir(&dir)?;
    Ok(dir.join(SOCKET))
}
pub(in crate::state) fn claim(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path.join("owner.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
pub(super) fn exchange(path: &Path, req: Vec<u8>) -> io::Result<Vec<u8>> {
    let mut s = UnixStream::connect(socket_path(path, false)?)?;
    // macOS, karşı tarafı kapanmış sokette bu ayarlara EINVAL döner. İstek daha gönderilmedi: sahibine
    // ulaşmamış sayılır, yazma da güvenle yinelenir.
    s.set_read_timeout(Some(CALL_LIMIT))
        .and_then(|_| s.set_write_timeout(Some(CALL_LIMIT)))
        .map_err(|e| match e.raw_os_error() {
            Some(libc::EINVAL) => io::ErrorKind::NotFound.into(),
            _ => e,
        })?;
    deliver(&mut s, &req)?;
    recv(&mut s)
}
pub(in crate::state) struct Listener {
    socket: PathBuf,
    done: Arc<AtomicBool>,
    /// Kapanışta dinleyen soketi geri verir; soket dosyası kalkmadan kapanmamalı.
    worker: Option<std::thread::JoinHandle<Option<UnixListener>>>,
    _db: Arc<Mutex<Engine>>,
}
impl Listener {
    pub(in crate::state) fn start(path: &Path, db: Arc<Mutex<Engine>>) -> io::Result<Self> {
        let socket = socket_path(path, true)?;
        if let Ok(m) = socket.symlink_metadata() {
            if !m.file_type().is_socket() {
                return Err(io::Error::other("socket path occupied"));
            }
            std::fs::remove_file(&socket)?;
        }
        let listener = UnixListener::bind(&socket)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        let done = Arc::new(AtomicBool::new(false));
        let end = done.clone();
        let shared = db.clone();
        let worker = std::thread::Builder::new()
            .name("akis-fjall-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if end.load(Ordering::Acquire) {
                        return Some(listener);
                    }
                    let Ok(mut s) = stream else { continue };
                    let timeout = Some(SERVE_LIMIT);
                    if s.set_read_timeout(timeout).is_err() || s.set_write_timeout(timeout).is_err()
                    {
                        continue;
                    }
                    let Ok(req) = recv(&mut s) else { continue };
                    match answer(&shared, &req) {
                        Some(Some(reply)) => {
                            let _ = send(&mut s, &reply);
                        }
                        Some(None) => continue,
                        None => break,
                    }
                }
                None
            })?;
        Ok(Self {
            done,
            socket,
            worker: Some(worker),
            _db: db,
        })
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        let listener = match UnixStream::connect(&self.socket) {
            Ok(_) => (self.worker.take()).and_then(|w| w.join().ok().flatten()),
            Err(_) => None,
        };
        let _ = std::fs::remove_file(&self.socket);
        // Dinleyen soket kapanırken bağlanan süreç macOS'ta ne yanıt ne kapanış görüyor, zaman
        // aşımına dek bekliyordu. Dosya kalktı, yenisi gelemez; sıradakiler burada kapatılır.
        if let Some(listener) = listener.filter(|l| l.set_nonblocking(true).is_ok()) {
            while listener.accept().is_ok() {}
        }
        if let Some(dir) = self.socket.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}
