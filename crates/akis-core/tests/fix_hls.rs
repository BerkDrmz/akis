//! HLS indiricisinin sessiz hatalarına karşı testler: SAMPLE-AES/DRM reddi, fMP4 (EXT-X-MAP +
//! EXT-X-BYTERANGE), canlı liste ve ayrı ses akışlı ana liste. Yalnızca 127.0.0.1 kullanılır.

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use akis_core::manager::streams::{HLS_DRM_MESSAGE, parse_hls_playlist};
use akis_core::{Manager, Store};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

/// Yol → sırayla verilecek gövdeler (son gövde sonra hep tekrarlanır).
type Routes = HashMap<String, Vec<Vec<u8>>>;
/// (yol, Range başlığı) istek kayıtları.
type RequestLog = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct TestServer {
    addr: SocketAddr,
    /// (yol, Range başlığı) kayıtları.
    log: RequestLog,
}

impl TestServer {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
    fn requested(&self, prefix: &str) -> Vec<(String, Option<String>)> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .cloned()
            .collect()
    }
}

/// `/susar/` altındaki her yolun ilk yanıtı yarıda susar, `/hata/` altındakinin ilk yanıtı 503.
/// Range destekli küçük HTTP sunucusu; `/norange/` altındaki yollarda Range'i yok sayar (200).
async fn serve(routes: Routes) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = Arc::new(routes);
    let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
    let log: RequestLog = Arc::default();
    let log2 = log.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let routes = routes.clone();
            let hits = hits.clone();
            let log = log2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let req = String::from_utf8_lossy(&buf).into_owned();
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let range = req.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("range")
                        .then(|| v.trim().to_string())
                });
                log.lock().unwrap().push((path.clone(), range.clone()));
                let body = routes.get(&path).map(|bodies| {
                    let mut h = hits.lock().unwrap();
                    let n = h.entry(path.clone()).or_insert(0);
                    let b = bodies[(*n).min(bodies.len() - 1)].clone();
                    *n += 1;
                    b
                });
                let (status, extra, body) = match body {
                    None => ("404 Not Found", String::new(), b"yok".to_vec()),
                    Some(b) => match range.as_deref().and_then(|r| r.strip_prefix("bytes=")) {
                        Some(r) if !path.starts_with("/norange/") => {
                            let (s, e) = r.split_once('-').unwrap();
                            let s: usize = s.parse().unwrap();
                            let e: usize = e.parse::<usize>().unwrap().min(b.len() - 1);
                            (
                                "206 Partial Content",
                                format!("Content-Range: bytes {s}-{e}/{}\r\n", b.len()),
                                b[s..=e].to_vec(),
                            )
                        }
                        _ => ("200 OK", String::new(), b),
                    },
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let first = log
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(p, _)| *p == path)
                    .count()
                    == 1;
                if first && path.starts_with("/hata/") {
                    let no = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n";
                    let _ = sock.write_all(no.as_bytes()).await;
                    return;
                }
                let _ = sock.write_all(head.as_bytes()).await;
                if first && path.starts_with("/susar/") {
                    let _ = sock.write_all(&body[..body.len() / 2]).await;
                    tokio::time::sleep(std::time::Duration::from_secs(600)).await;
                }
                let _ = sock.write_all(&body).await;
            });
        }
    });
    TestServer { addr, log }
}

fn routes(items: &[(&str, &[u8])]) -> Routes {
    items
        .iter()
        .map(|(p, b)| (p.to_string(), vec![b.to_vec()]))
        .collect()
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("akis-fix-hls-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn manager(dir: &Path) -> Arc<Manager> {
    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, dir.to_path_buf()).unwrap();
    mgr.allow_insecure_http.store(true, Ordering::Relaxed);
    mgr
}

/// Sahte FFmpeg betiğini özel araç yolu olarak tanımlar (gerçek FFmpeg'e bağlı kalmamak için).
#[cfg(unix)]
fn set_fake_ffmpeg(mgr: &Manager, dir: &Path, script: &str) {
    use akis_core::manager::tools::{ToolKind, ToolsConfig};
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("sahte-ffmpeg.sh");
    fs::write(&p, script).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    let mut cfg = ToolsConfig::default();
    cfg.custom_paths
        .insert(ToolKind::Ffmpeg, p.to_string_lossy().into_owned());
    mgr.set_tools_config(cfg).unwrap();
}

