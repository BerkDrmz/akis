//! §13 #1 (HTTP/2 & Alt-Svc h3/h2 protokol öğrenme ve zarif geri düşme) ve
//! §13 #29 (WASM ikili doğrulama, Ed25519 imzalı katalog, yetenek sandbox'ı, sabitleme/geri alma).

use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use akis_core::manager::plugins::{
    DEFAULT_WASM_FUEL, WasmTrap, enforce_http_capability, execute_wasm_plugin, reference_plugins,
    resolve_ipfs_reference, run_wasm_url_rewriter, sign_plugin_manifest, verify_signed_plugin,
};
use akis_core::manager::protocol_cache::{HttpProtocol, parse_alt_svc};
use akis_core::{Manager, Store};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-p2-protoplug-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn p0_alt_svc_protocol_learning_and_h3_downgrade() {
    let dir = tmp_dir("altsvc");
    let entries = parse_alt_svc(r#"h3=":443"; ma=86400, h2="cdn2.example:8443"; ma=3600"#);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].alpn, "h3");
    assert_eq!(entries[0].port, 443);
    assert_eq!(entries[0].max_age_secs, 86400);
    assert_eq!(entries[1].host.as_deref(), Some("cdn2.example"));
    assert_eq!(entries[1].port, 8443);
    assert!(parse_alt_svc("clear").is_empty());

    // Canlı HTTP sunucusuyla `Alt-Svc` yoklama ve h3 başarısızlığında geri düşme.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b).await;
            let _ = s
                .write_all(
                    b"HTTP/1.1 200 OK\r\nAlt-Svc: h3=\":443\"; ma=600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    });

    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    let prof = mgr
        .probe_host_protocol(&format!("http://{addr}/file.bin"))
        .await
        .unwrap();
    assert_eq!(prof.negotiated, HttpProtocol::Http1);
    assert_eq!(prof.preferred, HttpProtocol::Http3);
    assert_eq!(prof.alt_svc.len(), 1);

    let downgraded = mgr.record_h3_failure("127.0.0.1").unwrap().unwrap();
    assert_eq!(downgraded.preferred, HttpProtocol::Http1);
    assert_eq!(downgraded.h3_failures, 1);

    // Canlı HTTP indirme sırasında gelen `Alt-Svc` başlığı Manager::learn tarafından otomatik öğrenilir!
    let dl_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dl_addr = dl_listener.local_addr().unwrap();
    let payload = b"hello-alt-svc-payload";
    tokio::spawn(async move {
        for _ in 0..4 {
            let Ok((mut s, _)) = dl_listener.accept().await else {
                break;
            };
            let mut b = [0u8; 2048];
            let _ = s.read(&mut b).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAlt-Svc: h3=\":443\"; ma=7200, h2=\":443\"; ma=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = s.write_all(hdr.as_bytes()).await;
            let _ = s.write_all(payload).await;
        }
    });
    let mgr2 = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    mgr2.allow_insecure_http
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let rec = mgr2
        .add(akis_core::AddRequest {
            url: format!("http://{dl_addr}/auto.bin"),
            dir: Some(dir.clone()),
            ..Default::default()
        })
        .unwrap();
    let mut ok = false;
    for _ in 0..80 {
        if mgr2
            .list()
            .unwrap()
            .into_iter()
            .any(|cur| cur.id == rec.id && cur.status == akis_core::Status::Done)
        {
            ok = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(ok, "indirme tamamlanmalı");
    let learned = mgr2.host_protocols();
    let auto_prof = learned
        .get("127.0.0.1")
        .expect("Alt-Svc otomatik kaydedilmeli");
    assert_eq!(auto_prof.preferred, HttpProtocol::Http3);
    assert_eq!(auto_prof.alt_svc.len(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p2_wasm_signed_catalog_capabilities_pinning_and_rollback() {
    let dir = tmp_dir("plugins");
    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();

    // Ed25519 katalog imzalayıcı anahtarı üret.
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let trusted = vec![hex::encode(kp.public_key().as_ref())];

    // 3 referans eklenti (IPFS site çözücü, medya etiketleyici, Matrix bildirim kanalı).
    let refs = reference_plugins();
    assert_eq!(refs.len(), 3);

    for (manifest, wasm) in &refs {
        let env = sign_plugin_manifest(manifest.clone(), &kp).unwrap();
        let installed = mgr.install_signed_plugin(&env, wasm, &trusted).unwrap();
        assert!(installed.enabled);
    }
    assert_eq!(mgr.installed_plugins().len(), 3);

    // Kurcalanmış WASM ikilisi reddedilir!
    let (mut m0, mut bad_wasm) = refs[0].clone();
    bad_wasm.push(0x00);
    let env0 = sign_plugin_manifest(m0.clone(), &kp).unwrap();
    assert!(verify_signed_plugin(&env0, &bad_wasm, &trusted).is_err());

    // Güvenilmeyen imzacı reddedilir!
    assert!(verify_signed_plugin(&env0, &refs[0].1, &["00".repeat(32)]).is_err());

    // Yetenek tabanlı HTTP sandbox denetimi (ipfs.io & *.dweb.link izinli; başka site veya localhost reddedilir!).
    assert!(enforce_http_capability(&m0, "https://ipfs.io/ipfs/QmExample12345").is_ok());
    assert!(enforce_http_capability(&m0, "https://bafy.ipfs.dweb.link/a.bin").is_ok());
    assert!(enforce_http_capability(&m0, "https://evil.example/steal").is_err());
    assert!(enforce_http_capability(&m0, "https://127.0.0.1/secret").is_err());
    assert!(enforce_http_capability(&m0, "http://ipfs.io/plain").is_err());

    // IPFS örnek çözücü.
    assert_eq!(
        resolve_ipfs_reference(
            "ipfs://QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG/readme",
            "https://ipfs.io"
        )
        .unwrap(),
        "https://ipfs.io/ipfs/QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG/readme"
    );

    // Sürüm güncelleme, sabitleme ve geri alma (rollback).
    m0.version = "1.1.0".into();
    let env_v11 = sign_plugin_manifest(m0.clone(), &kp).unwrap();
    let upd = mgr
        .install_signed_plugin(&env_v11, &refs[0].1, &trusted)
        .unwrap();
    assert_eq!(upd.manifest.version, "1.1.0");
    assert_eq!(
        upd.previous_manifest.as_ref().map(|p| p.version.as_str()),
        Some("1.0.0")
    );

    // 1.1.0 sürümüne sabitle → 1.2.0 kurulumu engellenir!
    mgr.pin_plugin_version(&m0.id, Some("1.1.0".into()))
        .unwrap();
    let mut m_v12 = m0.clone();
    m_v12.version = "1.2.0".into();
    let env_v12 = sign_plugin_manifest(m_v12, &kp).unwrap();
    assert!(
        mgr.install_signed_plugin(&env_v12, &refs[0].1, &trusted)
            .is_err()
    );

    // Önceki sürüme geri al (rollback → 1.0.0).
    let rolled = mgr.rollback_plugin(&m0.id).unwrap();
    assert_eq!(rolled.manifest.version, "1.0.0");

    let _ = fs::remove_dir_all(&dir);
}

fn push_uleb(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn push_section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    push_uleb(out, body.len() as u32);
    out.extend_from_slice(body);
}

/// Gerçek WASM Core v1 modülü üretir:
/// - `import env.akis_log(i32, i32) -> ()` (func 0)
/// - `import env.akis_http_check(i32, i32) -> i32` (func 1)
/// - `export resolve_url(ptr: i32, len: i32) -> i32`:
///   1) doğrusal bellekteki `ptr..ptr+len` baytlarını döngüyle küçük harfe çevirir (`A..Z` → `a..z`)
///   2) `env.akis_log(ptr, len)` ve `env.akis_http_check(ptr, len)` çağırır
///   3) `len` döndürür.
fn build_lowercase_url_rewriter_wasm() -> Vec<u8> {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();

    // Section 1 (Type):
    //   type 0: (i32, i32) -> ()
    //   type 1: (i32, i32) -> (i32)
    push_section(
        &mut wasm,
        1,
        &[
            2, // 2 types
            0x60, 2, 0x7f, 0x7f, 0, // type 0
            0x60, 2, 0x7f, 0x7f, 1, 0x7f, // type 1
        ],
    );

    // Section 2 (Import): env.akis_log (type 0), env.akis_http_check (type 1)
    let mut imp = vec![2u8];
    for (name, tidx) in [("akis_log", 0u8), ("akis_http_check", 1u8)] {
        imp.push(3);
        imp.extend_from_slice(b"env");
        imp.push(name.len() as u8);
        imp.extend_from_slice(name.as_bytes());
        imp.push(0x00); // func
        imp.push(tidx);
    }
    push_section(&mut wasm, 2, &imp);

    // Section 3 (Function): 1 local func (func 2) with type 1
    push_section(&mut wasm, 3, &[1, 1]);

    // Section 5 (Memory): 1 page min, 2 pages max
    push_section(&mut wasm, 5, &[1, 1, 1, 2]);

    // Section 7 (Export): resolve_url -> func 2
    let mut exp = vec![1u8, 11];
    exp.extend_from_slice(b"resolve_url");
    exp.extend_from_slice(&[0x00, 2]);
    push_section(&mut wasm, 7, &exp);

    // Section 10 (Code): locals = [i: i32 (idx 2), ch: i32 (idx 3)]
    #[rustfmt::skip]
    let code: Vec<u8> = vec![
        1, 2, 0x7f, // 1 local group: 2 x i32 (local 2 = i, local 3 = ch)
        // i = 0
        0x41, 0x00, 0x21, 0x02,
        // block $done (0x40)
        0x02, 0x40,
          // loop $again (0x40)
          0x03, 0x40,
            // if (i >= len) br $done (depth 1)
            0x20, 0x02, // local.get i
            0x20, 0x01, // local.get len
            0x4e,       // i32.ge_s
            0x0d, 0x01, // br_if 1 ($done)
            // ch = mem[ptr + i]
            0x20, 0x00, // local.get ptr
            0x20, 0x02, // local.get i
            0x6a,       // i32.add
            0x2d, 0x00, 0x00, // i32.load8_u align=0 offset=0
            0x22, 0x03, // local.tee ch
            // if ch >= 'A' (65)
            0x41, 0x41, 0x4e, // i32.const 65; i32.ge_s (note: 65 in signed LEB128 is 0xc1, 0x00!)
            0x00, // placeholder replaced below
    ];
    let _ = code;

    // Açık ve net sLEB128 ile gerçek döngü bayt kodu (65 = 0xc1 0x00, 90 = 0xda 0x00, 32 = 0x20):
    #[rustfmt::skip]
    let body_ops: Vec<u8> = vec![
        1, 2, 0x7f, // locals: local 2 = i, local 3 = ch
        0x41, 0x00, 0x21, 0x02, // i = 0
        0x02, 0x40,             // block $done
          0x03, 0x40,           //   loop $again
            0x20, 0x02,         //     local.get i
            0x20, 0x01,         //     local.get len
            0x4e,               //     i32.ge_s
            0x0d, 0x01,         //     br_if 1 ($done)
            // ch = load8_u(ptr + i)
            0x20, 0x00, 0x20, 0x02, 0x6a,
            0x2d, 0x00, 0x00,
            0x22, 0x03,         //     local.tee ch
            0x41, 0xc1, 0x00,   //     i32.const 65 ('A')
            0x4e,               //     i32.ge_s
            0x04, 0x40,         //     if
              0x20, 0x03,       //       local.get ch
              0x41, 0xda, 0x00, //       i32.const 90 ('Z')
              0x4c,             //       i32.le_s
              0x04, 0x40,       //       if
                0x20, 0x00, 0x20, 0x02, 0x6a, // addr = ptr + i
                0x20, 0x03, 0x41, 0x20, 0x6a, // ch + 32
                0x3a, 0x00, 0x00,             // i32.store8
              0x0b,             //       end
            0x0b,               //     end
            // i = i + 1
            0x20, 0x02, 0x41, 0x01, 0x6a, 0x21, 0x02,
            0x0c, 0x00,         //     br 0 ($again)
          0x0b,                 //   end loop
        0x0b,                   // end block
        // env.akis_log(ptr, len)
        0x20, 0x00, 0x20, 0x01, 0x10, 0x00,
        // drop(env.akis_http_check(ptr, len))
        0x20, 0x00, 0x20, 0x01, 0x10, 0x01, 0x1a,
        // return len
        0x20, 0x01,
        0x0b,
    ];
    let mut sec10 = vec![1u8];
    push_uleb(&mut sec10, body_ops.len() as u32);
    sec10.extend_from_slice(&body_ops);
    push_section(&mut wasm, 10, &sec10);
    wasm
}

/// Sonsuz döngü içeren zararlı WASM modülü (yakıt koruması testi).
fn build_infinite_loop_wasm() -> Vec<u8> {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    push_section(&mut wasm, 1, &[1, 0x60, 0, 0]);
    push_section(&mut wasm, 3, &[1, 0]);
    push_section(&mut wasm, 7, &[1, 4, b'h', b'a', b'n', b'g', 0x00, 0]);
    // body: 0 locals; loop; br 0; end; end
    push_section(
        &mut wasm,
        10,
        &[1, 6, 0, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x0b],
    );
    wasm
}

/// Sınır dışı bellek okumaya çalışan WASM modülü.
fn build_oob_memory_wasm() -> Vec<u8> {
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    push_section(&mut wasm, 1, &[1, 0x60, 0, 1, 0x7f]);
    push_section(&mut wasm, 3, &[1, 0]);
    push_section(&mut wasm, 5, &[1, 0, 1]); // 1 page = 65536 bytes
    push_section(&mut wasm, 7, &[1, 3, b'o', b'o', b'b', 0x00, 0]);
    // i32.const 70000 (sLEB128: 0xf0 0xa2 0x04); i32.load align=0 offset=0; end
    push_section(
        &mut wasm,
        10,
        &[1, 9, 0, 0x41, 0xf0, 0xa2, 0x04, 0x28, 0x00, 0x00, 0x0b],
    );
    wasm
}

#[test]
fn p2_wasm_bytecode_sandbox_executes_rewriter_enforces_fuel_memory_and_caps() {
    let (manifest, _) = reference_plugins().into_iter().next().unwrap();
    let wasm = build_lowercase_url_rewriter_wasm();

    // 1. İzinli URL (`ipfs.io`): gerçek WASM bayt kodu doğrusal bellekte URL'yi küçük harfe çevirir,
    //    `akis_log` günlüğünü kaydeder ve `akis_http_check` yetenek denetiminden geçer.
    let (rewritten, exec) = run_wasm_url_rewriter(
        &wasm,
        &manifest,
        "HTTPS://IPFS.IO/ipfs/QmTestHash123",
        DEFAULT_WASM_FUEL,
    )
    .unwrap();
    assert_eq!(rewritten, "https://ipfs.io/ipfs/qmtesthash123");
    assert_eq!(exec.logs, vec!["https://ipfs.io/ipfs/qmtesthash123"]);
    assert!(exec.fuel_consumed > 100 && exec.fuel_consumed < DEFAULT_WASM_FUEL);

    // 2. İzinsiz alan adı (`evil.example`) veya SSRF (`127.0.0.1`): WASM içinden `akis_http_check` reddedilir!
    let err_host = run_wasm_url_rewriter(
        &wasm,
        &manifest,
        "HTTPS://EVIL.EXAMPLE/steal",
        DEFAULT_WASM_FUEL,
    )
    .unwrap_err();
    assert!(matches!(err_host, WasmTrap::CapabilityDenied(_)));

    let err_ssrf = run_wasm_url_rewriter(
        &wasm,
        &manifest,
        "HTTPS://127.0.0.1/secret",
        DEFAULT_WASM_FUEL,
    )
    .unwrap_err();
    assert!(matches!(err_ssrf, WasmTrap::CapabilityDenied(_)));

    // 3. Sonsuz döngü içeren zararlı modül: yakıt sınırı (`OutOfFuel`) ile deterministik durdurulur.
    let loop_wasm = build_infinite_loop_wasm();
    let err_fuel = execute_wasm_plugin(&loop_wasm, &manifest, "hang", &[], None, 500).unwrap_err();
    assert_eq!(err_fuel, WasmTrap::OutOfFuel);

    // 4. Doğrusal bellek sınır dışı erişimi: `MemoryOutOfBounds` ile yakalanır.
    let oob_wasm = build_oob_memory_wasm();
    let err_oob =
        execute_wasm_plugin(&oob_wasm, &manifest, "oob", &[], None, DEFAULT_WASM_FUEL).unwrap_err();
    assert_eq!(err_oob, WasmTrap::MemoryOutOfBounds);
}
