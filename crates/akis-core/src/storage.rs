//! Geçici `.akis.part` dosyası, konumlu yazma, özet ve atomik yayımlama.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

pub const PART_SUFFIX: &str = ".akis.part";

pub struct PartFile {
    file: File,
    path: PathBuf,
    _claim: Claim,
}

/// Bu süreçte süren indirmelerin geçici dosyaları (küçük harfli yol: büyük/küçük harf
/// duyarsız dosya sistemlerinde `A` ile `a` aynı dosyadır).
static CLAIMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Geçici dosya adının sahipliği; düşünce ad serbest kalır.
struct Claim(String);

impl Drop for Claim {
    fn drop(&mut self) {
        CLAIMED.lock().unwrap().retain(|k| *k != self.0);
    }
}

impl PartFile {
    /// Şimdiye dek yazılan veri, bundan sonra yazılacak devam kaydından önce diske iner:
    /// elektrik kesilirse kayıt, diskte olmayan bir aralığı tamam saymasın.
    pub(crate) fn order_writes(&self) -> io::Result<()> {
        order(&self.file)
    }

    /// Arkada yazdırma için ayrı tanıtıcı: uzun sürse de geçici adı ([`Self::claim`]) tutmaz.
    pub(crate) fn handle(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    /// Hedef klasörde `<ad>.akis.part` dosyasını bu indirme için alır (yoksa oluşturur). Aynı
    /// klasörde aynı adı süren başka bir indirme kullanıyorsa `None`: iki indirme tek geçici
    /// dosyaya yazıp birbirini bozmasın. Bu süreç içinde her yerde, Unix'te başka süreçlere
    /// karşı da (dosya kilidi). Windows'ta kilit kullanılmaz: zorunlu kilit özetin okumasını
    /// engellerdi.
    pub fn claim(dir: &Path, name: &str) -> io::Result<Option<Self>> {
        let path = dir.join(format!("{name}{PART_SUFFIX}"));
        let key = path.to_string_lossy().to_lowercase();
        {
            let mut claimed = CLAIMED.lock().unwrap();
            if claimed.contains(&key) {
                return Ok(None);
            }
            claimed.push(key.clone());
        }
        let claim = Claim(key);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        // Kilit desteklenmiyorsa (bazı ağ dosya sistemleri) yalnızca süreç içi koruma kalır.
        #[cfg(unix)]
        if let Err(std::fs::TryLockError::WouldBlock) = file.try_lock() {
            return Ok(None);
        }
        Ok(Some(Self {
            file,
            path,
            _claim: claim,
        }))
    }

    /// Boyut biliniyorsa yer ayırır.
    pub fn reserve(&self, size: Option<u64>) -> io::Result<()> {
        match size {
            Some(size) => preallocate(&self.file, size),
            None => Ok(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        write_all_at(&self.file, buf, offset)
    }

    /// Publish only after the data has reached the filesystem's full sync boundary.
    pub fn sync(&self) -> io::Result<()> {
        #[cfg(windows)]
        set_sparse(&self.file, false);
        self.file.sync_all()
    }

    /// İndirme bitti, dosya yayımlanacak: içeriği diske inmeden asıl adını almaz. Yoksa elektrik
    /// kesilince adı doğru, içi bozuk dosya kalır (NTFS'te görüldü). Aktarım sürerken arkadan
    /// yazdırıldığı için (`download::Checkpoint`) burada bekleyen veri azdır.
    pub fn finish(&self) -> io::Result<()> {
        self.sync()
    }

    /// HTTP küçük dosyaları aynı dizinde yeniden adlandırır. Sıralama
    /// engeli tek başına kalıcılık sağlamaz: PublishSync son tam yazmayı tutar.
    pub(crate) fn prepare_publish(&self, _size: u64) -> io::Result<PublishSync> {
        #[cfg(target_os = "macos")]
        if _size <= 16 << 20
            && local_apfs(&self.file)
            && let Some(parent) = self.path.parent()
        {
            let directory = File::open(parent)?;
            use std::os::unix::fs::MetadataExt;
            if directory.metadata()?.dev() == self.file.metadata()?.dev() {
                match drive_sync(&self.file, libc::F_BARRIERFSYNC) {
                    Ok(()) => return Ok(PublishSync::Ordered(directory)),
                    Err(e)
                        if matches!(
                            e.raw_os_error(),
                            Some(libc::ENOTSUP | libc::EINVAL | libc::ENOTTY | libc::EOPNOTSUPP)
                        ) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        self.finish()?;
        Ok(PublishSync::Standard)
    }

    pub fn set_len(&self, len: u64) -> io::Result<()> {
        self.file.set_len(len)
    }
}

#[cfg(unix)]
fn write_all_at(f: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.write_all_at(buf, offset)
}

#[cfg(windows)]
fn write_all_at(f: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    if f.metadata()?.len() >= size {
        return Ok(());
    }
    let mut store = libc::fstore_t {
        fst_flags: libc::F_ALLOCATECONTIG,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: size as libc::off_t,
        fst_bytesalloc: 0,
    };
    // Bitişik yer yoksa bitişik olmayan ayırmayı dene; ikisi de başarısızsa set_len yeterli.
    unsafe {
        if libc::fcntl(f.as_raw_fd(), libc::F_PREALLOCATE, &store) == -1 {
            store.fst_flags = libc::F_ALLOCATEALL;
            libc::fcntl(f.as_raw_fd(), libc::F_PREALLOCATE, &store);
        }
    }
    f.set_len(size)
}

#[cfg(target_os = "linux")]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let r = unsafe { libc::fallocate(f.as_raw_fd(), 0, 0, size as libc::off_t) };
    if r != 0 {
        f.set_len(size)?;
    }
    Ok(())
}

#[cfg(windows)]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    if f.metadata()?.len() < size {
        // NTFS ileri konuma yazılınca aradaki boşluğu önce sıfırla doldurur: parçalı indirmede
        // dosya iki kez yazılmış olur. Seyrek dosyada doldurmaz. Desteklemeyen diskte (FAT)
        // çağrı başarısız olur, eskisi gibi sürer.
        set_sparse(f, true);
    }
    f.set_len(size)
}

/// Dosyanın seyrek işaretini koyar ya da kaldırır; olmazsa dosya olduğu gibi kalır.
#[cfg(windows)]
fn set_sparse(f: &File, on: bool) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    let flag = u8::from(on);
    let mut got = 0u32;
    // SAFETY: açık dosya tanıtıcısı; girdi bir baytlık `FILE_SET_SPARSE_BUFFER`, çıktı yok.
    unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            FSCTL_SET_SPARSE,
            (&raw const flag).cast(),
            1,
            std::ptr::null_mut(),
            0,
            &raw mut got,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn preallocate(f: &File, size: u64) -> io::Result<()> {
    f.set_len(size)
}

/// Dosyanın SHA-256 özetini (küçük harf onaltılık) hesaplar.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut sums = crate::checksum::hash_file(path, &[crate::checksum::Algo::Sha256], None)?;
    Ok(sums.pop().map(|(_, v)| v).unwrap_or_default())
}

/// Klasörün (yoksa var olan en yakın üst klasörün) bulunduğu diskteki boş alan.
/// İlk değer ölçülen klasör.
pub fn free_space(dir: &Path) -> io::Result<(PathBuf, u64)> {
    let mut p = dir;
    while !p.exists() {
        p = p
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "klasör yok"))?;
    }
    available(p).map(|n| (p.to_path_buf(), n))
}

