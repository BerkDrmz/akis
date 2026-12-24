//! I11: yardımcı araçları resmî kaynağından özet doğrulamalı indirme ve güncelleme.
//! Ağ yalnızca bu bilgisayardaki sınama sunucusu (127.0.0.1); internete çıkılmaz.

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use akis_core::Store;
use akis_core::manager::Manager;
use akis_core::manager::tools::{
    ToolKind, ToolSource, ToolUseGuard, UpdateOutcome, official_source_for, parse_sums,
    rollback_binary, tool_installs, zip_member,
};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

type Routes = Arc<Mutex<HashMap<String, Vec<u8>>>>;
type Hits = Arc<Mutex<Vec<String>>>;

/// Verilen yolları sunan küçük HTTP sunucusu; gelen istek yollarını kaydeder.
async fn serve(routes: Routes) -> (String, Hits) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let hits: Hits = Arc::default();
    let seen = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let routes = routes.clone();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf);
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                seen.lock().unwrap().push(path.clone());
                let body = routes.lock().unwrap().get(&path).cloned();
                // Yolu "/parca/" ile başlayanlar sunucuda parça parça istenebilir.
                if let (true, Some(b)) = (path.starts_with("/parca/"), &body)
                    && let Some(r) = head.lines().find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("range: bytes=")
                            .map(String::from)
                    })
                {
                    let (f, t) = r.split_once('-').unwrap();
                    let (f, t): (usize, usize) = (f.parse().unwrap(), t.parse().unwrap());
                    let t = t.min(b.len() - 1);
                    // İlk istenen büyük parça bir kez yarıda kesilir: yalnızca o parça yinelenir.
                    let cut = path.contains("kopuk") && f == 0 && t > 0 && {
                        let mut h = seen.lock().unwrap();
                        let first = !h.iter().any(|x| x == "koptu");
                        if first {
                            h.push("koptu".into());
                        }
                        first
                    };
                    // İkinci büyük parça ilk seferde donar: beklenmeden başka bağlantıdan istenir.
                    if path.contains("kopuk") && f == 2 * 1024 * 1024 {
                        let first = {
                            let mut h = seen.lock().unwrap();
                            let first = !h.iter().any(|x| x == "dondu");
                            if first {
                                h.push("dondu".into());
                            }
                            first
                        };
                        if first {
                            tokio::time::sleep(std::time::Duration::from_secs(90)).await;
                            return;
                        }
                    }
                    let end = if cut { t / 2 } else { t };
                    let mut out = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {f}-{t}/{}\r\nConnection: close\r\n\r\n",
                        t + 1 - f,
                        b.len()
                    )
                    .into_bytes();
                    out.extend_from_slice(&b[f..=end]);
                    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                    let _ = s.write_all(&out).await;
                    return;
                }
                let resp = match body {
                    Some(b) => {
                        let mut r = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            b.len()
                        )
                        .into_bytes();
                        r.extend_from_slice(&b);
                        r
                    }
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                };
                let _ = s.write_all(&resp).await;
            });
        }
    });
    (base, hits)
}

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// Elle kurulan ZIP: (ad, içerik, deflate mi).
fn zip_with(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data, deflate) in entries {
        let (method, stored): (u16, Vec<u8>) = if *deflate {
            let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            e.write_all(data).unwrap();
            (8, e.finish().unwrap())
        } else {
            (0, data.to_vec())
        };
        let crc = crc32fast::hash(data);
        let off = out.len() as u32;
        let common = |v: &mut Vec<u8>| {
            v.extend_from_slice(&20u16.to_le_bytes()); // sürüm
            v.extend_from_slice(&0u16.to_le_bytes()); // bayraklar
            v.extend_from_slice(&method.to_le_bytes());
            v.extend_from_slice(&[0; 4]); // zaman
            v.extend_from_slice(&crc.to_le_bytes());
            v.extend_from_slice(&(stored.len() as u32).to_le_bytes());
            v.extend_from_slice(&(data.len() as u32).to_le_bytes());
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // ek alan
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&stored);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // yapan sürüm
        common(&mut central);
        central.extend_from_slice(&[0; 6]); // yorum, disk, iç öznitelik
        // Dış öznitelik: "@" ile biten adlar sembolik bağlantı, diğerleri çalıştırılabilir dosya.
        let mode: u32 = if name.ends_with('@') {
            0o120_777
        } else {
            0o100_755
        };
        central.extend_from_slice(&(mode << 16).to_le_bytes());
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_off = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn sums_lists_in_every_published_format() {
    let a = "1".repeat(64);
    let b = "2".repeat(64);
    // yt-dlp SHA2-256SUMS: birçok dosya, tam ad eşleşmeli (yt-dlp ≠ yt-dlp.exe).
    let list = format!(
        "{a}  yt-dlp\n{b}  yt-dlp.exe\n{}  yt-dlp_macos\n",
        "3".repeat(64)
    );
    assert_eq!(parse_sums(&list, "yt-dlp.exe").as_deref(), Some(b.as_str()));
    assert_eq!(parse_sums(&list, "yt-dlp").as_deref(), Some(a.as_str()));
    assert_eq!(
        parse_sums(&list, "yt-dlp_linux"),
        None,
        "adlı listede tahmin yok"
    );
    // sha256sum ikili kip yıldızı.
    assert_eq!(
        parse_sums(&format!("{a} *deno.zip"), "deno.zip").as_deref(),
        Some(a.as_str())
    );
    // Deno Windows: PowerShell Get-FileHash, büyük harf ve CRLF.
    let ps = format!(
        "\r\nAlgorithm : SHA256\r\nHash      : {}\r\nPath      : C:\\a\\deno.zip\r\n\r\n",
        b.to_uppercase().replace('2', "A")
    );
    assert_eq!(
        parse_sums(&ps, "deno-x86_64-pc-windows-msvc.zip").as_deref(),
        Some("a".repeat(64).as_str())
    );
    assert_eq!(parse_sums("bozuk metin", "x"), None);
    assert_eq!(
        parse_sums(&format!("{a}\n{b}\n"), "x"),
        None,
        "iki adsız özet"
    );
}

#[test]
fn official_sources_are_https_release_assets() {
    let y = official_source_for(ToolKind::YtDlp, "macos", "aarch64").unwrap();
    assert_eq!(y.sums_name, "yt-dlp_macos.zip");
    assert!(y.zip_dir && y.zip_member.as_deref() == Some("yt-dlp_macos"));
    assert!(
        y.url
            .starts_with("https://github.com/yt-dlp/yt-dlp/releases/latest/download/")
    );
    assert!(y.sums_url.ends_with("/SHA2-256SUMS"));
    assert_eq!(
        official_source_for(ToolKind::YtDlp, "windows", "x86_64")
            .unwrap()
            .sums_name,
        "yt-dlp.exe"
    );
    let d = official_source_for(ToolKind::JsRuntime, "windows", "x86_64").unwrap();
    assert_eq!(d.zip_member.as_deref(), Some("deno.exe"));
    assert!(
        d.sums_url
            .ends_with("deno-x86_64-pc-windows-msvc.zip.sha256sum")
    );
    let d = official_source_for(ToolKind::JsRuntime, "macos", "aarch64").unwrap();
    assert_eq!(d.zip_member.as_deref(), Some("deno"));
    let f = official_source_for(ToolKind::Ffmpeg, "macos", "aarch64").unwrap();
    assert!(f.follow_latest && f.url.starts_with("https://") && f.url.contains("/macos/arm64/"));
    assert_eq!(f.sums_name, "ffmpeg.zip");
    assert!(official_source_for(ToolKind::Ffmpeg, "windows", "x86_64").is_none());
    let g = official_source_for(ToolKind::GalleryDl, "macos", "aarch64").unwrap();
    assert_eq!(g.sums_name, "gallery-dl_macos");
    assert!(
        g.url
            .starts_with("https://github.com/gdl-org/builds/releases/latest/download/")
    );
    assert!(official_source_for(ToolKind::GalleryDl, "macos", "x86_64").is_none());
    assert!(official_source_for(ToolKind::YtDlp, "plan9", "mips").is_none());
}

#[test]
fn digest_comes_from_github_release_info() {
    let sha = "a3".repeat(32);
    let info = format!(
        r#"{{"tag_name":"1","assets":[{{"name":"baska","digest":"sha256:{}"}},{{"name":"gallery-dl_macos","digest":"sha256:{sha}"}},{{"name":"ozetsiz","digest":null}}]}}"#,
        "b4".repeat(32)
    );
    assert_eq!(parse_sums(&info, "gallery-dl_macos"), Some(sha));
    assert_eq!(parse_sums(&info, "ozetsiz"), None);
    assert_eq!(parse_sums(&info, "yok"), None);
    assert_eq!(
        parse_sums(r#"{"message":"API rate limit exceeded"}"#, "x"),
        None
    );
}

#[test]
fn zip_member_reads_stored_and_deflated_and_checks_crc() {
    let big = b"deno ".repeat(2000);
    let z = zip_with(&[("README.md", b"oku", false), ("deno-x/deno", &big, true)]);
    assert_eq!(zip_member(&z, "deno").unwrap(), big);
    assert_eq!(zip_member(&z, "README.md").unwrap(), b"oku");
    assert!(zip_member(&z, "node").is_err());
    // İçerik bozulunca CRC yakalar.
    let mut bad = zip_with(&[("deno", b"abcdef", false)]);
    let at = bad.windows(6).position(|w| w == b"abcdef").unwrap();
    bad[at] = b'X';
    assert!(zip_member(&bad, "deno").unwrap_err().contains("CRC"));
    assert!(zip_member(b"zip degil", "deno").is_err());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn update_tool_installs_verifies_skips_current_and_restores_on_failure() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = std::env::temp_dir().join(format!("akis-i11-upd-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let data = tmp.join("veri");
    let dl = tmp.join("indirilenler");
    fs::create_dir_all(&data).unwrap();
    fs::create_dir_all(&dl).unwrap();
    let store = Store::open(&data.join("akis.db")).unwrap();
    let m = Manager::new(Arc::new(store), dl.clone()).unwrap();
    let mdir = m.tools_managed_dir();
    assert_eq!(
        mdir,
        data.join("araclar"),
        "araçlar veri klasöründe, indirmelerde değil"
    );

    let routes: Routes = Arc::default();
    let (base, hits) = serve(routes.clone()).await;
    let set = |path: &str, body: &[u8]| {
        routes.lock().unwrap().insert(path.into(), body.to_vec());
    };
    let count = |path: &str| hits.lock().unwrap().iter().filter(|p| *p == path).count();
    let src = ToolSource {
        url: format!("{base}/yt-dlp_macos"),
        sums_url: format!("{base}/SHA2-256SUMS"),
        sums_name: "yt-dlp_macos".into(),
        ..Default::default()
    };
    let publish = |body: &[u8]| {
        set("/yt-dlp_macos", body);
        set(
            "/SHA2-256SUMS",
            format!("{}  yt-dlp\n{}  yt-dlp_macos\n", "0".repeat(64), sha(body)).as_bytes(),
        );
    };

    // 1. İlk kurulum.
    let v1 = b"#!/bin/sh\necho 2026.11.01\n";
    publish(v1);
    let u = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap();
    assert_eq!(u.outcome, UpdateOutcome::Installed);
    assert_eq!(u.version.as_deref(), Some("2026.11.01"));
    assert_eq!(u.sha256, sha(v1));
    let bin = mdir.join("yt-dlp");
    assert_eq!(PathBuf::from(&u.path), bin);
    assert_eq!(
        fs::metadata(&bin).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::read_dir(&dl).unwrap().count(),
        0,
        "indirme klasörüne bir şey yazılmadı"
    );
    let status = m.inspect_tools();
    let yt = status.iter().find(|t| t.kind == ToolKind::YtDlp).unwrap();
    assert_eq!(yt.source, "managed");
    assert!(yt.updatable);
    let ff = status.iter().find(|t| t.kind == ToolKind::Ffmpeg).unwrap();
    assert!(ff.hint.is_some());
    assert_eq!(ff.updatable, !cfg!(windows));

    // 2. Kaynak değişmediyse yalnızca özet listesi alınır.
    let u = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap();
    assert_eq!(u.outcome, UpdateOutcome::UpToDate);
    assert_eq!((count("/SHA2-256SUMS"), count("/yt-dlp_macos")), (2, 1));

    // 3. Elle değiştirilen kopya güncel sayılmaz; yeniden indirilip düzeltilir.
    fs::write(&bin, b"#!/bin/sh\necho kurcalandi\n").unwrap();
    let u = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap();
    assert_eq!(u.outcome, UpdateOutcome::Updated);
    assert_eq!(fs::read(&bin).unwrap(), v1);

    // 4. Liste yeni sürümü duyuruyor ama gelen dosya başka: hiçbir şey yazılmaz.
    publish(b"#!/bin/sh\necho 2026.11.15\n");
    set("/yt-dlp_macos", b"#!/bin/sh\necho saldirgan\n");
    let e = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap_err();
    assert!(e.to_string().contains("SHA-256"), "{e}");
    assert_eq!(fs::read(&bin).unwrap(), v1);

    // 5. Yeni sürüm: güncellenir, önceki sürüme dönülebilir.
    let v2 = b"#!/bin/sh\necho 2026.12.01\n";
    publish(v2);
    let u = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap();
    assert_eq!(u.outcome, UpdateOutcome::Updated);
    assert_eq!(u.version.as_deref(), Some("2026.12.01"));
    rollback_binary(ToolKind::YtDlp, &mdir).unwrap();
    assert_eq!(fs::read(&bin).unwrap(), v1);
    // Geri alınca damga silinir: sonraki denetim yeni sürümü yeniden kurar.
    let u = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap();
    assert_eq!(u.outcome, UpdateOutcome::Updated);
    assert_eq!(fs::read(&bin).unwrap(), v2);

    // 6. Bu bilgisayarda çalışmayan dosya: önceki kopya geri gelir, bozuk olan saklanmaz.
    publish(b"\x7fELF bu makinede calismaz");
    let e = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap_err();
    assert!(e.to_string().contains("çalışmadı"), "{e}");
    assert_eq!(fs::read(&bin).unwrap(), v2);
    assert!(!mdir.join("yt-dlp.prev").exists());

    // 7. Araç kullanımdayken ağa bile çıkılmaz.
    publish(v1);
    let before = hits.lock().unwrap().len();
    {
        let _g = ToolUseGuard::acquire(ToolKind::YtDlp);
        let e = m.update_tool_from(ToolKind::YtDlp, &src).await.unwrap_err();
        assert!(e.to_string().contains("kullanımda"), "{e}");
    }
    assert_eq!(hits.lock().unwrap().len(), before);

    // 8. Şifresiz uzak adres reddedilir (yalnızca bu bilgisayar düz http olabilir).
    let far = ToolSource {
        url: "http://example.invalid/yt-dlp".into(),
        sums_url: "http://example.invalid/SUMS".into(),
        ..src.clone()
    };
    let e = m.update_tool_from(ToolKind::YtDlp, &far).await.unwrap_err();
    assert!(e.to_string().contains("https"), "{e}");

    // 9. Listede ad yoksa (yanlış platform dosyası) kurulmaz.
    set(
        "/SHA2-256SUMS",
        format!("{}  yt-dlp.exe\n", sha(v1)).as_bytes(),
    );
    assert!(m.update_tool_from(ToolKind::YtDlp, &src).await.is_err());

    // 10. ZIP içinden çalışma zamanı (Deno): arşivin özeti denetlenir, içindeki dosya kurulur.
    let deno = b"#!/bin/sh\necho deno 2.6.0\n";
    let z = zip_with(&[("deno", deno, true)]);
    set("/deno-aarch64-apple-darwin.zip", &z);
    set(
        "/deno-aarch64-apple-darwin.zip.sha256sum",
        format!("{}  deno-aarch64-apple-darwin.zip\n", sha(&z)).as_bytes(),
    );
    let dsrc = ToolSource {
        url: format!("{base}/deno-aarch64-apple-darwin.zip"),
        sums_url: format!("{base}/deno-aarch64-apple-darwin.zip.sha256sum"),
        sums_name: "deno-aarch64-apple-darwin.zip".into(),
        zip_member: Some("deno".into()),
        ..Default::default()
    };
    let u = m
        .update_tool_from(ToolKind::JsRuntime, &dsrc)
        .await
        .unwrap();
    assert_eq!(u.outcome, UpdateOutcome::Installed);
    assert_eq!(u.version.as_deref(), Some("deno 2.6.0"));
    assert_eq!(fs::read(mdir.join("deno")).unwrap(), deno);
    let u = m
        .update_tool_from(ToolKind::JsRuntime, &dsrc)
        .await
        .unwrap();
    assert_eq!(u.outcome, UpdateOutcome::UpToDate);

    // 11. "Son sürüm" adresi: özet, dosyanın yanındaki `.sha256`'dan okunur (FFmpeg).
    let ff = b"#!/bin/sh\necho ffmpeg version 9.1\n";
    let z = zip_with(&[("ffmpeg", ff, true)]);
    set("/latest/ffmpeg.zip", &z);
    set(
        "/latest/ffmpeg.zip.sha256",
        format!("{}  ffmpeg.zip\n", sha(&z)).as_bytes(),
    );
    let fsrc = ToolSource {
        url: format!("{base}/latest/ffmpeg.zip"),
        sums_name: "ffmpeg.zip".into(),
        zip_member: Some("ffmpeg".into()),
        follow_latest: true,
        ..Default::default()
    };
    let u = m.update_tool_from(ToolKind::Ffmpeg, &fsrc).await.unwrap();
    assert_eq!(u.outcome, UpdateOutcome::Installed);
    assert_eq!(fs::read(mdir.join("ffmpeg")).unwrap(), ff);

    // 12. Klasör sürümü: tek dosyalık kopyanın yerine geçer, geri alınabilir, eski klasör kalmaz.
    let folder = |v: &str| {
        let main = format!(
            "#!/bin/sh\ncat \"$(dirname \"$(readlink -f \"$0\")\")/_internal/surum\"\n# {v}\n"
        );
        zip_with(&[
            ("yt-dlp_macos", main.as_bytes(), true),
            ("_internal/surum", format!("{v}\n").as_bytes(), true),
            ("_internal/bag@", b"surum", false),
        ])
    };
    let zsrc = ToolSource {
        url: format!("{base}/yt-dlp_macos.zip"),
        sums_url: format!("{base}/ZSUMS"),
        sums_name: "yt-dlp_macos.zip".into(),
        zip_member: Some("yt-dlp_macos".into()),
        zip_dir: true,
        ..Default::default()
    };
    let folders = || {
        fs::read_dir(&mdir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_type().unwrap().is_dir())
            .count()
    };
    for (i, v) in ["2027.01.01", "2027.01.02", "2027.01.03"]
        .iter()
        .enumerate()
    {
        let z = folder(v);
        set("/yt-dlp_macos.zip", &z);
        set(
            "/ZSUMS",
            format!("{}  yt-dlp_macos.zip\n", sha(&z)).as_bytes(),
        );
        let u = m.update_tool_from(ToolKind::YtDlp, &zsrc).await.unwrap();
        assert_eq!(u.version.as_deref(), Some(*v));
        assert!(bin.is_symlink());
        assert_eq!(
            folders(),
            (i + 1).min(2),
            "yalnızca etkin ve önceki sürüm durur"
        );
    }
    let inner = fs::canonicalize(&bin).unwrap();
    let inner = inner.parent().unwrap().join("_internal");
    assert_eq!(fs::read(inner.join("bag@")).unwrap(), b"2027.01.03\n");
    rollback_binary(ToolKind::YtDlp, &mdir).unwrap();
    let st = m.inspect_tools();
    let yt = st.iter().find(|t| t.kind == ToolKind::YtDlp).unwrap();
    assert_eq!(yt.version.as_deref(), Some("2027.01.02"));

    // 13. Klasörden çıkan yol ya da dışarıyı gösteren bağlantı: hiçbir şey kurulmaz.
    for bad in [
        zip_with(&[("yt-dlp_macos", b"x", false), ("../disari", b"x", false)]),
        zip_with(&[
            ("yt-dlp_macos", b"x", false),
            ("a@", b"../../disari", false),
        ]),
        zip_with(&[("yt-dlp_macos", b"x", false), ("a@", b"/etc/hosts", false)]),
    ] {
        set("/yt-dlp_macos.zip", &bad);
        set(
            "/ZSUMS",
            format!("{}  yt-dlp_macos.zip\n", sha(&bad)).as_bytes(),
        );
        assert!(m.update_tool_from(ToolKind::YtDlp, &zsrc).await.is_err());
        assert!(!data.join("disari").exists() && !mdir.join("disari").exists());
    }
    let st = m.inspect_tools();
    let yt = st.iter().find(|t| t.kind == ToolKind::YtDlp).unwrap();
    assert_eq!(yt.version.as_deref(), Some("2027.01.02"));

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn auto_update_is_off_by_default_and_never_installs_new_tools() {
    let tmp = std::env::temp_dir().join(format!("akis-i11-auto-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let store = Store::open(&tmp.join("akis.db")).unwrap();
    let m = Manager::new(Arc::new(store), tmp.join("dl")).unwrap();
    assert!(
        !m.tools_config().auto_update,
        "kendiliğinden güncelleme isteğe bağlı"
    );
    assert!(m.auto_update_tools().await.is_empty());

    // Açık ama Akış'ın kurduğu araç yok: hiçbir şey indirilmez (ağa çıkılmaz).
    let mut cfg = m.tools_config();
    cfg.auto_update = true;
    m.set_tools_config(cfg).unwrap();
    assert!(m.auto_update_tools().await.is_empty());
    assert!(!m.tools_managed_dir().exists());
    let _ = fs::remove_dir_all(&tmp);
}

/// Büyük araç parçalarla iner, kopan parça yinelenir; aynı anda gelen iki istek dosyayı iki kez
/// indirmez ve ilerleme dışarıdan görülür.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn big_tool_is_fetched_in_parts_once_and_reports_progress() {
    let tmp = std::env::temp_dir().join(format!("akis-i11-parca-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let store = Store::open(&tmp.join("akis.db")).unwrap();
    let m = Manager::new(Arc::new(store), tmp.join("dl")).unwrap();

    let mut tool = b"#!/bin/sh\necho ffprobe version 9.1\nexit 0\n".to_vec();
    tool.extend((0..9_000_001u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
    let routes: Routes = Arc::default();
    let (base, hits) = serve(routes.clone()).await;
    let path = "/parca/kopuk/ffprobe";
    routes.lock().unwrap().insert(path.into(), tool.clone());
    routes.lock().unwrap().insert(
        "/SUMS".into(),
        format!("{}  ffprobe\n", sha(&tool)).into_bytes(),
    );
    let src = ToolSource {
        url: format!("{base}{path}"),
        sums_url: format!("{base}/SUMS"),
        sums_name: "ffprobe".into(),
        ..Default::default()
    };
    let watch = tokio::spawn(async {
        let mut best = 0;
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            let now = tool_installs()
                .into_iter()
                .find(|i| i.kind == ToolKind::Ffprobe);
            match now {
                Some(i) => {
                    assert!(i.total.is_none_or(|t| i.done <= t), "{i:?}");
                    best = best.max(i.done);
                }
                None if best > 0 => return best,
                None => {}
            }
        }
    });
    let (a, b) = tokio::join!(
        m.update_tool_from(ToolKind::Ffprobe, &src),
        m.update_tool_from(ToolKind::Ffprobe, &src)
    );
    let mut got = [a.unwrap().outcome, b.unwrap().outcome];
    got.sort_by_key(|o| *o == UpdateOutcome::UpToDate);
    assert_eq!(got, [UpdateOutcome::Installed, UpdateOutcome::UpToDate]);
    assert_eq!(
        fs::read(m.tools_managed_dir().join("ffprobe")).unwrap(),
        tool
    );
    // Boyut sorusu + 5 parça + kopan ve donan parçaların yinelenmesi.
    let asked = hits.lock().unwrap().iter().filter(|p| *p == path).count();
    assert_eq!(asked, 8);
    let best = tokio::time::timeout(std::time::Duration::from_secs(5), watch)
        .await
        .unwrap()
        .unwrap();
    assert!(best > 2_000_000, "ilerleme görülmedi: {best}");
    let _ = fs::remove_dir_all(&tmp);
}