fn dir_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn sample_aes_and_drm_are_refused_without_writing() {
    let cases: [&[u8]; 3] = [
        b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://kimlik\",KEYFORMAT=\"com.apple.streamingkeydelivery\",KEYFORMATVERSIONS=\"1\"\n#EXTINF:4,\n/seg1.ts\n#EXT-X-ENDLIST\n",
        b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:text/plain;base64,AAAA\",KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"\n#EXT-X-MAP:URI=\"/init.mp4\"\n#EXTINF:4,\n/seg1.m4s\n#EXT-X-ENDLIST\n",
        b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"/key.bin\"\n#EXTINF:4,\n/seg1.ts\n#EXT-X-ENDLIST\n",
    ];
    for (i, pl) in cases.iter().enumerate() {
        let srv = serve(routes(&[
            ("/index.m3u8", pl),
            ("/seg1.ts", b"SIFRELI-BAYTLAR"),
            ("/seg1.m4s", b"SIFRELI-BAYTLAR"),
            ("/init.mp4", b"\0\0\0\x10ftypisom----"),
            ("/key.bin", b"0123456789ABCDEF"),
        ]))
        .await;
        let tmp = temp_dir(&format!("drm{i}"));
        let mgr = manager(&tmp);
        let out_dir = tmp.join("cikti");
        fs::create_dir_all(&out_dir).unwrap();
        let err = mgr
            .download_hls_stream(&srv.url("/index.m3u8"), &out_dir.join("video.ts"), 2, &[])
            .await
            .expect_err("DRM'li akış reddedilmeli")
            .to_string();
        assert_eq!(err, HLS_DRM_MESSAGE, "durum {i}");
        assert!(dir_names(&out_dir).is_empty(), "durum {i}: dosya kalmamalı");
        // Listeden başka hiçbir şey (anahtar, parça, MAP) istenmemeli.
        let reqs: Vec<String> = srv.requested("/").into_iter().map(|(p, _)| p).collect();
        assert_eq!(reqs, vec!["/index.m3u8".to_string()], "durum {i}");
        let _ = fs::remove_dir_all(&tmp);
    }
}

#[tokio::test]
async fn fmp4_map_and_byterange_are_applied() {
    // Tek dosyada (media.mp4) başlatma bölümü + iki parça; ikinci parçanın aralık başlangıcı yok.
    let mut media = b"\0\0\0\x20ftypiso6\0\0\0\0iso6dashcmfc\0\0\0\0".to_vec();
    assert_eq!(media.len(), 32);
    media.extend((0..268u32).map(|i| (i * 7 % 251) as u8));
    let init2 = b"\0\0\0\x18ftypcmfcINIT-IKI-".to_vec();
    let part3 = b"\0\0\0\x10moofUCUNCU-PARCA".to_vec();
    let playlist = |prefix: &str| {
        format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n#EXT-X-PLAYLIST-TYPE:VOD\n\
             #EXT-X-MAP:URI=\"{prefix}media.mp4\",BYTERANGE=\"32@0\"\n\
             #EXTINF:4,\n#EXT-X-BYTERANGE:100@32\n{prefix}media.mp4\n\
             #EXTINF:4,\n#EXT-X-BYTERANGE:50\n{prefix}media.mp4\n\
             #EXT-X-MAP:URI=\"{prefix}init2.mp4\"\n\
             #EXTINF:4,\n{prefix}part3.m4s\n"
        )
        .into_bytes()
    };
    let srv = serve(routes(&[
        ("/index.m3u8", &playlist("/")),
        ("/media.mp4", &media),
        ("/init2.mp4", &init2),
        ("/part3.m4s", &part3),
        ("/norange/index.m3u8", &playlist("/norange/")),
        ("/norange/media.mp4", &media),
        ("/norange/init2.mp4", &init2),
        ("/norange/part3.m4s", &part3),
    ]))
    .await;

    let mut expected = media[0..32].to_vec();
    expected.extend_from_slice(&media[32..132]);
    expected.extend_from_slice(&media[132..182]);
    expected.extend_from_slice(&init2);
    expected.extend_from_slice(&part3);

    let tmp = temp_dir("fmp4");
    let mgr = manager(&tmp);
    for (prefix, name) in [("/", "video"), ("/norange/", "yedek")] {
        let out = tmp.join(format!("{name}.ts"));
        let res = mgr
            .download_hls_stream(&srv.url(&format!("{prefix}index.m3u8")), &out, 3, &[])
            .await
            .unwrap();
        // fMP4 olduğu için uzantı .mp4'e döner; .ts hiç oluşmaz.
        assert_eq!(res.path, tmp.join(format!("{name}.mp4")));
        assert!(!out.exists());
        assert!(!tmp.join(format!("{name}.akis.segs")).exists());
        assert_eq!(res.segments_total, 3);
        assert_eq!(res.bytes_written, expected.len() as u64);
        assert_eq!(fs::read(&res.path).unwrap(), expected, "{prefix}");
        assert!(res.notes.is_empty() && res.audio_path.is_none());
    }

    // Aralıklar HTTP Range ile istenmeli (offset'siz aralık öncekinin sonundan sürer).
    let mut ranges: Vec<String> = srv
        .requested("/media.mp4")
        .into_iter()
        .filter_map(|(_, r)| r)
        .collect();
    ranges.sort();
    assert_eq!(ranges, vec!["bytes=0-31", "bytes=132-181", "bytes=32-131"]);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn byterange_without_offset_needs_previous_subrange() {
    let base = Url::parse("http://127.0.0.1/x/index.m3u8").unwrap();
    let err = parse_hls_playlist(
        &base,
        "#EXTM3U\n#EXTINF:4,\n#EXT-X-BYTERANGE:10\na.mp4\n#EXT-X-ENDLIST\n",
    )
    .unwrap_err();
    assert!(err.contains("BYTERANGE"), "{err}");
    let pl = parse_hls_playlist(
        &base,
        "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:4,\n#EXT-X-BYTERANGE:10@5\na.mp4\n#EXTINF:4,\n#EXT-X-BYTERANGE:7\na.mp4\n",
    )
    .unwrap();
    assert!(!pl.is_live, "PLAYLIST-TYPE:VOD canlı sayılmamalı");
    let r: Vec<_> = pl
        .segments
        .iter()
        .map(|s| s.byte_range.map(|r| (r.length, r.offset)))
        .collect();
    assert_eq!(r, vec![Some((10, 5)), Some((7, 15))]);
}

