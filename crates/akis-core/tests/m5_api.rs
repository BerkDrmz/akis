use std::fs;
use std::sync::Arc;
use std::time::Duration;

use akis_core::secrets::MemoryStore;
use akis_core::{MAIN_QUEUE, Manager, Store};

#[tokio::test]
async fn m03_local_api_auth_origin_guard_schema_and_crud() {
    let tmp = std::env::temp_dir().join(format!("akis-m5-api-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, tmp.clone()).unwrap();
    mgr.set_secret_store(Arc::new(MemoryStore::default()));
    mgr.set_trash(Arc::new(|p| fs::remove_file(p)), Duration::ZERO);

    let tok = mgr.ensure_automation_api_token().unwrap();
    assert_eq!(tok.len(), 48);
    let srv = mgr.start_automation_api(0, tok.clone()).await.unwrap();
    let base = format!("http://{}", srv.addr);
    let client = reqwest::Client::new();

    // 1. Yayımlanan JSON Şeması geçerli ve $defs içeriyor
    let schema_resp = client
        .get(format!("{base}/api/v1/schema"))
        .send()
        .await
        .unwrap();
    assert_eq!(schema_resp.status().as_u16(), 200);
    let schema_val: serde_json::Value =
        serde_json::from_str(&schema_resp.text().await.unwrap()).unwrap();
    assert!(schema_val.pointer("/$defs/DownloadItem").is_some());

    // 2. Token olmadan 401
    let unauth = client
        .get(format!("{base}/api/v1/downloads"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // 3. Tarayıcı Origin başlığıyla 403 (web sayfalarına kapalı!)
    let cors_try = client
        .get(format!("{base}/api/v1/downloads"))
        .header("Origin", "https://evil.example")
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(cors_try.status().as_u16(), 403);

    // 4. Gizli modda indirme ekle (kuyrukta, çerezli) + listele
    let add_resp = client
        .post(format!("{base}/api/v1/downloads"))
        .bearer_auth(&tok)
        .header("Content-Type", "application/json")
        .body(
            serde_json::json!({
                "url": "https://cdn.example.org/app.iso",
                "name": "app.iso",
                "queue": true,
                "private": true,
                "cookies": "SESSION=secret123"
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(add_resp.status().as_u16(), 201);
    let added: serde_json::Value = serde_json::from_str(&add_resp.text().await.unwrap()).unwrap();
    let id = added.pointer("/item/id").and_then(|v| v.as_i64()).unwrap();
    assert_eq!(
        added.pointer("/item/private").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        added.pointer("/item/file_exists").and_then(|v| v.as_bool()),
        Some(false)
    );

    // 5. Parçalı toplu ekleme (2 parça)
    let b1 = client
        .post(format!("{base}/api/v1/downloads/batch"))
        .bearer_auth(&tok)
        .header("Content-Type", "application/json")
        .body(
            serde_json::json!({
                "batch_id": "b-1",
                "chunk_index": 0,
                "chunk_count": 2,
                "urls": ["https://cdn.example.org/p1.bin"]
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(b1.status().as_u16(), 202);
    let b2 = client
        .post(format!("{base}/api/v1/downloads/batch"))
        .bearer_auth(&tok)
        .header("Content-Type", "application/json")
        .body(
            serde_json::json!({
                "batch_id": "b-1",
                "chunk_index": 1,
                "chunk_count": 2,
                "urls": ["https://cdn.example.org/p2.bin"]
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(b2.status().as_u16(), 200);
    let b2v: serde_json::Value = serde_json::from_str(&b2.text().await.unwrap()).unwrap();
    assert_eq!(b2v.get("added").and_then(|v| v.as_u64()), Some(2));

    // 6. Kuyruk durdur & listeden kaldır
    let stop_q = client
        .post(format!("{base}/api/v1/queues/{MAIN_QUEUE}/stop"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(stop_q.status().as_u16(), 200);

    let rm = client
        .post(format!("{base}/api/v1/downloads/{id}/remove"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(rm.status().as_u16(), 200);

    let health = client
        .get(format!("{base}/api/v1/health"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(health.status().as_u16(), 200);
    let hv: serde_json::Value = serde_json::from_str(&health.text().await.unwrap()).unwrap();
    assert_eq!(
        hv.pointer("/counts/total").and_then(|v| v.as_u64()),
        Some(2)
    );

    srv.stop();
    let _ = fs::remove_dir_all(&tmp);
}