#[cfg(unix)]
fn available(p: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: geçerli C yolu ve yazılabilir yapı.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs başarılı döndü, yapı dolu.
    let st = unsafe { st.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(windows)]
fn available(p: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            avail: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut avail = 0u64;
    // SAFETY: NUL ile biten geniş dizge; diğer çıkışlar isteğe bağlı.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(avail)
}

/// Yol ve ad uzunluğu sınırları (Windows klasik MAX_PATH, macOS/Linux ad 255 bayt).
pub const MAX_NAME_BYTES: usize = 255;
pub const MAX_PATH_CHARS: usize = if cfg!(windows) { 259 } else { 1023 };

/// Hedef yol çok uzunsa açıklaması.
pub fn path_problem(dir: &Path, name: &str) -> Option<String> {
    if name.len() > MAX_NAME_BYTES {
        return Some(format!(
            "Dosya adı çok uzun ({} bayt, en fazla {MAX_NAME_BYTES})",
            name.len()
        ));
    }
    let full = dir.join(name);
    let n = full.as_os_str().to_string_lossy().chars().count();
    (n > MAX_PATH_CHARS)
        .then(|| format!("Tam yol çok uzun ({n} karakter, en fazla {MAX_PATH_CHARS})"))
}

/// `dir/name` doluysa `name (1).ext`, `name (2).ext` … arasından boş olanı seçer.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    (1..)
        .map(|n| dir.join(numbered(name, n)))
        .find(|p| !p.exists())
        .expect("sonsuz aday")
}

