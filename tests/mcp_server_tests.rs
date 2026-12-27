use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use lumen_notes_mcp::config::VaultConfig;
use lumen_notes_mcp::mcp::server::{JsonRpcRequest, LumenMcpServer};
use lumen_notes_mcp::storage::memory::InMemoryVaultClient;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

fn make_test_server() -> (LumenMcpServer<InMemoryVaultClient>, Arc<InMemoryVaultClient>) {
    let mut files = HashMap::new();
    files.insert(
        "alpha.md".to_string(),
        "---\ntags: [work/mcp]\npinned: true\n---\n# Alpha\nLink to [[beta]] #work/mcp\n- [ ] !!1 Build server\n[^1]: Alpha footnote".to_string(),
    );
    files.insert(
        "beta.md".to_string(),
        "# Beta\nReferenced by [[alpha]].\n![[alpha]]".to_string(),
    );
    files.insert(
        "tpl-note.md".to_string(),
        "---\ntemplate:\n  name: Meeting\n  id: \"meeting-<%- date %>\"\n  inputs:\n    topic:\n      name: Topic\n      type: string\n      required: true\n---\n# Meeting: <%- topic %>\n".to_string(),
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
    let server = LumenMcpServer::new(vault.clone());
    (server, vault)
}

async fn call_tool_json(server: &LumenMcpServer<InMemoryVaultClient>, name: &str, args: Value) -> Value {
    let resp = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: Some(json!(1)),
            method: "tools/call".to_string(),
            params: Some(json!({ "name": name, "arguments": args })),
        })
        .await
        .expect("response expected");
    assert!(resp.error.is_none(), "unexpected JSON-RPC error: {:?}", resp.error);
    let result = resp.result.unwrap();
    assert!(
        result.get("isError").and_then(|v| v.as_bool()) != Some(true),
        "unexpected tool error: {result}"
    );
    let text = result["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

#[tokio::test]
async fn mcp_protocol_negotiation_and_listings() {
    let (server, _) = make_test_server();

    for ver in ["2025-06-18", "2025-03-26", "2024-11-05"] {
        let resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: Some("2.0".to_string()),
                id: Some(json!(1)),
                method: "initialize".to_string(),
                params: Some(json!({
                    "protocolVersion": ver,
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "1.0.0" }
                })),
            })
            .await
            .unwrap();
        let result = resp.result.unwrap();
        assert_eq!(result["protocolVersion"], ver);
        assert_eq!(result["serverInfo"]["name"], "lumen-notes-mcp");
    }

    // Notifications return None
    let notif = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: None,
            method: "notifications/initialized".to_string(),
            params: None,
        })
        .await;
    assert!(notif.is_none());

    // tools/list returns all 23 tools
    let tools_resp = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: Some(json!(2)),
            method: "tools/list".to_string(),
            params: None,
        })
        .await
        .unwrap();
    let tools = tools_resp.result.unwrap()["tools"].as_array().unwrap().clone();
    assert_eq!(tools.len(), 23);

    // resources/list & resources/templates/list
    let res_resp = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: Some(json!(3)),
            method: "resources/list".to_string(),
            params: None,
        })
        .await
        .unwrap();
    assert_eq!(
        res_resp.result.unwrap()["resources"].as_array().unwrap().len(),
        3
    );

    let tpl_resp = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: Some(json!(4)),
            method: "resources/templates/list".to_string(),
            params: None,
        })
        .await
        .unwrap();
    assert_eq!(
        tpl_resp.result.unwrap()["resourceTemplates"]
            .as_array()
            .unwrap()[0]["uriTemplate"],
        "lumen://notes/{+id}"
    );
}

#[tokio::test]
async fn mcp_server_end_to_end_tools_and_resources() {
    let (server, vault) = make_test_server();

    // Stats include configured Lumen URL
    let stats = call_tool_json(&server, "vault_stats", json!({})).await;
    assert_eq!(stats["totalNotes"], 3);
    assert_eq!(stats["lumenUrl"], "https://notes.example.com");

    // Get note returns Lumen URL & backlinks
    let alpha = call_tool_json(&server, "get_note", json!({ "id": "alpha" })).await;
    assert_eq!(alpha["url"], "https://notes.example.com/notes/alpha");
    assert_eq!(alpha["backlinks"], json!(["beta"]));

    // Resolve note embeds
    let embeds = call_tool_json(&server, "resolve_note_embeds", json!({ "id": "beta" })).await;
    assert!(embeds["expandedContent"].as_str().unwrap().contains("> # Alpha"));

    // Footnotes
    let fn1 = call_tool_json(
        &server,
        "get_footnotes",
        json!({ "noteId": "alpha", "footnoteId": "1" }),
    )
    .await;
    assert_eq!(fn1["content"], "Alpha footnote");

    // Rename note atomically rewrites backlinks
    let rename = call_tool_json(
        &server,
        "rename_note",
        json!({ "oldId": "beta", "newId": "gamma" }),
    )
    .await;
    assert_eq!(rename["updatedReferences"], json!(["alpha"]));
    assert_eq!(rename["newUrl"], "https://notes.example.com/notes/gamma");
    assert!(vault.has_file("gamma.md").await);
    assert!(!vault.has_file("beta.md").await);
    assert!(vault.get_raw_file("alpha.md").await.unwrap().contains("[[gamma]]"));

    // Rename tag across frontmatter + inline
    let retag = call_tool_json(
        &server,
        "rename_or_delete_tag",
        json!({ "oldTag": "work/mcp", "newTag": "eng/mcp" }),
    )
    .await;
    assert_eq!(retag["updatedNotes"], json!(["alpha"]));
    let updated_alpha = vault.get_raw_file("alpha.md").await.unwrap();
    assert!(updated_alpha.contains("eng/mcp"));

    // Task completion
    call_tool_json(
        &server,
        "manage_task",
        json!({ "noteId": "alpha", "action": "complete", "taskIndex": 0 }),
    )
    .await;
    assert!(vault
        .get_raw_file("alpha.md")
        .await
        .unwrap()
        .contains("- [x] !!1 Build server"));

    // Create note from template
    let created = call_tool_json(
        &server,
        "create_note_from_template",
        json!({ "template": "Meeting", "inputs": { "topic": "Architecture" } }),
    )
    .await;
    assert!(created["url"]
        .as_str()
        .unwrap()
        .starts_with("https://notes.example.com/notes/meeting-"));
    assert!(created["content"]
        .as_str()
        .unwrap()
        .contains("# Meeting: Architecture"));

    // Upload & list attachment
    let upload = call_tool_json(
        &server,
        "upload_attachment",
        json!({
            "path": "assets/hello.txt",
            "contentBase64": BASE64.encode(b"hello world")
        }),
    )
    .await;
    assert_eq!(upload["path"], "assets/hello.txt");
    let attachments = call_tool_json(&server, "list_attachments", json!({})).await;
    assert_eq!(attachments["total"], 1);

    // Resources read
    let guide_resp = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: Some(json!(10)),
            method: "resources/read".to_string(),
            params: Some(json!({ "uri": "lumen://syntax-guide" })),
        })
        .await
        .unwrap();
    assert!(guide_resp.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Lumen Notes Syntax"));

    let note_res = server
        .handle_request(JsonRpcRequest {
            jsonrpc: Some("2.0".to_string()),
            id: Some(json!(11)),
            method: "resources/read".to_string(),
            params: Some(json!({ "uri": "lumen://notes/gamma" })),
        })
        .await
        .unwrap();
    assert!(note_res.result.unwrap()["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("# Beta"));
}
