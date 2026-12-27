use crate::mcp::server::{JsonRpcError, JsonRpcRequest, JsonRpcResponse, LumenMcpServer, SERVER_NAME, SERVER_VERSION};
use crate::storage::VaultBackend;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;

pub struct HttpState<V: VaultBackend> {
    pub server: Arc<LumenMcpServer<V>>,
    pub api_key: Option<String>,
}

impl<V: VaultBackend> Clone for HttpState<V> {
    fn clone(&self) -> Self {
        Self {
            server: Arc::clone(&self.server),
            api_key: self.api_key.clone(),
        }
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.len() != b_bytes.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a_bytes.iter().zip(b_bytes.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_authorized(headers: &HeaderMap, expected_key: Option<&str>) -> bool {
    let Some(expected) = expected_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return true;
    };

    if let Some(auth) = headers.get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(token) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            if constant_time_eq(token.trim(), expected) {
                return true;
            }
        }
    }

    if let Some(api_key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        if constant_time_eq(api_key.trim(), expected) {
            return true;
        }
    }

    false
}

async fn health_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "name": SERVER_NAME,
            "version": SERVER_VERSION,
            "transport": "streamable-http"
        })),
    )
}

async fn mcp_post_handler<V: VaultBackend + 'static>(
    State(state): State<HttpState<V>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if !is_authorized(&headers, state.api_key.as_deref()) {
        let err = JsonRpcResponse {
            jsonrpc: "2.0",
            id: Value::Null,
            result: None,
            error: Some(JsonRpcError {
                code: -32001,
                message: "Unauthorized: valid Bearer token or X-API-Key required".to_string(),
                data: None,
            }),
        };
        return (StatusCode::UNAUTHORIZED, Json(err)).into_response();
    }

    let trimmed = body.trim();
    if trimmed.is_empty() {
        let err = JsonRpcResponse {
            jsonrpc: "2.0",
            id: Value::Null,
            result: None,
            error: Some(JsonRpcError {
                code: -32700,
                message: "Parse error: empty request body".to_string(),
                data: None,
            }),
        };
        return (StatusCode::BAD_REQUEST, Json(err)).into_response();
    }

    // Support both single JSON-RPC request and JSON-RPC batch arrays
    if trimmed.starts_with('[') {
        let requests: Vec<JsonRpcRequest> = match serde_json::from_str(trimmed) {
            Ok(reqs) => reqs,
            Err(e) => {
                let err = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(JsonRpcError {
                        code: -32700,
                        message: format!("Parse error: {e}"),
                        data: None,
                    }),
                };
                return (StatusCode::BAD_REQUEST, Json(err)).into_response();
            }
        };

        if requests.is_empty() {
            let err = JsonRpcResponse {
                jsonrpc: "2.0",
                id: Value::Null,
                result: None,
                error: Some(JsonRpcError {
                    code: -32600,
                    message: "Invalid Request: empty batch".to_string(),
                    data: None,
                }),
            };
            return (StatusCode::BAD_REQUEST, Json(err)).into_response();
        }

        let mut responses = Vec::new();
        for req in requests {
            if let Some(resp) = state.server.handle_request(req).await {
                responses.push(resp);
            }
        }

        if responses.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return (StatusCode::OK, Json(responses)).into_response();
    }

    let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
        Ok(r) => r,
        Err(e) => {
            let err = JsonRpcResponse {
                jsonrpc: "2.0",
                id: Value::Null,
                result: None,
                error: Some(JsonRpcError {
                    code: -32700,
                    message: format!("Parse error: {e}"),
                    data: None,
                }),
            };
            return (StatusCode::BAD_REQUEST, Json(err)).into_response();
        }
    };

    match state.server.handle_request(req).await {
        Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn method_not_allowed() -> impl IntoResponse {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({
            "error": "Method not allowed. Use POST /mcp for JSON-RPC requests."
        })),
    )
}

pub fn build_http_router<V: VaultBackend + 'static>(
    server: Arc<LumenMcpServer<V>>,
    api_key: Option<String>,
) -> Router {
    let state = HttpState {
        server,
        api_key: api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
    };

    Router::new()
        .route("/health", get(health_handler))
        .route(
            "/mcp",
            post(mcp_post_handler::<V>)
                .get(method_not_allowed)
                .delete(method_not_allowed),
        )
        .with_state(state)
}

pub async fn run_http<V: VaultBackend + 'static>(
    server: Arc<LumenMcpServer<V>>,
    host: &str,
    port: u16,
    api_key: Option<String>,
) -> Result<(), String> {
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .map_err(|e| format!("Invalid bind address {host}:{port}: {e}"))?;

    let app = build_http_router(server, api_key);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("Failed to bind {addr}: {e}"))?;

    eprintln!(
        "{SERVER_NAME} v{SERVER_VERSION} listening on http://{addr} (endpoints: POST /mcp, GET /health)"
    );

    axum::serve(listener, app)
        .await
        .map_err(|e| format!("HTTP server error: {e}"))
}