/// `ad.uzantı` → `ad (n).uzantı`.
pub fn numbered(name: &str, n: usize) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    format!("{stem} ({n}){ext}")
}

/// Yayımlanan dosyaya uygulananlar (F03, F04).
#[derive(Debug, Clone, Copy, Default)]
pub struct Finish<'a> {
    /// İnternetten gelme işareti ve kaynak adresi; `None` ise işaret konmaz.
    pub origin: Option<&'a str>,
    /// Dosyanın değişiklik (ve olan sistemlerde oluşturma) tarihi bu olur: sunucunun tarihi.
    pub time: Option<std::time::SystemTime>,
}

/// `file`'a yazılanlar, bundan sonra yazılacaklardan önce diske iner. macOS'ta diskin önbelleği
/// boşaltılmaz, yalnız sıra korunur (ucuzdur); diğer sistemlerde yazdırmanın bitmesi beklenir.
pub(crate) fn order(file: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        if drive_sync(file, libc::F_BARRIERFSYNC).is_err() {
            // exFAT gibi bariyersiz dosya sistemleri; gerçek disk hatası burada da görünür.
            use std::os::fd::AsRawFd;
            // SAFETY: tanıtıcı `file` yaşadıkça açıktır.
            if unsafe { libc::fsync(file.as_raw_fd()) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    file.sync_data()
}

/// Yayımlanmış dosyanın bellekte bekleyen kısmını diske yazdırır.
pub fn flush(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_data()
}

#[cfg(target_os = "macos")]
fn local_apfs(file: &File) -> bool {
    use std::os::fd::AsRawFd;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: fstatfs başarılı olduğunda yapıyı doldurur, fd bu çağrı boyunca açık.
    let info = unsafe {
        if libc::fstatfs(file.as_raw_fd(), info.as_mut_ptr()) != 0 {
            return false;
        }
        info.assume_init()
    };
    info.f_flags & libc::MNT_LOCAL as u32 != 0
        && info
            .f_fstypename
            .map(|byte| byte as u8)
            .starts_with(b"apfs\0")
}

#[cfg(target_os = "macos")]
fn drive_sync(file: &File, command: libc::c_int) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    loop {
        // SAFETY: F_BARRIERFSYNC ve F_FULLFSYNC üçüncü argümanı kullanmaz.
        if unsafe { libc::fcntl(file.as_raw_fd(), command, 0) } == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

#[must_use]
pub(crate) enum PublishSync {
    Standard,
    #[cfg(target_os = "macos")]
    Ordered(File),
}

/// Geçici dosyayı hedefe atomik taşır; aynı ad varsa numaralı ad seçer. Son yolu döndürür.
/// Tarih ve işaret yazılamazsa indirme bozulmaz.
pub fn publish(part: &Path, dir: &Path, name: &str, finish: &Finish) -> io::Result<PathBuf> {
    publish_synced(part, dir, name, finish, PublishSync::Standard, None)
}

/// `record_device`: çağıran, dosya bitti denmeden önce bu aygıtta tam eşitleme yapacak
/// (`Store::device`). Dosya da oradaysa klasör yalnız sıraya konur; o eşitleme ikisini birden
/// kalıcı yapar.
pub(crate) fn publish_synced(
    part: &Path,
    dir: &Path,
    name: &str,
    finish: &Finish,
    sync: PublishSync,
    record_device: Option<u64>,
) -> io::Result<PathBuf> {
    let target = free_name(dir, name);
    fs::rename(part, &target)?;
    if let Some(t) = finish.time {
        set_file_time(&target, t);
    }
    if let Some(url) = finish.origin
        && origin_allowed()
    {
        mark_origin(&target, origin_url(url).as_deref());
    }
    match sync {
        PublishSync::Standard => {
            #[cfg(unix)]
            {
                let directory = File::open(dir)?;
                if !sealed_later(&directory, record_device) {
                    directory.sync_all()?;
                }
            }
            #[cfg(not(unix))]
            let _ = record_device;
        }
        // Önceki bariyer verinin addan önce kalıcılaşmasını sağlar. Dizin
        // ve cihaz önbelleği tamamlanmadan başarı döndürme (fcntl(2)).
        #[cfg(target_os = "macos")]
        PublishSync::Ordered(directory) => {
            if !sealed_later(&directory, record_device) {
                drive_sync(&directory, libc::F_FULLFSYNC)?;
            }
        }
    }
    Ok(target)
}

/// Klasörü, ardından gelecek tam eşitlemenin önüne sıralar. Olmuyorsa `false`: tam eşitleme
/// burada yapılır.
#[cfg(unix)]
fn sealed_later(directory: &File, record_device: Option<u64>) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        record_device.is_some()
            && directory.metadata().ok().map(|m| m.dev()) == record_device
            && local_apfs(directory)
            && drive_sync(directory, libc::F_BARRIERFSYNC).is_ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (directory, record_device);
        false
    }
}

/// İşarete yazılacak adres: kullanıcı adı / parola ve `#…` atılır. Ayrıştırılamazsa adres
/// yazılmaz (işaret yine konur).
pub fn origin_url(raw: &str) -> Option<String> {
    let mut u = url::Url::parse(raw).ok()?;
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_fragment(None);
    Some(u.into())
}

/// Değişiklik tarihini (macOS ve Windows'ta oluşturma tarihini de) `t` yapar. Gelecekteki
/// tarih yok sayılır (saati yanlış sunucu).
pub fn set_file_time(path: &Path, t: std::time::SystemTime) {
    if t > std::time::SystemTime::now() {
        return;
    }
    let Ok(f) = OpenOptions::new().write(true).open(path) else {
        return;
    };
    let times = fs::FileTimes::new().set_modified(t);
    #[cfg(target_os = "macos")]
    let times = {
        use std::os::macos::fs::FileTimesExt;
        times.set_created(t)
    };
    #[cfg(windows)]
    let times = {
        use std::os::windows::fs::FileTimesExt;
        times.set_created(t)
    };
    let _ = f.set_times(times);
}

/// Windows: "Ekli dosyalarda bölge bilgisini koruma" grup ilkesi açıksa (SaveZoneInformation
/// = 1) bölge bilgisi yazılmaz. Makine ilkesi kullanıcınınkinden önce gelir.
#[cfg(windows)]
fn origin_allowed() -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
    };
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Attachments\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "SaveZoneInformation\0".encode_utf16().collect();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut data: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: anahtar ve değer adları NUL ile biten UTF-16; veri 4 baytlık DWORD.
        let r = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        if r == 0 {
            return data != 1;
        }
    }
    true
}

