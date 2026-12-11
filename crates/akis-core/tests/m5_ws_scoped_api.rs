//! §9 / §13 #27: OpenAPI 3.1.0, kapsamlı (scoped) Bearer jetonları ve
//! RFC 6455 WebSocket canlı olay akışı (`/api/v1/ws`) entegrasyon testleri.

use std::fs;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akis_core::links::base64_encode;
use akis_core::manager::api::TokenScope;
use akis_core::manager::bencode::sha1_digest;
use akis_core::{AddRequest, Manager, Store};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("akis-ws-api-{tag}-{n}"));
    fs::create_dir_all(&d).unwrap();
    d
}

async fn read_ws_text_frame(s: &mut TcpStream) -> String {
    let mut hdr = [0u8; 2];
    tokio::time::timeout(Duration::from_secs(3), s.read_exact(&mut hdr))
        .await
        .expect("ws frame timeout")
        .expect("ws header");
    assert_eq!(hdr[0], 0x81, "FIN + Text frame bekleniyordu");
    let len_byte = hdr[1] & 0x7F;
    let payload_len: usize = if len_byte < 126 {
        len_byte as usize
    } else if len_byte == 126 {
        let mut ext = [0u8; 2];
        s.read_exact(&mut ext).await.unwrap();
        u16::from_be_bytes(ext) as usize
    } else {
        let mut ext = [0u8; 8];
        s.read_exact(&mut ext).await.unwrap();
        u64::from_be_bytes(ext) as usize
    };
    let mut body = vec![0u8; payload_len];
    s.read_exact(&mut body).await.unwrap();
    String::from_utf8(body).unwrap()
}

