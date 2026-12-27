use lumen_notes_mcp::config::VaultConfig;
use lumen_notes_mcp::mcp::http::build_http_router;
use lumen_notes_mcp::mcp::server::LumenMcpServer;
use lumen_notes_mcp::storage::memory::InMemoryVaultClient;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::net::TcpListener;

async fn spawn_test_http_server(api_key: Option<String>) -> String {
    let mut files = HashMap::new();
    files.insert(
        "hello.md".to_string(),
        "---\ntags: [demo]\n---\n# Hello\nWorld".to_string(),
    );
    let config = VaultConfig {
        github_token: "ghp_mock".to_string(),
        owner: "hongkongkiwi-ai-lab".to_string(),
        repo: "lumen-vault".to_string(),
        branch: "main".to_string(),
        path_prefix: String::new(),
        lumen_url: Some("https://notes.example.com".to_string()),
        cache_ttl_ms: 0,
        upstream_proxy_url: None,
        no_proxy: None,
    };
    let vault = Arc::new(InMemoryVaultClient::new(config, files));
    let server = Arc::new(LumenMcpServer::new(vault));
    let app = build_http_router(server, api_key);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn health_and_mcp_streamable_http_with_api_key() {
    let base = spawn_test_http_server(Some("secret-key-123".to_string())).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // GET /health does not require auth
    let health = client.get(format!("{base}/health")).send().await.unwrap();
    assert_eq!(health.status(), 200);
    let health_json: Value = health.json().await.unwrap();
    assert_eq!(health_json["status"], "ok");
    assert_eq!(health_json["transport"], "streamable-http");

    // POST /mcp without key -> 401
    let unauth = client
        .post(format!("{base}/mcp"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    // POST /mcp with Bearer token -> 200
    let init_resp = client
        .post(format!("{base}/mcp"))
        .header("Authorization", "Bearer secret-key-123")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init_resp.status(), 200);
    let init_json: Value = init_resp.json().await.unwrap();
    assert_eq!(init_json["result"]["serverInfo"]["name"], "lumen-notes-mcp");

    // POST /mcp with X-API-Key -> tool call get_note
    let tool_resp = client
        .post(format!("{base}/mcp"))
        .header("X-API-Key", "secret-key-123")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_note",
                "arguments": { "id": "hello" }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(tool_resp.status(), 200);
    let tool_json: Value = tool_resp.json().await.unwrap();
    let text = tool_json["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Hello"));

    // Notification -> 202 Accepted
    let notif = client
        .post(format!("{base}/mcp"))
        .header("Authorization", "Bearer secret-key-123")
        .json(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(notif.status(), 202);

    // GET /mcp -> 405 Method Not Allowed
    let get_mcp = client.get(format!("{base}/mcp")).send().await.unwrap();
    assert_eq!(get_mcp.status(), 405);
}
