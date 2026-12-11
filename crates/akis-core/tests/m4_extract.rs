use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use akis_core::manager::extract::{
    ArchiveSettings, ExtractTarget, extract_archive, safe_entry_path, test_archive,
};
use akis_core::{Manager, Store};
use crc32fast::Hasher as Crc32;
use flate2::Compression;
use flate2::write::{DeflateEncoder, GzEncoder};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn make_test_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for &(name, data, compress) in files {
        let mut hasher = Crc32::new();
        hasher.update(data);
        let crc = hasher.finalize();
        let (method, payload): (u16, Vec<u8>) = if compress {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            (8, enc.finish().unwrap())
        } else {
            (0, data.to_vec())
        };
        let local_off = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&payload);

        cd.extend_from_slice(b"PK\x01\x02");
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&local_off.to_le_bytes());
        cd.extend_from_slice(name.as_bytes());
    }
    let cd_off = out.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn make_test_tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(name, data) in files {
        let mut hdr = [0u8; 512];
        hdr[..name.len()].copy_from_slice(name.as_bytes());
        hdr[100..107].copy_from_slice(b"0000644");
        let sz = format!("{:011o}", data.len());
        hdr[124..135].copy_from_slice(sz.as_bytes());
        hdr[156] = b'0';
        out.extend_from_slice(&hdr);
        out.extend_from_slice(data);
        let rem = data.len() % 512;
        if rem != 0 {
            out.extend(std::iter::repeat_n(0u8, 512 - rem));
        }
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

#[test]
fn rejects_path_traversal_absolute_and_reserved_names() {
    for bad in [
        "../evil.txt",
        "a/../../etc/passwd",
        "/etc/passwd",
        r"C:\Windows\system32\cmd.exe",
        "dir/CON.txt",
        "dir/nul",
        "bad\x00name",
        "bad\nname",
    ] {
        assert!(safe_entry_path(bad).is_err(), "should reject {bad}");
    }
    assert_eq!(
        safe_entry_path("sub/file.txt").unwrap(),
        PathBuf::from("sub/file.txt")
    );
}

#[test]
fn extracts_and_tests_zip_and_detects_corruption() {
    let tmp = std::env::temp_dir().join(format!("akis-g10-zip-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let zip_bytes = make_test_zip(&[
        ("hello.txt", b"Merhaba Akis!", true),
        ("sub/raw.bin", b"0123456789", false),
    ]);
    let zip_path = tmp.join("paket.zip");
    fs::write(&zip_path, &zip_bytes).unwrap();

    let mut cfg = ArchiveSettings {
        trash_after_extract: true,
        ..Default::default()
    };
    let rep = test_archive(&zip_path, &mut cfg, None).unwrap();
    assert!(rep.ok);
    assert_eq!(rep.checked_entries, 2);

    let trashed = std::sync::Mutex::new(Vec::new());
    let outcome = extract_archive(
        &zip_path,
        &mut cfg,
        None,
        Some(&|p| {
            trashed.lock().unwrap().push(p.to_path_buf());
            fs::remove_file(p).map_err(|e| e.to_string())
        }),
    )
    .unwrap();
    assert_eq!(outcome.extracted_files, 2);
    assert_eq!(trashed.lock().unwrap().len(), 1);
    assert_eq!(
        fs::read(outcome.output_dir.join("hello.txt")).unwrap(),
        b"Merhaba Akis!"
    );
    assert_eq!(
        fs::read(outcome.output_dir.join("sub/raw.bin")).unwrap(),
        b"0123456789"
    );

    let mut corrupt = zip_bytes.clone();
    if let Some(pos) = corrupt.windows(10).position(|w| w == b"0123456789") {
        corrupt[pos] ^= 0xff;
    }
    let bad_zip = tmp.join("bozuk.zip");
    fs::write(&bad_zip, &corrupt).unwrap();
    let bad_rep = test_archive(&bad_zip, &mut cfg, None).unwrap();
    assert!(!bad_rep.ok);
    assert_eq!(bad_rep.damaged_entries.len(), 1);
    assert_eq!(bad_rep.damaged_entries[0].name, "sub/raw.bin");

    let evil_zip = tmp.join("evil.zip");
    fs::write(&evil_zip, make_test_zip(&[("../escape.txt", b"x", false)])).unwrap();
    assert!(extract_archive(&evil_zip, &mut cfg, None, None).is_err());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn extracts_tar_gz_and_promotes_winning_password() {
    let tmp = std::env::temp_dir().join(format!("akis-g10-targz-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let tar_bytes = make_test_tar(&[("a.txt", b"tar-icerik")]);
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&tar_bytes).unwrap();
    let tgz_path = tmp.join("arsiv.tar.gz");
    fs::write(&tgz_path, gz.finish().unwrap()).unwrap();

    let mut cfg = ArchiveSettings {
        target: ExtractTarget::Direct,
        passwords: vec!["yanlis".into(), "dogru".into(), "diger".into()],
        ..Default::default()
    };
    let out = extract_archive(&tgz_path, &mut cfg, None, None).unwrap();
    assert_eq!(out.extracted_files, 1);
    assert_eq!(fs::read(tmp.join("a.txt")).unwrap(), b"tar-icerik");

    assert!(cfg.promote_password("dogru"));
    assert_eq!(cfg.passwords[0], "dogru");
    assert_eq!(cfg.passwords[1], "yanlis");

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn repairs_damaged_zip_entry_via_http_range() {
    let tmp = std::env::temp_dir().join(format!("akis-g10-repair-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let good_zip = make_test_zip(&[
        ("a.txt", b"saglam-dosya-icerigi", true),
        ("b.bin", b"ONARILACAK-BOLUM-987654321", false),
    ]);
    let mut bad_zip = good_zip.clone();
    let pos = bad_zip
        .windows(26)
        .position(|w| w == b"ONARILACAK-BOLUM-987654321")
        .unwrap();
    bad_zip[pos + 3] ^= 0xAA;
    let zip_path = tmp.join("hasarli.zip");
    fs::write(&zip_path, &bad_zip).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv_data = Arc::new(good_zip);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let data = srv_data.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut range = None;
                for line in req.lines() {
                    let lower = line.to_ascii_lowercase();
                    if let Some(rest) = lower.strip_prefix("range: bytes=")
                        && let Some((a, b)) = rest.trim().split_once('-')
                        && let (Ok(start), Ok(end)) = (a.parse::<usize>(), b.parse::<usize>())
                    {
                        range = Some((start, end));
                    }
                }
                if let Some((start, end)) = range
                    && end < data.len()
                    && start <= end
                {
                    let slice = &data[start..=end];
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                        slice.len(),
                        start,
                        end,
                        data.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(slice).await;
                }
            });
        }
    });

    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, tmp.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);

    let url = format!("http://{addr}/hasarli.zip");
    let rep = mgr.repair_damaged_zip(&zip_path, &url).await.unwrap();
    assert_eq!(rep.total_damaged, 1);
    assert_eq!(rep.repaired, 1);
    assert!(rep.failed.is_empty());

    let mut cfg = ArchiveSettings::default();
    let after = test_archive(&zip_path, &mut cfg, None).unwrap();
    assert!(after.ok);
    assert_eq!(after.checked_entries, 2);

    let _ = fs::remove_dir_all(&tmp);
}
