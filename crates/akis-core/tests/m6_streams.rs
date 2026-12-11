use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use akis_core::manager::streams::{
    MAX_YT_CHUNK_BYTES, merge_live_parts, parse_dash_mpd, parse_hls_playlist, plan_youtube_chunks,
};
use akis_core::{Manager, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

fn aes128_cbc_encrypt_test(key: &[u8; 16], iv: &[u8; 16], plain: &[u8]) -> Vec<u8> {
    // Küçük AES-128 CBC şifreleyici — gerçek FIPS 197 S-box ile test vektörü üretir.
    const SBOX: [u8; 256] = [
        0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab,
        0x76, 0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4,
        0x72, 0xc0, 0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71,
        0xd8, 0x31, 0x15, 0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2,
        0xeb, 0x27, 0xb2, 0x75, 0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6,
        0xb3, 0x29, 0xe3, 0x2f, 0x84, 0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb,
        0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf, 0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45,
        0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8, 0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5,
        0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2, 0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44,
        0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73, 0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a,
        0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb, 0xe0, 0x32, 0x3a, 0x0a, 0x49,
        0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79, 0xe7, 0xc8, 0x37, 0x6d,
        0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08, 0xba, 0x78, 0x25,
        0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a, 0x70, 0x3e,
        0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e, 0xe1,
        0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
        0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb,
        0x16,
    ];
    const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];
    let gmul = |mut a: u8, mut b: u8| -> u8 {
        let mut p = 0u8;
        for _ in 0..8 {
            if b & 1 != 0 {
                p ^= a;
            }
            let hi = a & 0x80;
            a <<= 1;
            if hi != 0 {
                a ^= 0x1b;
            }
            b >>= 1;
        }
        p
    };
    let mut rk = [[0u8; 16]; 11];
    rk[0] = *key;
    for r in 1..=10 {
        let prev = rk[r - 1];
        let t = [
            SBOX[prev[13] as usize] ^ RCON[r - 1],
            SBOX[prev[14] as usize],
            SBOX[prev[15] as usize],
            SBOX[prev[12] as usize],
        ];
        for i in 0..4 {
            rk[r][i] = prev[i] ^ t[i];
        }
        for c in 1..4 {
            let b = c * 4;
            for i in 0..4 {
                rk[r][b + i] = prev[b + i] ^ rk[r][b - 4 + i];
            }
        }
    }
    let pad = 16 - (plain.len() % 16);
    let mut buf = plain.to_vec();
    buf.extend(std::iter::repeat_n(pad as u8, pad));
    let mut out = Vec::new();
    let mut prev = *iv;
    for block in buf.as_chunks::<16>().0 {
        let mut s: [u8; 16] = *block;
        for i in 0..16 {
            s[i] ^= prev[i] ^ rk[0][i];
        }
        for round in &rk[1..10] {
            for b in &mut s {
                *b = SBOX[*b as usize];
            }
            let t = s;
            s[1] = t[5];
            s[5] = t[9];
            s[9] = t[13];
            s[13] = t[1];
            s[2] = t[10];
            s[6] = t[14];
            s[10] = t[2];
            s[14] = t[6];
            s[3] = t[15];
            s[7] = t[3];
            s[11] = t[7];
            s[15] = t[11];
            for c in 0..4 {
                let i = c * 4;
                let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
                s[i] = gmul(a0, 2) ^ gmul(a1, 3) ^ a2 ^ a3;
                s[i + 1] = a0 ^ gmul(a1, 2) ^ gmul(a2, 3) ^ a3;
                s[i + 2] = a0 ^ a1 ^ gmul(a2, 2) ^ gmul(a3, 3);
                s[i + 3] = gmul(a0, 3) ^ a1 ^ a2 ^ gmul(a3, 2);
            }
            for i in 0..16 {
                s[i] ^= round[i];
            }
        }
        for b in &mut s {
            *b = SBOX[*b as usize];
        }
        let t = s;
        s[1] = t[5];
        s[5] = t[9];
        s[9] = t[13];
        s[13] = t[1];
        s[2] = t[10];
        s[6] = t[14];
        s[10] = t[2];
        s[14] = t[6];
        s[3] = t[15];
        s[7] = t[3];
        s[11] = t[7];
        s[15] = t[11];
        for i in 0..16 {
            s[i] ^= rk[10][i];
        }
        out.extend_from_slice(&s);
        prev = s;
    }
    out
}

