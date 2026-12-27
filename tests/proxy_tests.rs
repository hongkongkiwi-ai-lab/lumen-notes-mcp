use clap::Parser;
use lumen_notes_mcp::config::{Cli, VaultConfig};
use lumen_notes_mcp::proxy::{apply_proxy_to_client_builder, redact_proxy_url, resolve_proxy_config};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[test]
fn redact_proxy_url_hides_credentials() {
    assert_eq!(
        redact_proxy_url("http://alice:s3cr3t@proxy.internal:8080"),
        "http://***:***@proxy.internal:8080/"
    );
    assert_eq!(
        redact_proxy_url("socks5://bob:topsecret@127.0.0.1:1080"),
        "socks5://***:***@127.0.0.1:1080"
    );
    assert_eq!(
        redact_proxy_url("https://tokenonly@proxy.example.com:8443/path"),
        "https://***@proxy.example.com:8443/path"
    );
    assert_eq!(
        redact_proxy_url("http://proxy.internal:3128"),
        "http://proxy.internal:3128"
    );
    assert_eq!(
        redact_proxy_url("user:pass@proxy.local:8080"),
        "***:***@proxy.local:8080"
    );
}

#[test]
fn cli_proxy_overrides_env_and_emits_redacted_warning() {
    let env = vec![
        (
            "HTTPS_PROXY".to_string(),
            "http://envuser:envsecret@env-proxy.local:8080".to_string(),
        ),
        (
            "SOCKS_PROXY".to_string(),
            "socks5://socksuser:sockssecret@127.0.0.1:1080".to_string(),
        ),
    ];

    let res = resolve_proxy_config(
        Some("http://cliuser:clisecret@cli-proxy.local:3128"),
        None,
        &env,
    );

    assert_eq!(
        res.proxy_url.as_deref(),
        Some("http://cliuser:clisecret@cli-proxy.local:3128")
    );
    assert_eq!(res.warnings.len(), 1);
    let warning = &res.warnings[0];
    assert!(warning.contains("Warning: --proxy"));
    assert!(warning.contains("HTTPS_PROXY"));
    assert!(warning.contains("SOCKS_PROXY"));
    assert!(warning.contains("***:***"));
    assert!(!warning.contains("clisecret"));
    assert!(!warning.contains("envsecret"));
    assert!(!warning.contains("sockssecret"));
    assert!(!warning.contains("cliuser"));
    assert!(!warning.contains("envuser"));
}

#[test]
fn cli_no_proxy_overrides_env_case_insensitively_and_warns() {
    let env = vec![(
        "no_proxy".to_string(),
        "localhost,127.0.0.1".to_string(),
    )];

    let res = resolve_proxy_config(None, Some("localhost,.corp.local"), &env);
    assert_eq!(res.no_proxy.as_deref(), Some("localhost,.corp.local"));
    assert_eq!(res.warnings.len(), 1);
    assert!(res.warnings[0].contains("Warning: --no-proxy"));
    assert!(res.warnings[0].contains("no_proxy=localhost,127.0.0.1"));
}

#[test]
fn no_warning_when_only_cli_or_only_env_is_set() {
    let cli_only = resolve_proxy_config(
        Some("http://127.0.0.1:8080"),
        Some("localhost"),
        &[],
    );
    assert_eq!(cli_only.proxy_url.as_deref(), Some("http://127.0.0.1:8080"));
    assert_eq!(cli_only.no_proxy.as_deref(), Some("localhost"));
    assert!(cli_only.warnings.is_empty());

    let env = vec![
        ("HTTP_PROXY".to_string(), "http://127.0.0.1:8080".to_string()),
        ("NO_PROXY".to_string(), "localhost".to_string()),
    ];
    let env_only = resolve_proxy_config(None, None, &env);
    assert_eq!(env_only.proxy_url.as_deref(), Some("http://127.0.0.1:8080"));
    assert_eq!(env_only.no_proxy.as_deref(), Some("localhost"));
    assert!(env_only.warnings.is_empty());
}

#[test]
fn supports_socks_proxy_and_case_insensitive_env_vars() {
    let socks_env = vec![(
        "socks_proxy".to_string(),
        "socks5://127.0.0.1:1080".to_string(),
    )];
    let res = resolve_proxy_config(None, None, &socks_env);
    assert_eq!(res.proxy_url.as_deref(), Some("socks5://127.0.0.1:1080"));
    assert!(res.warnings.is_empty());

    let mixed_env = vec![
        ("all_proxy".to_string(), "http://all:8080".to_string()),
        ("https_proxy".to_string(), "http://https:8443".to_string()),
        ("mcp_proxy".to_string(), "http://mcp:3128".to_string()),
    ];
    let res2 = resolve_proxy_config(None, None, &mixed_env);
    assert_eq!(res2.proxy_url.as_deref(), Some("http://mcp:3128"));
    assert!(res2.warnings.is_empty());
}

#[test]
fn cli_flags_and_legacy_alias_parse_and_warn() {
    let cli = Cli::try_parse_from([
        "lumen-notes-mcp",
        "--github-token",
        "ghp_test",
        "--github-repo",
        "owner/vault",
        "--upstream-proxy-url",
        "http://u:p@proxy.local:8080",
        "--no-proxy",
        "localhost",
    ])
    .expect("CLI should parse");

    let env = vec![("HTTP_PROXY".to_string(), "http://other:secret@env:8080".to_string())];
    let (cfg, warnings) = VaultConfig::from_cli_with_env(&cli, &env).expect("config should build");
    assert_eq!(
        cfg.upstream_proxy_url.as_deref(),
        Some("http://u:p@proxy.local:8080")
    );
    assert_eq!(cfg.no_proxy.as_deref(), Some("localhost"));
    assert_eq!(warnings.len(), 1);
    assert!(!warnings[0].contains("secret"));
    assert!(!warnings[0].contains(":p@"));
}

#[tokio::test]
async fn routes_outbound_http_request_through_local_proxy() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        let n = socket.read(&mut buf).await.unwrap();
        let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
        let response = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 10\r\nConnection: close\r\n\r\nvia-proxy!";
        socket.write_all(response.as_bytes()).await.unwrap();
        req_str
    });

    let proxy_url = format!("http://{proxy_addr}");
    let client = apply_proxy_to_client_builder(
        reqwest::Client::builder(),
        Some(&proxy_url),
        None,
    )
    .unwrap()
    .build()
    .unwrap();

    let resp = client
        .get("http://example.invalid/test-proxy")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "via-proxy!");

    let raw_proxy_req = server_task.await.unwrap();
    assert!(raw_proxy_req.starts_with("GET http://example.invalid/test-proxy HTTP/1.1"));
}

#[tokio::test]
async fn respects_no_proxy_bypass_for_direct_target() {
    let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_addr = target_listener.local_addr().unwrap();

    let target_task = tokio::spawn(async move {
        let (mut socket, _) = target_listener.accept().await.unwrap();
        let mut buf = [0u8; 1024];
        let _ = socket.read(&mut buf).await.unwrap();
        let response = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\ndirect";
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    // Point proxy to an unreachable port; NO_PROXY=127.0.0.1 should bypass it completely.
    let client = apply_proxy_to_client_builder(
        reqwest::Client::builder(),
        Some("http://127.0.0.1:1"),
        Some("127.0.0.1,localhost"),
    )
    .unwrap()
    .build()
    .unwrap();

    let resp = client
        .get(format!("http://{target_addr}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "direct");
    target_task.await.unwrap();
}
