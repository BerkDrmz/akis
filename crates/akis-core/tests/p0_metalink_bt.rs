//! §13 #3 (Metalink 4 + RFC 6249 + parça doğrulama) ve §13 #17 (BitTorrent v2/hybrid BEP 52,
//! WebSeed BEP 19, NAT-PMP/PCP) entegrasyon testleri.

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akis_core::links::base64_encode;
use akis_core::manager::bt_extra::{
    BEP52_BLOCK_SIZE, PortProto, TorrentVersion, create_bep52_torrent, fetch_webseed_range,
    parse_bep52_torrent, request_natpmp_mapping, request_pcp_mapping, resolve_webseed_urls,
    verify_bep52_file,
};
use akis_core::manager::metalink::{
    parse_metalink4, parse_rfc6249_headers, verify_metalink_pieces,
};
use akis_core::{Manager, Store};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, UdpSocket};

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-p0-mlbt-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn p0_metalink4_rfc6249_discovery_and_piece_verification() {
    let dir = tmp_dir("metalink");
    let data = b"Akis Metalink 4 parca-1 verisi!!Akis Metalink 4 parca-2 sonu!!";
    let p1_hash = hex::encode(Sha256::digest(&data[..32]));
    let p2_hash = hex::encode(Sha256::digest(&data[32..]));
    let full_sha = Sha256::digest(data);
    let full_hex = hex::encode(full_sha);
    let full_b64 = base64_encode(&full_sha);

    let file_path = dir.join("arsiv.bin");
    fs::write(&file_path, data).unwrap();

    // 1. RFC 5854 .meta4 ayrıştırma + parça doğrulama + bozulma tespiti.
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<metalink xmlns="urn:ietf:params:xml:ns:metalink">
  <file name="arsiv.bin">
    <size>{}</size>
    <hash type="sha-256">{full_hex}</hash>
    <pieces length="32" type="sha-256">
      <hash>{p1_hash}</hash>
      <hash>{p2_hash}</hash>
    </pieces>
    <url location="de" priority="2">https://de.example/arsiv.bin</url>
    <url location="tr" priority="1">https://tr.example/arsiv.bin</url>
  </file>
</metalink>"#,
        data.len()
    );

    let files = parse_metalink4(&xml).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].mirrors[0].url, "https://tr.example/arsiv.bin");
    assert_eq!(files[0].mirrors[1].url, "https://de.example/arsiv.bin");
    assert_eq!(files[0].sha256.as_deref(), Some(full_hex.as_str()));

    let pieces = files[0].pieces.as_ref().unwrap();
    let ok_rep = verify_metalink_pieces(&file_path, pieces).unwrap();
    assert!(ok_rep.all_valid);
    assert_eq!(ok_rep.verified_pieces, 2);

    // 2. parçayı bozalım ve yalnızca 1. indeksin bozuk çıktığını doğrulayalım.
    let mut corrupt = data.to_vec();
    corrupt[40] ^= 0xFF;
    fs::write(&file_path, &corrupt).unwrap();
    let bad_rep = verify_metalink_pieces(&file_path, pieces).unwrap();
    assert!(!bad_rep.all_valid);
    assert_eq!(bad_rep.corrupted_indices, vec![1]);

    // 2. Canlı HTTP sunucusuyla RFC 6249 Link + Repr-Digest keşfi.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let b64_clone = full_b64.clone();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Length: 62\r\n\
                 Link: <https://mirror2.example/f.bin>; rel=duplicate; pri=2; geo=us, \
                       <https://mirror1.example/f.bin>; rel=\"duplicate\"; pri=1; geo=tr, \
                       </f.meta4>; rel=describedby; type=\"application/metalink4+xml\"\r\n\
                 Repr-Digest: sha-256=:{b64_clone}:\r\n\
                 Connection: close\r\n\r\n"
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });

    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.join("dl")).unwrap();
    let disc = mgr
        .discover_rfc6249(&format!("http://{addr}/f.bin"))
        .await
        .unwrap();
    assert_eq!(disc.mirrors.len(), 2);
    assert_eq!(disc.mirrors[0].url, "https://mirror1.example/f.bin");
    assert_eq!(disc.mirrors[0].location.as_deref(), Some("tr"));
    assert_eq!(disc.sha256.as_deref(), Some(full_hex.as_str()));
    assert_eq!(disc.metalink_urls, vec![format!("http://{addr}/f.meta4")]);

    // RFC 3230 `Digest: SHA-256=...` başlığını da doğrulayalım.
    let r3230 = parse_rfc6249_headers(
        &[("Digest".into(), format!("SHA-256={full_b64}"))],
        "https://cdn.example/a.bin",
    );
    assert_eq!(r3230.sha256.as_deref(), Some(full_hex.as_str()));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn p1_bep52_hybrid_webseed_and_natpmp_pcp_mapping() {
    let dir = tmp_dir("bep52");
    // 2 parça (2 × 32 KiB = 64 KiB) dosya oluşturalım ki `piece layers` dolsun.
    let piece_len = (BEP52_BLOCK_SIZE * 2) as u64; // 32 KiB
    let payload: Vec<u8> = (0..(piece_len as usize * 2))
        .map(|i| ((i * 31 + 7) & 0xFF) as u8)
        .collect();
    let src = dir.join("video.mp4");
    fs::write(&src, &payload).unwrap();

    // 1. BEP 52 Hybrid .torrent oluştur + ayrıştır + doğrula + bozulma tespiti.
    let raw_torrent = create_bep52_torrent(
        &src,
        &["https://tracker.example/announce".into()],
        &["https://webseed.example/files/".into()],
        piece_len,
        true,
    )
    .unwrap();
    let meta = parse_bep52_torrent(&raw_torrent).unwrap();
    assert_eq!(meta.version, TorrentVersion::Hybrid);
    assert!(meta.info_hash_v1.is_some());
    assert!(meta.info_hash_v2.is_some());
    assert_eq!(meta.files.len(), 1);
    assert_eq!(meta.webseeds, vec!["https://webseed.example/files/"]);

    let root_bytes: [u8; 32] = hex::decode(meta.files[0].pieces_root_hex.as_ref().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let layer = meta.piece_layers.get(&root_bytes).map(Vec::as_slice);
    assert!(layer.is_some());

    let ok_v = verify_bep52_file(&src, &root_bytes, piece_len as usize, layer).unwrap();
    assert!(ok_v.root_valid);
    assert_eq!(ok_v.verified_pieces, 2);
    assert!(ok_v.corrupted_pieces.is_empty());

    // 1. parçayı bozalım ve tam olarak parça 0'ın yakalandığını görelim.
    let mut bad = payload.clone();
    bad[100] ^= 0x55;
    let bad_path = dir.join("video-bad.mp4");
    fs::write(&bad_path, &bad).unwrap();
    let bad_v = verify_bep52_file(&bad_path, &root_bytes, piece_len as usize, layer).unwrap();
    assert!(!bad_v.root_valid);
    assert_eq!(bad_v.corrupted_pieces, vec![0]);

    // 2. BEP 19 WebSeed URL çözümleme + canlı Range HTTP çekimi.
    let ws_urls = resolve_webseed_urls(
        &["https://cdn.example/seeds/".into()],
        "My Pack",
        "dir/my file.bin",
        true,
    );
    assert_eq!(
        ws_urls,
        vec!["https://cdn.example/seeds/My%20Pack/dir/my%20file.bin"]
    );

    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_addr = ws_listener.local_addr().unwrap();
    let expected_slice = payload[1024..2048].to_vec();
    let slice_clone = expected_slice.clone();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = ws_listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = s.read(&mut req_buf).await;
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1024-2047/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len(),
                slice_clone.len()
            );
            let _ = s.write_all(hdr.as_bytes()).await;
            let _ = s.write_all(&slice_clone).await;
        }
    });
    let fetched = fetch_webseed_range(
        &reqwest::Client::new(),
        &format!("http://{ws_addr}/video.mp4"),
        1024,
        2047,
    )
    .await
    .unwrap();
    assert_eq!(fetched, expected_slice);

    // 3. Canlı UDP loopback NAT-PMP (RFC 6886) + PCP (RFC 6887) port eşleme testi.
    let nat_srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let nat_addr = nat_srv.local_addr().unwrap();
    tokio::spawn(async move {
        let mut b = [0u8; 64];
        if let Ok((n, peer)) = nat_srv.recv_from(&mut b).await
            && n >= 12
        {
            let mut resp = [0u8; 16];
            resp[0] = 0;
            resp[1] = b[1] + 128; // 130 (TCP)
            resp[8..10].copy_from_slice(&b[4..6]);
            resp[10..12].copy_from_slice(&51413u16.to_be_bytes());
            resp[12..16].copy_from_slice(&3600u32.to_be_bytes());
            let _ = nat_srv.send_to(&resp, peer).await;
        }
    });
    let nat_res = request_natpmp_mapping(
        nat_addr,
        PortProto::Tcp,
        51413,
        51413,
        3600,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(nat_res.protocol, "NAT-PMP");
    assert_eq!(nat_res.external_port, 51413);
    assert_eq!(nat_res.lifetime_secs, 3600);

    let pcp_srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let pcp_addr = pcp_srv.local_addr().unwrap();
    tokio::spawn(async move {
        let mut b = [0u8; 128];
        if let Ok((n, peer)) = pcp_srv.recv_from(&mut b).await
            && n >= 60
        {
            let mut resp = [0u8; 60];
            resp[0] = 2;
            resp[1] = 0x81; // MAP response
            resp[3] = 0; // SUCCESS
            resp[4..8].copy_from_slice(&7200u32.to_be_bytes());
            resp[24..36].copy_from_slice(&b[24..36]); // echo nonce
            resp[36] = b[36]; // proto
            resp[40..42].copy_from_slice(&b[40..42]);
            resp[42..44].copy_from_slice(&60001u16.to_be_bytes());
            let ext_ip = Ipv4Addr::new(203, 0, 113, 42).to_ipv6_mapped().octets();
            resp[44..60].copy_from_slice(&ext_ip);
            let _ = pcp_srv.send_to(&resp, peer).await;
        }
    });
    let pcp_res = request_pcp_mapping(
        pcp_addr,
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)),
        PortProto::Udp,
        51413,
        0,
        7200,
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(pcp_res.protocol, "PCP");
    assert_eq!(pcp_res.external_port, 60001);
    assert_eq!(
        pcp_res.external_ip,
        Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 42)))
    );

    let _ = fs::remove_dir_all(&dir);
}