#[cfg(not(windows))]
fn origin_allowed() -> bool {
    true
}

/// İnternetten gelme işareti. Başarısızlık indirmeyi bozmaz.
#[cfg(target_os = "macos")]
pub fn mark_origin(path: &Path, source_url: Option<&str>) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Biçim: bayraklar;zaman(hex);ajan;UUID. 0081 = indirildi, kullanıcı onayı bekliyor.
    let value = format!("0081;{now:x};Akış;");
    let set = |attr: &str, val: &[u8]| {
        if let Ok(name) = CString::new(attr) {
            unsafe {
                libc::setxattr(
                    cpath.as_ptr(),
                    name.as_ptr(),
                    val.as_ptr().cast(),
                    val.len(),
                    0,
                    0,
                );
            }
        }
    };
    set("com.apple.quarantine", value.as_bytes());
    if let Some(url) = source_url {
        // Finder'ın "Nereden" satırı ve Spotlight; Safari ile aynı biçim (dize dizisi, ikili plist).
        set(
            "com.apple.metadata:kMDItemWhereFroms",
            &binary_plist_strings(&[url]),
        );
    }
}

/// Yalnızca dize dizisi içeren ikili plist (`bplist00`). `kMDItemWhereFroms` için yeterli;
/// ASCII dışı dizeler UTF-16BE yazılır.
pub fn binary_plist_strings(items: &[&str]) -> Vec<u8> {
    fn len_marker(out: &mut Vec<u8>, kind: u8, n: usize) {
        if n < 15 {
            out.push(kind | n as u8);
        } else {
            out.push(kind | 0x0f);
            match n {
                0..=0xff => out.extend([0x10, n as u8]),
                0x100..=0xffff => {
                    out.push(0x11);
                    out.extend((n as u16).to_be_bytes());
                }
                _ => {
                    out.push(0x12);
                    out.extend((n as u32).to_be_bytes());
                }
            }
        }
    }
    let count = items.len() + 1;
    // Nesne başvuruları tek baytta: en çok 255 nesne (fazlası kesilir).
    let items = &items[..items.len().min(254)];
    let mut out = b"bplist00".to_vec();
    let mut offsets = Vec::with_capacity(count);
    offsets.push(out.len());
    len_marker(&mut out, 0xa0, items.len());
    out.extend((1..=items.len()).map(|i| i as u8));
    for s in items {
        offsets.push(out.len());
        if s.is_ascii() {
            len_marker(&mut out, 0x50, s.len());
            out.extend(s.as_bytes());
        } else {
            let units: Vec<u16> = s.encode_utf16().collect();
            len_marker(&mut out, 0x60, units.len());
            for u in units {
                out.extend(u.to_be_bytes());
            }
        }
    }
    let table = out.len();
    let size: u8 = match table {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 4,
    };
    for o in &offsets {
        out.extend(&(*o as u32).to_be_bytes()[4 - size as usize..]);
    }
    out.extend([0u8; 6]);
    out.push(size);
    out.push(1);
    out.extend((offsets.len() as u64).to_be_bytes());
    out.extend(0u64.to_be_bytes());
    out.extend((table as u64).to_be_bytes());
    out
}

