use std::fs;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use akis_core::manager::mcp::run_mcp_stdio;
use akis_core::{Manager, SiteRule, Store};
use serde_json::{Value, json};

#[test]
fn m05_mcp_stdio_lifecycle_and_all_core_tools() {
    let tmp = std::env::temp_dir().join(format!("akis-m5-mcp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let store = Arc::new(Store::in_memory().unwrap());
    let mgr = Manager::new(store, tmp.clone()).unwrap();
    mgr.set_trash(Arc::new(|p| fs::remove_file(p)), Duration::ZERO);
    mgr.set_site_rules(vec![SiteRule {
        site: "*.example.org".into(),
        connections: Some(4),
        ..Default::default()
    }])
    .unwrap();

    let lines = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {
                "name": "add_download",
                "arguments": {
                    "url": "https://cdn.example.org/model.gguf",
                    "queue": true,
                    "private": true,
                    "cookies": "SID=priv"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "search_downloads", "arguments": { "query": "model" } }
        }),
        json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": { "name": "dry_run_rule", "arguments": { "url": "https://cdn.example.org/model.gguf" } }
        }),
        json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": { "name": "queue_stop", "arguments": {} }
        }),
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "get_stats", "arguments": {} }
        }),
        json!({
            "jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": { "name": "remove", "arguments": { "id": 1, "trash_file": false } }
        }),
    ];

    let input = lines
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let mut output = Vec::new();
    run_mcp_stdio(&mgr, Cursor::new(input.as_bytes()), &mut output).unwrap();

    let out_str = String::from_utf8(output).unwrap();
    let resps: Vec<Value> = out_str
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // 9 girdiden 1'i notification olduğu için 8 yanıt döner.
    assert_eq!(resps.len(), 8);
    assert_eq!(
        resps[0]
            .pointer("/result/serverInfo/name")
            .and_then(|v| v.as_str()),
        Some("akis-mcp")
    );

    // tools/list: 21 araç (belgelerdeki liste; araç eklenirse belgeler de güncellenmeli)
    // ve `remove` üzerinde destructiveHint=true
    let tools = resps[1]
        .pointer("/result/tools")
        .and_then(|v| v.as_array())
        .unwrap();
    let mut names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(|v| v.as_str()))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "add_download",
            "add_torrent",
            "dry_run_rule",
            "explain_failure",
            "get_download",
            "get_quota",
            "get_stats",
            "get_throttle",
            "list_plugins",
            "list_protocols",
            "list_rules",
            "move",
            "pause",
            "queue_list",
            "queue_start",
            "queue_stop",
            "remove",
            "resume",
            "retry",
            "search_downloads",
            "set_throttle",
        ],
        "docs/ARCHITECTURE.md, FEATURES.md #27 ve PARITY M05'teki araç listesi"
    );
    let rm_tool = tools
        .iter()
        .find(|t| t.get("name").and_then(|v| v.as_str()) == Some("remove"))
        .unwrap();
    assert_eq!(
        rm_tool
            .pointer("/annotations/destructiveHint")
            .and_then(|v| v.as_bool()),
        Some(true)
    );

    // add_download (private=true)
    assert_eq!(
        resps[2]
            .pointer("/result/isError")
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    assert_eq!(
        resps[2]
            .pointer("/result/structuredContent/item/private")
            .and_then(|v| v.as_bool()),
        Some(true)
    );

    // search_downloads
    assert_eq!(
        resps[3]
            .pointer("/result/structuredContent/items")
            .and_then(|v| v.as_array())
            .map(Vec::len),
        Some(1)
    );

    // dry_run_rule
    assert_eq!(
        resps[4]
            .pointer("/result/structuredContent/matched_rule/site")
            .and_then(|v| v.as_str()),
        Some("*.example.org")
    );

    // get_stats + remove
    assert_eq!(
        resps[6]
            .pointer("/result/structuredContent/counts/total")
            .and_then(|v| v.as_u64()),
        Some(1)
    );
    assert_eq!(
        resps[7]
            .pointer("/result/structuredContent/removed")
            .and_then(|v| v.as_u64()),
        Some(1)
    );

    let _ = fs::remove_dir_all(&tmp);
}
