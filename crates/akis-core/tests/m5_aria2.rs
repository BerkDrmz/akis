use std::fs;
use std::sync::Arc;
use std::time::Duration;

use akis_core::links::base64_encode;
use akis_core::manager::aria2::parse_metalink_xml;
use akis_core::manager::torrent::create_torrent;
use akis_core::secrets::MemoryStore;
use akis_core::{Manager, Store};
use serde_json::{Value, json};

async fn rpc(client: &reqwest::Client, url: &str, body: Value) -> Value {
    let resp = client
        .post(url)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    serde_json::from_str(&resp.text().await.unwrap()).unwrap()
}

#[tokio::test]
async fn m04_aria2_rpc_auth_origin_metalink_torrent_and_shell_guard() {
    let tmp = std::env::temp_dir().join(format!("akis-m5-aria2-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    // Metalink v4 XML ayrıştırma (M04 fark)
    let ml_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <metalink xmlns="urn:ietf:params:xml:ns:metalink">
      <file name="ubuntu.iso">
        <size>1048576</size>
        <hash type="sha-256">0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef</hash>
        <url priority="1">https://mirror1.example.org/ubuntu.iso</url>
        <url priority="2">https://mirror2.example.org/ubuntu.iso</url>
      </file>
    </metalink>"#;
    let parsed_ml = parse_metalink_xml(ml_xml).unwrap();
    assert_eq!(parsed_ml.len(), 1);
    assert_eq!(parsed_ml[0].name, "ubuntu.iso");
    assert_eq!(parsed_ml[0].urls.len(), 2);
    assert_eq!(
        parsed_ml[0].sha256.as_deref(),
        Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
    );

    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, tmp.clone()).unwrap();
    mgr.set_secret_store(Arc::new(MemoryStore::default()));
    mgr.set_trash(Arc::new(|p| fs::remove_file(p)), Duration::ZERO);

    let secret = mgr.ensure_aria2_secret().unwrap();
    let srv = mgr.start_aria2_rpc(0, false, secret.clone()).await.unwrap();
    let url = format!("http://{}/jsonrpc", srv.addr);
    let client = reqwest::Client::new();
    let tok = format!("token:{secret}");

    // 1. Web sayfalarından gelen Origin başlığı 403 ile reddedilir
    let origin_resp = client
        .post(&url)
        .header("Origin", "https://evil.example")
        .body(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "aria2.getVersion", "params": [&tok] })
                .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(origin_resp.status().as_u16(), 403);

    // 2. Gizli anahtar zorunlu
    let no_tok = rpc(
        &client,
        &url,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "aria2.getVersion", "params": [] }),
    )
    .await;
    assert!(no_tok.get("error").is_some());

    // 3. addUri + kabuk çalıştıran seçenek (on-download-complete) yok sayılır
    let add_res = rpc(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "aria2.addUri",
            "params": [
                &tok,
                ["https://cdn.example.org/file.bin", "https://mirror.example.org/file.bin"],
                {
                    "out": "dosya.bin",
                    "pause": "true",
                    "split": "4",
                    "on-download-complete": "/bin/sh -c evil",
                    "gid": "0123456789abcdef"
                }
            ]
        }),
    )
    .await;
    assert_eq!(
        add_res.get("result").and_then(|v| v.as_str()),
        Some("0123456789abcdef")
    );

    // getOption içinde on-download-complete olmamalı!
    let opts = rpc(
        &client,
        &url,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "aria2.getOption", "params": [&tok, "0123456789abcdef"] }),
    )
    .await;
    assert!(opts.pointer("/result/on-download-complete").is_none());
    assert_eq!(
        opts.pointer("/result/out").and_then(|v| v.as_str()),
        Some("dosya.bin")
    );

    // 4. addMetalink (RFC 5854)
    let ml_res = rpc(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "aria2.addMetalink",
            "params": [&tok, base64_encode(ml_xml.as_bytes()), { "pause": "true" }]
        }),
    )
    .await;
    let ml_gids = ml_res.get("result").and_then(|v| v.as_array()).unwrap();
    assert_eq!(ml_gids.len(), 1);

    // 5. addTorrent (base64 .torrent)
    let sample = tmp.join("t.txt");
    fs::write(&sample, b"aria2 torrent testi").unwrap();
    let (tor_bytes, _) = create_torrent(&sample, &[], None, false, None).unwrap();
    let tor_res = rpc(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "aria2.addTorrent",
            "params": [&tok, base64_encode(&tor_bytes), [], { "pause": "true" }]
        }),
    )
    .await;
    assert!(
        tor_res
            .get("result")
            .and_then(|v| v.as_str())
            .is_some_and(|g| g.starts_with("b0"))
    );

    // 6. system.multicall (getVersion + getGlobalStat)
    let mc = rpc(
        &client,
        &url,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "system.multicall",
            "params": [[
                { "methodName": "aria2.getVersion", "params": [&tok] },
                { "methodName": "aria2.getGlobalStat", "params": [&tok] }
            ]]
        }),
    )
    .await;
    let arr = mc.get("result").and_then(|v| v.as_array()).unwrap();
    assert_eq!(arr.len(), 2);
    assert!(arr[0][0].get("version").is_some());
    assert_eq!(
        arr[1][0].get("numWaiting").and_then(|v| v.as_str()),
        Some("2")
    );

    // 7. system.listMethods
    let methods = rpc(
        &client,
        &url,
        json!({ "jsonrpc": "2.0", "id": 7, "method": "system.listMethods", "params": [] }),
    )
    .await;
    assert!(
        methods
            .get("result")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().any(|m| m.as_str() == Some("aria2.addMetalink")))
    );

    srv.stop();
    let _ = fs::remove_dir_all(&tmp);
}