#[tokio::test]
async fn i09_i10_hls_aes128_dash_yt_chunks_and_live_merge() {
    // I09: YouTube ≤ 10 MiB aralık planlaması
    let chunks = plan_youtube_chunks(25 * 1024 * 1024);
    assert_eq!(chunks.len(), 3);
    for (s, e) in &chunks {
        assert!(e - s < MAX_YT_CHUNK_BYTES);
    }

    // I09: DASH MPD ayrıştırma
    let mpd = r#"<MPD><Period><AdaptationSet>
        <Representation id="v1" mimeType="video/mp4" bandwidth="2500000" width="1920" height="1080" codecs="avc1.640028">
            <BaseURL>video_1080.mp4</BaseURL>
        </Representation>
    </AdaptationSet></Period></MPD>"#;
    let reps = parse_dash_mpd(
        &Url::parse("https://cdn.example.org/dash/manifest.mpd").unwrap(),
        mpd,
    )
    .unwrap();
    assert_eq!(reps.len(), 1);
    assert_eq!(
        reps[0].urls[0],
        "https://cdn.example.org/dash/video_1080.mp4"
    );

    // I09: Canlı yerel AES-128 şifreli HLS akışı indirme ve çözme!
    let tmp = std::env::temp_dir().join(format!("akis-m6-hls-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let key = *b"0123456789ABCDEF";
    let iv0 = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]; // sequence 1
    let iv1 = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]; // sequence 2
    let seg1_enc = Arc::new(aes128_cbc_encrypt_test(&key, &iv0, b"BIRINCI-PARCA-"));
    let seg2_enc = Arc::new(aes128_cbc_encrypt_test(&key, &iv1, b"IKINCI-PARCA!"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let s1 = seg1_enc.clone();
    let s2 = seg2_enc.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let s1 = s1.clone();
            let s2 = s2.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (ct, body): (&str, Vec<u8>) = match path {
                    "/index.m3u8" => (
                        "application/vnd.apple.mpegurl",
                        b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:1\n#EXT-X-KEY:METHOD=AES-128,URI=\"/enc.key\"\n#EXTINF:4.0,\n/seg1.ts\n#EXTINF:4.0,\n/seg2.ts\n#EXT-X-ENDLIST\n".to_vec(),
                    ),
                    "/enc.key" => ("application/octet-stream", key.to_vec()),
                    "/seg1.ts" => ("video/mp2t", (*s1).clone()),
                    "/seg2.ts" => ("video/mp2t", (*s2).clone()),
                    _ => ("text/plain", b"not found".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });

    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, tmp.clone()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);

    let out_file = tmp.join("video.ts");
    let res = mgr
        .download_hls_stream(&format!("http://{addr}/index.m3u8"), &out_file, 2, &[])
        .await
        .unwrap();
    assert_eq!(res.segments_total, 2);
    assert_eq!(fs::read(&out_file).unwrap(), b"BIRINCI-PARCA-IKINCI-PARCA!");

    // I10: Canlı yayın algılama + çok parçalı birleştirme
    let live_pl = parse_hls_playlist(
        &Url::parse("https://live.example.org/stream.m3u8").unwrap(),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nchunk1.ts\n",
    )
    .unwrap();
    assert!(live_pl.is_live);

    let p1 = tmp.join("part1.ts");
    let p2 = tmp.join("part2.ts");
    fs::write(&p1, b"CANLI-1-").unwrap();
    fs::write(&p2, b"CANLI-2").unwrap();
    let merged = tmp.join("merged.ts");
    assert_eq!(merge_live_parts(&[p1, p2], &merged).unwrap(), 15);
    assert_eq!(fs::read(&merged).unwrap(), b"CANLI-1-CANLI-2");

    let stop = Arc::new(AtomicBool::new(true));
    let _ = stop.load(Ordering::Relaxed);
    let _ = fs::remove_dir_all(&tmp);
}