#[tokio::test]
async fn live_playlist_is_refused_by_vod_download_and_recorded_by_live_recorder() {
    let live = |seq: u64, segs: &[u64], end: bool| {
        let mut s = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{seq}\n");
        for n in segs {
            s.push_str(&format!("#EXTINF:1.0,\n/c{n}.ts\n"));
        }
        if end {
            s.push_str("#EXT-X-ENDLIST\n");
        }
        s.into_bytes()
    };
    let mut r = routes(&[
        ("/canli.m3u8", &live(0, &[0, 1], false)),
        ("/c0.ts", b"\x47CANLI-0|"),
        ("/c1.ts", b"\x47CANLI-1|"),
        ("/c2.ts", b"\x47CANLI-2|"),
        ("/c3.ts", b"\x47CANLI-3|"),
    ]);
    // Canlı kayıt için zamanla kayan pencere: [0,1] → [1,2] → [2,3]+ENDLIST.
    r.insert(
        "/kayan.m3u8".into(),
        vec![
            live(0, &[0, 1], false),
            live(1, &[1, 2], false),
            live(2, &[2, 3], true),
        ],
    );
    let srv = serve(r).await;
    let tmp = temp_dir("live");
    let mgr = manager(&tmp);

    let out_dir = tmp.join("cikti");
    fs::create_dir_all(&out_dir).unwrap();
    let err = mgr
        .download_hls_stream(&srv.url("/canli.m3u8"), &out_dir.join("yayin.ts"), 2, &[])
        .await
        .expect_err("canlı liste dosya olarak indirilmemeli")
        .to_string();
    assert!(err.contains("canlı yayın"), "{err}");
    assert!(dir_names(&out_dir).is_empty());
    assert!(srv.requested("/c0").is_empty(), "parça istenmemeli");

    // Canlı kayıt: liste yeniden çekilir, yeni parçalar sırayla eklenir, ENDLIST ile biter.
    #[cfg(unix)]
    set_fake_ffmpeg(&mgr, &tmp, "#!/bin/sh\necho donusturulemedi >&2\nexit 1\n");
    let res = mgr
        .record_live_hls(
            &srv.url("/kayan.m3u8"),
            &out_dir.join("kayit"),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap();
    if res.kept_ts_fallback {
        assert_eq!(res.path, out_dir.join("kayit.ts"));
        assert_eq!(
            fs::read(&res.path).unwrap(),
            b"\x47CANLI-0|\x47CANLI-1|\x47CANLI-2|\x47CANLI-3|"
        );
    }
    assert_eq!(res.segments_recorded, 4);
    assert_eq!(res.segments_skipped, 0);
    assert_eq!(
        srv.requested("/c1.ts").len(),
        1,
        "aynı parça iki kez alınmamalı"
    );

    // Hiç parça alınamayan canlı kayıt "tamam" dememeli.
    let err = mgr
        .record_live_hls(
            &srv.url("/olmayan.m3u8"),
            &out_dir.join("bos"),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .expect_err("liste yoksa hata vermeli")
        .to_string();
    assert!(err.contains("HTTP 404"), "{err}");
    assert!(!out_dir.join("bos.ts").exists());
    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn master_with_separate_audio_downloads_audio_too() {
    let master = b"#EXTM3U\n\
        #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"ses\",NAME=\"Turkce\",LANGUAGE=\"tr\",DEFAULT=YES,AUTOSELECT=YES,URI=\"ses/a.m3u8\"\n\
        #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=1280x720,AUDIO=\"ses\"\n\
        video/yuksek.m3u8\n\
        #EXT-X-STREAM-INF:BANDWIDTH=200000,AUDIO=\"ses\"\n\
        video/dusuk.m3u8\n";
    let media = |a: &str, b: &str| {
        format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n{a}\n#EXTINF:4,\n{b}\n#EXT-X-ENDLIST\n"
        )
        .into_bytes()
    };
    let v1 = b"\x47VIDEO-1|".to_vec();
    let v2 = b"\x47VIDEO-2|".to_vec();
    let a1 = b"\xFF\xF1SES-1|".to_vec();
    let a2 = b"\xFF\xF1SES-2|".to_vec();
    let srv = serve(routes(&[
        ("/master.m3u8", master),
        ("/video/yuksek.m3u8", &media("v1.ts", "v2.ts")),
        ("/video/v1.ts", &v1),
        ("/video/v2.ts", &v2),
        ("/ses/a.m3u8", &media("a1.aac", "a2.aac")),
        ("/ses/a1.aac", &a1),
        ("/ses/a2.aac", &a2),
    ]))
    .await;
    let video: Vec<u8> = [v1.clone(), v2.clone()].concat();
    let audio: Vec<u8> = [a1.clone(), a2.clone()].concat();

    // 1) FFmpeg birleştiremezse: video + ayrı ses dosyası + açık not.
    let tmp = temp_dir("audio-fail");
    let mgr = manager(&tmp);
    set_fake_ffmpeg(
        &mgr,
        &tmp,
        "#!/bin/sh\necho birlestirme-hatasi >&2\nexit 1\n",
    );
    let res = mgr
        .download_hls_stream(&srv.url("/master.m3u8"), &tmp.join("film.ts"), 2, &[])
        .await
        .unwrap();
    assert_eq!(res.path, tmp.join("film.ts"));
    assert_eq!(fs::read(&res.path).unwrap(), video);
    let ap = res.audio_path.clone().expect("ses ayrı dosyada olmalı");
    assert_eq!(ap, tmp.join("film-ses.aac"));
    assert_eq!(fs::read(&ap).unwrap(), audio);
    assert_eq!(res.segments_total, 4);
    assert!(
        res.notes
            .iter()
            .any(|n| n.contains("ses ayrı") && n.contains("birlestirme-hatasi")),
        "{:?}",
        res.notes
    );
    assert!(!tmp.join("film.akis-mux.mp4").exists());
    assert!(srv.requested("/video/dusuk").is_empty());
    let _ = fs::remove_dir_all(&tmp);

    // 2) FFmpeg varsa: video ve ses tek .mp4'te birleşir, ara dosyalar silinir.
    let tmp = temp_dir("audio-mux");
    let mgr = manager(&tmp);
    set_fake_ffmpeg(
        &mgr,
        &tmp,
        "#!/bin/sh\nfor last; do :; done\n/bin/cat \"$5\" \"$7\" > \"$last\"\n",
    );
    let res = mgr
        .download_hls_stream(&srv.url("/master.m3u8"), &tmp.join("film.ts"), 2, &[])
        .await
        .unwrap();
    assert_eq!(res.path, tmp.join("film.mp4"));
    assert_eq!(fs::read(&res.path).unwrap(), [video, audio].concat());
    assert!(res.audio_path.is_none());
    assert!(!tmp.join("film.ts").exists() && !tmp.join("film-ses.aac").exists());
    assert_eq!(
        dir_names(&tmp)
            .into_iter()
            .filter(|n| n.starts_with("film"))
            .collect::<Vec<_>>(),
        vec!["film.mp4".to_string()]
    );
    let _ = fs::remove_dir_all(&tmp);
}

/// Yarıda susan ya da 503 veren tek parça videoyu ne asar ne düşürür: parça yeniden istenir.
#[tokio::test]
async fn silent_or_failing_segment_is_requested_again() {
    let list = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n/a.ts\n#EXTINF:4,\n/susar/b.ts\n\
        #EXTINF:4,\n/hata/c.ts\n#EXT-X-ENDLIST\n";
    let (a, b, c) = ([b'a'; 1880], [b'b'; 1880], [b'c'; 1880]);
    let server = serve(routes(&[
        ("/liste.m3u8", list.as_bytes()),
        ("/a.ts", &a),
        ("/susar/b.ts", &b),
        ("/hata/c.ts", &c),
    ]))
    .await;
    let dir = temp_dir("susan");
    let mgr = manager(&dir);
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        mgr.download_hls_stream(&server.url("/liste.m3u8"), &dir.join("film"), 3, &[]),
    )
    .await
    .expect("susan parça indirmeyi asmamalı")
    .unwrap();
    assert_eq!(fs::read(&out.path).unwrap(), [a, b, c].concat());
    assert_eq!(server.requested("/susar/").len(), 2);
    let _ = fs::remove_dir_all(&dir);
}
