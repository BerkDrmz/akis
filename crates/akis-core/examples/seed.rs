//! Performans ölçümü için sahte kayıtlarla dolu bir veritabanı (`docs/PERF.md`).
//!
//! ```text
//! cargo run -p akis-core --release --example seed -- YOL/akis.db [ADET]
//! ```
//!
//! Kayıtlar bitmiş ya da başarısız durumdadır; hiçbiri ağa çıkmaz. Dosyalar diske yazılmaz.

use akis_core::state::{NewDownload, Status, Store};
use std::path::{Path, PathBuf};

const KINDS: &[&str] = &[
    "zip",
    "pdf",
    "mp4",
    "iso",
    "png",
    "dmg",
    "mp3",
    "epub",
    "7z",
    "safetensors",
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let db = PathBuf::from(args.next().ok_or("kullanım: seed YOL/akis.db [ADET]")?);
    let n: usize = args
        .next()
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(10_000);
    let dir = db.parent().unwrap_or(Path::new(".")).join("dl");
    let store = Store::open(&db)?;
    let mut ids = Vec::with_capacity(n);
    for i in 0..n {
        let ext = KINDS[i % KINDS.len()];
        let d = NewDownload {
            url: format!("https://ornek.invalid/dosyalar/{i}/arsiv-{i:05}.{ext}"),
            dir: dir.clone(),
            name: Some(format!("Örnek dosya {i:05}.{ext}")),
            connections: 8,
            expected_sha256: None,
            settings: Default::default(),
            queue_id: None,
            category: None,
            note: None,
        };
        let status = if i % 17 == 0 {
            Status::Failed
        } else {
            Status::Done
        };
        ids.push(store.insert(&d, status)?.id);
    }
    drop(store);
    // Boyut ve zamanları tek işlemde çeşitlendir; liste sütunları gerçekçi görünsün.
    let mut c = rusqlite::Connection::open(&db)?;
    let tx = c.transaction()?;
    {
        let mut st = tx.prepare(
            "UPDATE downloads SET size = ?2, downloaded = ?2, created_at = created_at - ?3,
             finished_at = CASE status WHEN 'done' THEN created_at - ?3 + 60000 ELSE NULL END,
             error = CASE status WHEN 'failed' THEN 'sunucu yanıtı: HTTP 404' ELSE NULL END
             WHERE id = ?1",
        )?;
        for (k, id) in ids.iter().enumerate() {
            let size = 1_000_i64 * ((k as i64 * 7919) % 900_000 + 1);
            st.execute(rusqlite::params![id, size, k as i64 * 37_000])?;
        }
    }
    tx.commit()?;
    println!("{n} kayıt: {}", db.display());
    Ok(())
}