#[tokio::test]
async fn m5_openapi31_scoped_tokens_and_rfc6455_websocket_stream() {
    let dir = tmp_dir("ws");
    let mgr = Manager::new(Arc::new(Store::in_memory().unwrap()), dir.clone()).unwrap();
    let srv = mgr
        .start_automation_api(0, "master-admin-token".into())
        .await
        .unwrap();
    let base = format!("http://{}", srv.addr);
    let client = reqwest::Client::new();

    // 1. OpenAPI 3.1.0 belgesi herkese açık (salt okunur) sunulur.
    let oa_resp = client
        .get(format!("{base}/api/v1/openapi.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(oa_resp.status(), 200);
    let oa: serde_json::Value = serde_json::from_str(&oa_resp.text().await.unwrap()).unwrap();
    assert_eq!(oa["openapi"], "3.1.0");
    assert!(oa["paths"]["/api/v1/ws"].is_object());

    // 2. Read-only kapsamlı jeton: GET 200, POST 403, iptal sonrası 401!
    let (read_rec, read_tok) = mgr
        .issue_scoped_api_token("İzleyici", TokenScope::Read)
        .unwrap();
    assert_eq!(mgr.list_scoped_api_tokens().len(), 1);

    let r_get = client
        .get(format!("{base}/api/v1/health"))
        .bearer_auth(&read_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(r_get.status(), 200);

    let r_post = client
        .post(format!("{base}/api/v1/downloads"))
        .bearer_auth(&read_tok)
        .header("Content-Type", "application/json")
        .body(r#"{"url":"https://example.com/a.bin","queue":true}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r_post.status(), 403);

    // 3. Write kapsamlı jeton: POST /downloads 201, ama silme (Admin) 403!
    let (_write_rec, write_tok) = mgr
        .issue_scoped_api_token("Eklenti", TokenScope::Write)
        .unwrap();
    let w_post = client
        .post(format!("{base}/api/v1/downloads"))
        .bearer_auth(&write_tok)
        .header("Content-Type", "application/json")
        .body(r#"{"url":"https://example.com/ok.bin","queue":true}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(w_post.status(), 201);
    let created: serde_json::Value = serde_json::from_str(&w_post.text().await.unwrap()).unwrap();
    let dl_id = created["item"]["id"].as_i64().expect("item.id dönmeli");

    let w_del = client
        .post(format!("{base}/api/v1/downloads/{dl_id}/delete"))
        .bearer_auth(&write_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(w_del.status(), 403);

    // 4. RFC 6455 WebSocket canlı olay akışı (`GET /api/v1/ws`) — Read token ile!
    let ws_key = "dGhlIHNhbXBsZSBub25jZQ==";
    let expected_accept = base64_encode(&sha1_digest(
        format!("{ws_key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    let mut ws = TcpStream::connect(srv.addr).await.unwrap();
    let req = format!(
        "GET /api/v1/ws HTTP/1.1\r\n\
         Host: {}\r\n\
         Authorization: Bearer {read_tok}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {ws_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n",
        srv.addr
    );
    ws.write_all(req.as_bytes()).await.unwrap();

    // HTTP 101 yanıt başlıklarını oku.
    let mut hbuf = Vec::new();
    let mut b1 = [0u8; 1];
    while !hbuf.ends_with(b"\r\n\r\n") {
        ws.read_exact(&mut b1).await.unwrap();
        hbuf.push(b1[0]);
    }
    let head = String::from_utf8(hbuf).unwrap();
    assert!(head.starts_with("HTTP/1.1 101 Switching Protocols"));
    assert!(head.contains(&format!("Sec-WebSocket-Accept: {expected_accept}")));

    // İlk hello çerçevesini oku.
    let hello = read_ws_text_frame(&mut ws).await;
    let hello_json: serde_json::Value = serde_json::from_str(&hello).unwrap();
    assert_eq!(hello_json["event"], "hello");

    // Yeni kuyruk indirmesi ekle ve canlı WebSocket yayınını yakala!
    let _ = mgr
        .add(AddRequest {
            url: "https://example.com/ws-event.bin".into(),
            queue: true,
            ..Default::default()
        })
        .unwrap();
    let live_msg = read_ws_text_frame(&mut ws).await;
    assert!(
        live_msg.contains("ws-event.bin")
            || live_msg.contains("updated")
            || live_msg.contains("added")
    );
    drop(ws);

    // 5. Yeni REST uç noktaları: /api/v1/{throttle,quota,protocols,plugins} + kapsam denetimi.
    let put_ro = client
        .put(format!("{base}/api/v1/throttle"))
        .bearer_auth(&read_tok)
        .header("Content-Type", "application/json")
        .body(r#"{"enabled":true,"global_bps":512000}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(put_ro.status(), 403);

    let put_rw = client
        .put(format!("{base}/api/v1/throttle"))
        .bearer_auth(&write_tok)
        .header("Content-Type", "application/json")
        .body(r#"{"enabled":true,"global_bps":512000}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(put_rw.status(), 200);

    for path in [
        "/api/v1/throttle",
        "/api/v1/quota",
        "/api/v1/protocols",
        "/api/v1/plugins",
    ] {
        let resp = client
            .get(format!("{base}{path}"))
            .bearer_auth(&read_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "{path}");
    }

    // 6. Yeni MCP araçları (get_throttle, set_throttle, get_quota, list_protocols, list_plugins).
    let mcp_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 91,
        "method": "tools/call",
        "params": { "name": "list_plugins", "arguments": {} }
    });
    let mcp_resp = akis_core::manager::mcp::handle_mcp_request(&mgr, &mcp_req).unwrap();
    assert_eq!(mcp_resp["result"]["isError"], false);
    assert_eq!(
        mcp_resp["result"]["structuredContent"]["reference_catalog"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // 7. Read token iptal edilince hemen 401 döner.
    assert!(mgr.revoke_scoped_api_token(&read_rec.id).unwrap());
    let revoked = client
        .get(format!("{base}/api/v1/health"))
        .bearer_auth(&read_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), 401);

    srv.stop();
    let _ = fs::remove_dir_all(&dir);
}
