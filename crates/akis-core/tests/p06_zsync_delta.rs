//! P06 AppImage / ikili delta (zsync) güncelleme motoru ve D03 yardımcı araç ağ aktarımı testleri.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::tools::{ToolKind, apply_network_to_tool_cmd};
use akis_core::manager::zsync::{
    DEFAULT_ZSYNC_BLOCK_SIZE, apply_delta_update, build_zsync_manifest,
};
use akis_core::{NetworkConfig, Proxy};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-p06-delta-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn p06_zsync_delta_downloads_only_changed_blocks_and_verifies_sha256() {
    let dir = tmp_dir("zsync");
    let bsize = DEFAULT_ZSYNC_BLOCK_SIZE; // 64 KiB
    // 8 blokluk (512 KiB) AppImage v1.
    let v1: Vec<u8> = (0..(bsize * 8))
        .map(|i| ((i.wrapping_mul(131) + 17) & 0xFF) as u8)
        .collect();
    // AppImage v2: yalnızca 3. blok (64 KiB) değişti → %87,5 tasarruf beklenir!
    let mut v2 = v1.clone();
    for b in &mut v2[(bsize * 3)..(bsize * 3 + 512)] {
        *b ^= 0xA5;
    }

    let old_path = dir.join("Akis-0.8.0.AppImage");
    let srv_v2_path = dir.join("Akis-0.8.1.AppImage");
    let out_path = dir.join("Akis-updated.AppImage");
    fs::write(&old_path, &v1).unwrap();
    fs::write(&srv_v2_path, &v2).unwrap();

    let bytes_served = Arc::new(AtomicUsize::new(0));
    let served_clone = bytes_served.clone();
    let v2_arc = Arc::new(v2.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut req_buf = [0u8; 2048];
            let n = s.read(&mut req_buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let range_line = req
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                .unwrap_or("");
            let spec = range_line
                .split_once("bytes=")
                .map(|(_, r)| r.trim())
                .unwrap_or("0-0");
            let (s_raw, e_raw) = spec.split_once('-').unwrap_or(("0", "0"));
            let start: usize = s_raw.parse().unwrap_or(0);
            let end: usize = e_raw.parse().unwrap_or(v2_arc.len() - 1);
            let slice = &v2_arc[start..=end];
            served_clone.fetch_add(slice.len(), Ordering::SeqCst);
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                v2_arc.len(),
                slice.len()
            );
            let _ = s.write_all(hdr.as_bytes()).await;
            let _ = s.write_all(slice).await;
        }
    });

    let url = format!("http://{addr}/Akis-0.8.1.AppImage");
    let manifest = build_zsync_manifest(&srv_v2_path, "0.8.1", &url, bsize).unwrap();
    let rep = apply_delta_update(&reqwest::Client::new(), &old_path, &manifest, &out_path)
        .await
        .unwrap();

    assert_eq!(rep.http_requests, 1);
    assert_eq!(rep.downloaded_bytes, bsize as u64);
    assert_eq!(bytes_served.load(Ordering::SeqCst), bsize);
    assert!(
        rep.saved_pct >= 87.0,
        "Tasarruf %87,5 olmalı: {}",
        rep.saved_pct
    );
    assert_eq!(fs::read(&out_path).unwrap(), v2);

    // D03: yardımcı araç komutuna proxy ve bağdaştırıcı güvenli aktarılır.
    let mut cmd = std::process::Command::new("yt-dlp");
    apply_network_to_tool_cmd(
        &mut cmd,
        &NetworkConfig {
            proxy: Proxy::Manual {
                url: "socks5h://127.0.0.1:1080".into(),
            },
            interface: Some("utun3".into()),
            ..Default::default()
        },
        ToolKind::YtDlp,
    );
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args, vec!["--proxy", "socks5h://127.0.0.1:1080"]);

    let _ = fs::remove_dir_all(&dir);
}
