//! Adlandırılmış kanal. Adı her açılışta rastgele üretilir ve yalnız profil klasöründe durur;
//! başka kullanıcı adı bilemez, kanalı önceden kapamaz. Uzak istemci kabul edilmez.
use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::time::timeout;

/// Kanalın adını taşıyan dosya.
const ADDRESS: &str = "native-1.pipe";
const PREFIX: &str = r"\\.\pipe\akis-fjall-";
/// winerror.h `ERROR_PIPE_BUSY`: boş örnek yok, sıra beklenir.
const PIPE_BUSY: i32 = 231;
/// winbase.h `SECURITY_IDENTIFICATION`: sahibi istemcinin yerine geçemez.
const IDENTIFICATION: u32 = 0x0001_0000;

pub(in crate::state) fn private_dir(path: &Path) -> io::Result<()> {
    // Klasör `%APPDATA%` altındadır; erişim hakkı oradan devralınır.
    if !path.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("a private profile directory is required"));
    }
    Ok(())
}
pub(in crate::state) fn claim(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.join("owner.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
fn open(path: &Path) -> io::Result<File> {
    let name = std::fs::read_to_string(path.join(ADDRESS))?;
    // Yarım yazılmış ad: sahibi henüz hazır değil.
    if name.len() != PREFIX.len() + 32 || !name.starts_with(PREFIX) {
        return Err(io::ErrorKind::NotFound.into());
    }
    let until = Instant::now() + CALL_LIMIT;
    loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(IDENTIFICATION)
            .open(&name)
        {
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(2));
            }
            r => return r,
        }
    }
}
/// Kanalda süre sınırı yoktur: yanıt gelmezse bekleyen iş parçacığı geride bırakılır.
pub(super) fn exchange(path: &Path, req: Vec<u8>) -> io::Result<Vec<u8>> {
    let mut pipe = open(path)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("akis-fjall-client".into())
        .spawn(move || {
            let _ = tx.send(deliver(&mut pipe, &req).and_then(|_| recv(&mut pipe)));
        })?;
    rx.recv_timeout(CALL_LIMIT)
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

pub(in crate::state) struct Listener {
    stop: Arc<tokio::sync::Notify>,
    worker: Option<std::thread::JoinHandle<()>>,
    _db: Arc<Mutex<Engine>>,
}
fn instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    ServerOptions::new()
        .first_pipe_instance(first)
        .reject_remote_clients(true)
        .create(name)
}
impl Listener {
    pub(in crate::state) fn start(path: &Path, db: Arc<Mutex<Engine>>) -> io::Result<Self> {
        use ring::rand::SecureRandom;
        let mut raw = [0; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut raw)
            .map_err(|_| io::Error::other("no randomness"))?;
        let name = format!("{PREFIX}{}", hex::encode(raw));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let first = {
            let _in = rt.enter();
            instance(&name, true)?
        };
        std::fs::write(path.join(ADDRESS), &name)?;
        let stop = Arc::new(tokio::sync::Notify::new());
        let (end, shared) = (stop.clone(), db.clone());
        let worker = std::thread::Builder::new()
            .name("akis-fjall-ipc".into())
            .spawn(move || rt.block_on(serve(first, &name, &end, &shared)))?;
        Ok(Self {
            stop,
            worker: Some(worker),
            _db: db,
        })
    }
}
async fn serve(
    mut server: NamedPipeServer,
    name: &str,
    end: &tokio::sync::Notify,
    db: &Mutex<Engine>,
) {
    // Kapanırken kanala girmiş olanlar yanıtsız bırakılmaz.
    let mut last = None;
    loop {
        let joined = if let Some(left) = &mut last {
            *left -= 1;
            match timeout(Duration::ZERO, server.connect()).await {
                Ok(r) if *left > 0 => r.is_ok(),
                _ => return,
            }
        } else {
            tokio::select! {
                biased;
                _ = end.notified() => {
                    last = Some(8);
                    continue;
                }
                r = server.connect() => r.is_ok(),
            }
        };
        // Sıradaki örnek yanıttan önce açılır: araya giren istemci "sahip yok" sanmasın.
        let next = loop {
            match instance(name, false) {
                Ok(next) => break next,
                Err(_) => tokio::select! {
                    _ = end.notified() => return,
                    _ = tokio::time::sleep(Duration::from_millis(20)) => {}
                },
            }
        };
        let mut pipe = std::mem::replace(&mut server, next);
        if !joined {
            continue;
        }
        let Ok(Ok(req)) = timeout(SERVE_LIMIT, read(&mut pipe)).await else {
            continue;
        };
        let reply = match answer(db, &req) {
            Some(Some(reply)) => reply,
            Some(None) => continue,
            None => return,
        };
        if let Ok(reply) = frame(&reply)
            && let Ok(Ok(())) = timeout(SERVE_LIMIT, pipe.write_all(&reply)).await
        {
            // Kanal erken kapanırsa okunmamış yanıt yitebilir: istemcinin kapatması beklenir.
            let _ = timeout(SERVE_LIMIT, pipe.read_u8()).await;
        }
    }
}
async fn read(pipe: &mut NamedPipeServer) -> io::Result<Vec<u8>> {
    let mut head = [0; 4];
    pipe.read_exact(&mut head).await?;
    let mut data = vec![0; length(head)?];
    pipe.read_exact(&mut data).await?;
    Ok(data)
}
impl Drop for Listener {
    fn drop(&mut self) {
        // Adres dosyası silinmez: silinmekte olan dosyayı sıradaki sahip açamaz. Kanal gidince eski
        // ad zaten kimseye ulaşmaz.
        self.stop.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
