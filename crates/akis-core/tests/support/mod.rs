//! Test verisini geçici bir alanda tut ve her testten sonra kaldır.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::path::Path;
use std::sync::Once;

const LEASE_FILE: &str = ".fixture.lock";
static RECLAIM: Once = Once::new();

pub(crate) struct Fixture {
    // Windows dahil, klasör silinmeden önce açık dosya kapanmalı.
    _lease: File,
    directory: tempfile::TempDir,
}

impl Fixture {
    pub(crate) fn path(&self) -> &Path {
        self.directory.path()
    }
}

pub(crate) fn fixture(tag: &str) -> Fixture {
    let root = std::env::temp_dir().join("akis-core-test-fixtures-v1");
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(error) = builder.create(&root) {
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists, "{error}");
    }
    let metadata = fs::symlink_metadata(&root).expect("test geçici alanı");
    assert!(metadata.is_dir(), "test geçici alanı klasör olmalı");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(metadata.uid(), unsafe { libc::geteuid() });
        assert_eq!(metadata.mode() & 0o077, 0, "test geçici alanı özel olmalı");
    }

    // Yeni bir test klasörü ve kilidi oluşturulurken başka bir süreç onu taramasın.
    let registry = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".registry.lock"))
        .expect("test kayıt kilidi");
    registry.lock().expect("test kayıt kilidini al");
    RECLAIM.call_once(|| reclaim_abandoned(&root));

    let directory = tempfile::Builder::new()
        .prefix(&format!("case-{tag}-"))
        .tempdir_in(&root)
        .expect("test klasörü oluştur");
    let lease = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(directory.path().join(LEASE_FILE))
        .expect("test klasörü kilidi");
    lease.lock().expect("test klasörü kilidini al");

    Fixture {
        _lease: lease,
        directory,
    }
}

// Çağıran, kökün kayıt kilidini elinde tutmalı.
pub(crate) fn reclaim_abandoned(root: &Path) {
    let entries = fs::read_dir(root).expect("test geçici alanını oku");
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("case-")
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        let marker = entry.path().join(LEASE_FILE);
        if !fs::symlink_metadata(&marker).is_ok_and(|info| info.is_file()) {
            continue;
        }
        if let Ok(lease) = OpenOptions::new().read(true).write(true).open(marker)
            && lease.try_lock().is_ok()
        {
            // Kayıt kilidi sayesinde aynı klasöre başka test başlamaz.
            drop(lease);
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}