#[cfg(target_os = "linux")]
pub fn mark_origin(path: &Path, source_url: Option<&str>) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let (Some(url), Ok(cpath)) = (source_url, CString::new(path.as_os_str().as_bytes())) else {
        return;
    };
    let name = c"user.xdg.origin.url";
    unsafe {
        libc::setxattr(
            cpath.as_ptr(),
            name.as_ptr(),
            url.as_ptr().cast(),
            url.len(),
            0,
        );
    }
}

#[cfg(windows)]
pub fn mark_origin(path: &Path, source_url: Option<&str>) {
    let mut ads = path.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    let mut body = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(url) = source_url {
        body.push_str(&format!("HostUrl={url}\r\n"));
    }
    let _ = fs::write(PathBuf::from(ads), body);
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn mark_origin(_path: &Path, _source_url: Option<&str>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn small_publish_orders_data_and_preserves_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        fs::write(path.join("sample"), b"old").unwrap();
        let part = PartFile::claim(path, "sample").unwrap().unwrap();
        part.write_at(b"new", 0).unwrap();
        let sync = part.prepare_publish(3).unwrap();
        if local_apfs(&part.file) {
            assert!(matches!(sync, PublishSync::Ordered(_)));
        }
        let opts = Finish {
            origin: None,
            time: None,
        };
        let result = publish_synced(part.path(), path, "sample", &opts, sync, None).unwrap();
        assert_eq!(fs::read(path.join("sample")).unwrap(), b"old");
        assert_eq!(fs::read(result).unwrap(), b"new");
        assert!(!part.path().exists());
        assert!(matches!(
            part.prepare_publish((16 << 20) + 1).unwrap(),
            PublishSync::Standard
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_final_sync_never_reports_publish_success() {
        let dir = tempfile::tempdir().unwrap();
        let part = PartFile::claim(dir.path(), "sync").unwrap().unwrap();
        part.write_at(b"content", 0).unwrap();
        let sync = PublishSync::Ordered(File::open("/dev/null").unwrap());
        let opts = Finish {
            origin: None,
            time: None,
        };
        assert!(publish_synced(part.path(), dir.path(), "sync", &opts, sync, None).is_err());
    }

    /// Klasör ancak kaydın aygıtındaysa sonraki tam eşitlemeye bırakılır.
    #[cfg(target_os = "macos")]
    #[test]
    fn directory_sync_is_left_to_the_record_only_on_its_device() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let f = File::open(dir.path()).unwrap();
        let dev = f.metadata().unwrap().dev();
        assert_eq!(sealed_later(&f, Some(dev)), local_apfs(&f));
        assert!(!sealed_later(&f, Some(dev + 1)));
        assert!(!sealed_later(&f, None));
        let null = File::open("/dev/null").unwrap();
        let null_dev = null.metadata().unwrap().dev();
        assert!(!sealed_later(&null, Some(null_dev)));
    }

    #[test]
    fn binary_plist_has_header_and_trailer() {
        let b = binary_plist_strings(&["https://a/x"]);
        assert!(b.starts_with(b"bplist00"));
        // Son 8 bayt ofset tablosunun konumu, ondan önceki 8 bayt kök (0).
        let table = u64::from_be_bytes(b[b.len() - 8..].try_into().unwrap()) as usize;
        assert_eq!(b[table], 8, "kök nesne başlıktan hemen sonra");
        assert_eq!(b[8], 0xa1, "tek elemanlı dizi");
    }

    /// macOS'un kendi okuyucusuyla doğrulama (uzun, ASCII dışı ve çok elemanlı).
    #[cfg(target_os = "macos")]
    #[test]
    fn plutil_reads_where_froms() {
        let long = format!("https://ornek.com/{}", "a".repeat(300));
        let items = [
            "https://ornek.com/dosya.zip",
            "https://ornek.com/İndirme sayfası",
            long.as_str(),
        ];
        let fixture = crate::test_support::fixture("plist");
        let path = fixture.path().join("veri.plist");
        fs::write(&path, binary_plist_strings(&items)).unwrap();
        let out = std::process::Command::new("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(got, items);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn published_file_carries_quarantine_and_where_froms() {
        let fixture = crate::test_support::fixture("origin");
        let dir = fixture.path().to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        let part = dir.join("x.bin.akis.part");
        fs::write(&part, b"veri").unwrap();
        let finish = Finish {
            origin: Some("https://kim:sır@ornek.com/x.bin#iz"),
            time: None,
        };
        let path = publish(&part, &dir, "x.bin", &finish).unwrap();
        let read = |attr: &str| {
            std::process::Command::new("xattr")
                .args(["-px", attr])
                .arg(&path)
                .output()
                .unwrap()
        };
        assert!(read("com.apple.quarantine").status.success());
        let wf = read("com.apple.metadata:kMDItemWhereFroms");
        assert!(wf.status.success());
        let hex: String = String::from_utf8_lossy(&wf.stdout)
            .split_whitespace()
            .collect::<String>()
            .to_ascii_lowercase();
        assert_eq!(
            hex,
            hex::encode(binary_plist_strings(&["https://ornek.com/x.bin"]))
        );
    }

    #[test]
    fn origin_url_drops_login_and_fragment() {
        assert_eq!(
            origin_url("https://kim:sır@ornek.com/a.zip?x=1#iz").as_deref(),
            Some("https://ornek.com/a.zip?x=1")
        );
        assert_eq!(origin_url("adres değil"), None);
    }

    #[test]
    fn free_name_numbers_duplicates() {
        let fixture = crate::test_support::fixture("name");
        let dir = fixture.path().to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.zip"), b"x").unwrap();
        fs::write(dir.join("a (1).zip"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.zip"), dir.join("a (2).zip"));
        assert_eq!(free_name(&dir, "b"), dir.join("b"));
    }
}
