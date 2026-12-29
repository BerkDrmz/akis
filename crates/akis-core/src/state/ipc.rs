//! Local process access. A second client never opens the database itself.
use super::*;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::time::Duration;

#[cfg(unix)]
#[path = "ipc_unix.rs"]
mod sys;
#[cfg(windows)]
#[path = "ipc_windows.rs"]
mod sys;
pub(super) use sys::{Listener, claim, private_dir};

/// Kilit başkasındayken sahibinin yanıt vermesi ya da kapanması bu kadar beklenir.
pub(super) const OWNER_TRIES: u32 = 50;
pub(super) const OWNER_PAUSE: Duration = Duration::from_millis(20);
/// Eski kayıtların taşınması en çok bu kadar beklenir.
pub(super) const IMPORT_LIMIT: Duration = Duration::from_secs(60);
const MAX: usize = 16 * 1024 * 1024;
/// İstemcinin yanıt için bekleyeceği en uzun süre.
const CALL_LIMIT: Duration = Duration::from_secs(10);
/// Sahibin bir istemciyi bekleyeceği en uzun süre.
const SERVE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize)]
enum Reply {
    Ok(serde_json::Value),
    NotFound(i64),
    NoQueue(i64),
    Error(String),
}
fn frame(bytes: &[u8]) -> io::Result<Vec<u8>> {
    if bytes.len() > MAX {
        return Err(io::Error::other("message too large"));
    }
    let mut out = Vec::with_capacity(bytes.len() + 4);
    out.extend((bytes.len() as u32).to_be_bytes());
    out.extend(bytes);
    Ok(out)
}
fn length(head: [u8; 4]) -> io::Result<usize> {
    let size = u32::from_be_bytes(head) as usize;
    if size > MAX {
        return Err(io::Error::other("message too large"));
    }
    Ok(size)
}
fn send(s: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    s.write_all(&frame(bytes)?)
}
fn recv(s: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut head = [0; 4];
    s.read_exact(&mut head)?;
    let mut data = vec![0; length(head)?];
    s.read_exact(&mut data)?;
    Ok(data)
}
/// Sahibin yanıtı. Dıştaki `None`: depo artık kullanılamıyor; içteki: istek anlaşılmadı.
fn answer(db: &Mutex<Engine>, bytes: &[u8]) -> Option<Option<Vec<u8>>> {
    let Ok(req) = serde_json::from_slice::<Request>(bytes) else {
        return Some(None);
    };
    let result = {
        let mut e = db.lock().ok()?;
        e.ready().and_then(|_| req.run(&mut e))
    };
    let reply = match result {
        Ok(v) => Reply::Ok(v),
        Err(StoreError::NoQueue(id)) => Reply::NoQueue(id),
        Err(StoreError::NotFound(id)) => Reply::NotFound(id),
        Err(e) => Reply::Error(e.to_string()),
    };
    Some(serde_json::to_vec(&reply).ok())
}
pub(super) struct Client {
    path: PathBuf,
    /// Sahibi kapandıysa depoyu bu süreç açar.
    own: std::sync::OnceLock<Owned>,
    taking: Mutex<()>,
}
/// İstek sahibine hiç ulaşmadı: dinleyen yok.
fn absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}
/// Karşı taraf konuşmanın ortasında kapandı (233: ERROR_PIPE_NOT_CONNECTED).
fn cut(e: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        e.kind(),
        BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof
    ) || (cfg!(windows) && e.raw_os_error() == Some(233))
}
/// İsteği gönderir. Yarıda kesilen istek uygulanmaz; sahibine hiç ulaşmamış sayılır.
fn deliver(s: &mut impl Write, req: &[u8]) -> io::Result<()> {
    send(s, req).map_err(|e| match cut(&e) {
        true => io::ErrorKind::NotFound.into(),
        false => e,
    })
}
impl Client {
    /// Tek deneme. `None`: sahibi henüz dinlemiyor ya da kapanıyor.
    pub(super) fn connect(path: &Path) -> Result<Option<Self>, StoreError> {
        let ask = serde_json::to_vec(&Request::SchemaVersion)?;
        private_dir(path)?;
        match sys::exchange(path, ask) {
            Ok(reply) if read::<i64>(&reply)? == SCHEMA_VERSION => Ok(Some(Self {
                path: path.to_owned(),
                own: Default::default(),
                taking: Default::default(),
            })),
            Ok(_) => Err(io::Error::other("incompatible version").into()),
            Err(e) if absent(&e) || cut(&e) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub(super) fn call<T: serde::de::DeserializeOwned>(
        &self,
        req: Request,
    ) -> Result<T, StoreError> {
        let raw = serde_json::to_vec(&req)?;
        let reads = req.reads();
        let mut tries = 0;
        loop {
            if let Some((db, _)) = self.own.get() {
                let reply = answer(db, &raw).flatten();
                return read(&reply.ok_or_else(|| io::Error::other("storage unavailable"))?);
            }
            private_dir(&self.path)?;
            // Never replay a write if the reply is lost.
            match sys::exchange(&self.path, raw.clone()) {
                Ok(reply) => return read(&reply),
                Err(e) if (absent(&e) || reads && cut(&e)) && tries < OWNER_TRIES => {
                    if tries > 0 {
                        std::thread::sleep(OWNER_PAUSE);
                    }
                    tries += 1;
                    self.take_over()?;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    /// Sahibi kapandı: kilit boşsa depoyu aç, sonrakilere de yanıt ver.
    fn take_over(&self) -> Result<(), StoreError> {
        let _one = self
            .taking
            .lock()
            .map_err(|_| io::Error::other("storage unavailable"))?;
        if self.own.get().is_some() || std::env::var_os("AKIS_FJALL_CLIENT").is_some() {
            return Ok(());
        }
        match own(&self.path) {
            Ok(Some(o)) => {
                let _ = self.own.set(o);
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(e) if closing(&e) => Ok(()),
            Err(e) => Err(e),
        }
    }
}
fn read<T: serde::de::DeserializeOwned>(reply: &[u8]) -> Result<T, StoreError> {
    match serde_json::from_slice(reply)? {
        Reply::Ok(v) => Ok(serde_json::from_value(v)?),
        Reply::NoQueue(id) => Err(StoreError::NoQueue(id)),
        Reply::NotFound(id) => Err(StoreError::NotFound(id)),
        Reply::Error(e) => Err(io::Error::other(e).into()),
    }
}
