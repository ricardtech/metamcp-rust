use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use scrypt::{scrypt, Params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use unicode_normalization::UnicodeNormalization;

use crate::db::DbService;
use crate::gateway::McpGateway;
use crate::models::{JsonRpcRequest, McpServerConfig, UpdateServerRequest};

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DbService>,
    pub gateway: Arc<McpGateway>,
    pub auth_token: Option<String>,
    pub auth_secret: String,
    pub public_dir: std::path::PathBuf,
    pub started_at: Instant,
}

#[derive(Serialize, Deserialize)]
struct SessionClaims {
    sub: String,
    email: String,
    name: String,
    exp: u64,
}

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    ab.ct_eq(bb).into()
}

fn verify_better_auth_scrypt(password: &str, stored_hash: &str) -> bool {
    let Some((salt_hex, key_hex)) = stored_hash.split_once(':') else {
        return false;
    };
    let Ok(expected_key) = hex::decode(key_hex.trim()) else {
        return false;
    };
    let normalized: String = password.nfkc().collect();
    let Ok(params) = Params::new(14, 16, 1, expected_key.len()) else {
        return false;
    };
    let mut derived = vec![0u8; expected_key.len()];
    if scrypt(
        normalized.as_bytes(),
        salt_hex.trim().as_bytes(),
        &params,
        &mut derived,
    )
    .is_err()
    {
        return false;
    }
    derived.ct_eq(&expected_key).into()
}

fn sign_session(secret: &str, claims: &SessionClaims) -> String {
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap_or_default());
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(payload.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    format!("sess.{payload}.{sig}")
}

fn verify_session(secret: &str, token: &str) -> Option<SessionClaims> {
    let rest = token.strip_prefix("sess.")?;
    let (payload, sig) = rest.split_once('.')?;
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(payload.as_bytes());
    let expected_sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    if !ct_eq(sig, &expected_sig) {
        return None;
    }
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let claims: SessionClaims = serde_json::from_slice(&decoded).ok()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if claims.exp < now {
        return None;
    }
    Some(claims)
}

async fn mcp_auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let has_db_keys = state.db.is_postgres();
    if state.auth_token.is_some() || has_db_keys {
        let header_tok = req
            .headers()
            .get("x-mcp-token")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .or_else(|| {
                req.headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.strip_prefix("Bearer "))
                    .map(str::trim)
            })
            .unwrap_or_default();

        let env_ok = state
            .auth_token
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|expected| ct_eq(header_tok, expected))
            .unwrap_or(false);
        let db_ok = state.gateway.is_valid_api_key(header_tok);
        let sess_ok = verify_session(&state.auth_secret, header_tok).is_some();

        if !env_ok && !db_ok && !sess_ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "Sessão ou token inválido" })),
            )
                .into_response());
        }
    }
    Ok(next.run(req).await)
}

#[derive(Deserialize)]
struct LoginBody {
    email: String,
    password: String,
}

async fn auth_login_handler(
    State(state): State<AppState>,
    Json(body): Json<LoginBody>,
) -> impl IntoResponse {
    if body.email.trim().is_empty() || body.password.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "E-mail e senha são obrigatórios." })),
        );
    }

    let Some((user_id, name, email, stored_hash)) =
        state.db.find_user_credential(&body.email).await
    else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Usuário ou senha incorretos." })),
        );
    };

    if !verify_better_auth_scrypt(&body.password, &stored_hash) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Usuário ou senha incorretos." })),
        );
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let claims = SessionClaims {
        sub: user_id,
        email: email.clone(),
        name: name.clone(),
        exp: now + (7 * 86400),
    };
    let token = sign_session(&state.auth_secret, &claims);

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "success": true,
            "token": token,
            "user": { "name": name, "email": email }
        })),
    )
}

async fn mcp_post_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    if headers.contains_key("x-metamcp-hop") {
        return (
            StatusCode::LOOP_DETECTED,
            Json(crate::models::JsonRpcResponse::err(
                req.id,
                -32004,
                "Loop recursivo bloqueado (X-MetaMCP-Hop)",
            )),
        )
            .into_response();
    }
    Json(state.gateway.handle_rpc(req, None).await).into_response()
}

async fn mcp_endpoint_post_handler(
    State(state): State<AppState>,
    AxumPath(endpoint): AxumPath<String>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    if headers.contains_key("x-metamcp-hop") {
        return (
            StatusCode::LOOP_DETECTED,
            Json(crate::models::JsonRpcResponse::err(
                req.id,
                -32004,
                "Loop recursivo bloqueado (X-MetaMCP-Hop)",
            )),
        )
            .into_response();
    }
    Json(state.gateway.handle_rpc(req, Some(&endpoint)).await).into_response()
}

async fn mcp_get_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({
            "name": "metamcp-rust",
            "transport": "streamable_http",
            "status": "ready"
        })
        .to_string(),
    )
}

async fn mcp_delete_handler() -> impl IntoResponse {
    StatusCode::NO_CONTENT
}

async fn health_handler(State(state): State<AppState>) -> impl IntoResponse {
    let servers = state.gateway.list_server_statuses().await;
    let healthy_count = servers.iter().filter(|s| s.healthy).count();
    let tools_count = state.gateway.tools_count();
    Json(serde_json::json!({
        "status": "ok",
        "runtime": "Rust (Axum)",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime": state.started_at.elapsed().as_secs_f64(),
        "serversTotal": servers.len(),
        "serversHealthy": healthy_count,
        "toolsTotal": tools_count,
    }))
}

async fn servers_list_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.gateway.list_server_statuses().await)
}

async fn servers_upsert_handler(
    State(state): State<AppState>,
    Json(srv): Json<McpServerConfig>,
) -> impl IntoResponse {
    if srv.id.trim().is_empty() || srv.namespace.trim().is_empty() || srv.url.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "id, namespace e url são obrigatórios" })),
        );
    }
    match state.db.upsert_server(&srv).await {
        Ok(()) => {
            state.gateway.refresh_all().await;
            (StatusCode::OK, Json(serde_json::json!({ "success": true })))
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        ),
    }
}

async fn servers_import_handler(
    State(state): State<AppState>,
    Json(payload): Json<serde_json::Value>,
) -> impl IntoResponse {
    let Some(map) = payload
        .get("mcpServers")
        .and_then(|v| v.as_object())
        .or_else(|| payload.as_object())
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Envie um JSON válido com 'mcpServers'." })),
        );
    };

    let mut installed = Vec::new();
    let mut skipped = Vec::new();

    for (raw_name, cfg) in map {
        if raw_name == "mcpServers" {
            continue;
        }
        let url = cfg
            .get("url")
            .or_else(|| cfg.get("serverUrl"))
            .or_else(|| cfg.get("httpUrl"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let Some(url) = url else {
            let reason = if cfg.get("command").is_some() {
                "STDIO local requer bridge HTTP/supergateway; informe 'url' Streamable HTTP/SSE"
            } else {
                "Campo 'url' ausente"
            };
            skipped.push(serde_json::json!({ "name": raw_name, "reason": reason }));
            continue;
        };

        let mut headers = std::collections::HashMap::new();
        if let Some(hdrs) = cfg.get("headers").and_then(|v| v.as_object()) {
            for (hk, hv) in hdrs {
                if let Some(s) = hv.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    headers.insert(hk.trim().to_string(), s.to_string());
                }
            }
        }

        let auth_header = cfg
            .get("bearerToken")
            .or_else(|| cfg.get("bearer_token"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let transport = cfg
            .get("type")
            .or_else(|| cfg.get("transport"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_lowercase())
            .unwrap_or_else(|| {
                if url.ends_with("/sse") {
                    "sse".to_string()
                } else {
                    "streamable_http".to_string()
                }
            });

        let slug: String = raw_name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect();

        let srv = McpServerConfig {
            id: slug.clone(),
            name: raw_name.clone(),
            namespace: slug,
            url: url.to_string(),
            transport,
            auth_header,
            headers,
            has_oauth: false,
            enabled: true,
            timeout_ms: 15_000,
        };

        match state.db.upsert_server(&srv).await {
            Ok(()) => installed.push(raw_name.clone()),
            Err(e) => skipped.push(serde_json::json!({ "name": raw_name, "reason": e })),
        }
    }

    if !installed.is_empty() {
        state.gateway.refresh_all().await;
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "success": true,
            "installed": installed,
            "skipped": skipped
        })),
    )
}

async fn servers_update_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<UpdateServerRequest>,
) -> impl IntoResponse {
    if body.name.trim().is_empty() || body.url.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "name e url são obrigatórios" })),
        );
    }
    match state.db.update_server(&id, &body).await {
        Ok(true) => {
            state.gateway.refresh_all().await;
            (StatusCode::OK, Json(serde_json::json!({ "success": true })))
        }
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Servidor não encontrado" })),
        ),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        ),
    }
}

async fn servers_test_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    match state.gateway.test_server(&id).await {
        Ok(result) => (StatusCode::OK, Json(serde_json::json!(result))),
        Err(err) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": err })),
        ),
    }
}

#[derive(Deserialize)]
struct ToggleBody {
    enabled: bool,
}

async fn servers_toggle_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ToggleBody>,
) -> impl IntoResponse {
    let ok = state.db.set_enabled(&id, body.enabled).await;
    if ok {
        state.gateway.refresh_all().await;
    }
    Json(serde_json::json!({ "success": ok }))
}

async fn servers_delete_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let ok = state.db.delete_server(&id).await;
    if ok {
        state.gateway.refresh_all().await;
    }
    Json(serde_json::json!({ "success": ok }))
}

async fn tools_list_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.gateway.list_tools_for_servers(None).await)
}

async fn tools_toggle_handler(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<ToggleBody>,
) -> impl IntoResponse {
    match state.db.set_tool_enabled(&name, body.enabled).await {
        Ok(()) => {
            state.gateway.refresh_all().await;
            (StatusCode::OK, Json(serde_json::json!({ "success": true })))
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        ),
    }
}

#[derive(Deserialize)]
struct ToolCallBody {
    name: String,
    #[serde(default)]
    arguments: serde_json::Value,
}

async fn tools_call_handler(
    State(state): State<AppState>,
    Json(body): Json<ToolCallBody>,
) -> impl IntoResponse {
    let started = Instant::now();
    match state
        .gateway
        .call_tool_direct(&body.name, body.arguments)
        .await
    {
        Ok(result) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "latency_ms": started.elapsed().as_millis() as u64,
                "result": result
            })),
        ),
        Err(err) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": false,
                "latency_ms": started.elapsed().as_millis() as u64,
                "error": err
            })),
        ),
    }
}

async fn namespaces_list_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.db.list_namespaces().await)
}

#[derive(Deserialize)]
struct NamespaceCreateBody {
    name: String,
    description: Option<String>,
}

async fn namespaces_create_handler(
    State(state): State<AppState>,
    Json(body): Json<NamespaceCreateBody>,
) -> impl IntoResponse {
    match state
        .db
        .create_namespace(&body.name, body.description.as_deref())
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({ "success": true }))),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err })),
        ),
    }
}

async fn namespaces_delete_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let ok = state.db.delete_namespace(&id).await;
    Json(serde_json::json!({ "success": ok }))
}

#[derive(Deserialize)]
struct NamespaceServerToggleBody {
    active: bool,
}

async fn namespaces_server_toggle_handler(
    State(state): State<AppState>,
    AxumPath((ns_id, server_id)): AxumPath<(String, String)>,
    Json(body): Json<NamespaceServerToggleBody>,
) -> impl IntoResponse {
    match state
        .db
        .set_namespace_server_status(&ns_id, &server_id, body.active)
        .await
    {
        Ok(()) => {
            state.gateway.refresh_all().await;
            (StatusCode::OK, Json(serde_json::json!({ "success": true })))
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err })),
        ),
    }
}

async fn keys_list_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.db.list_api_keys().await)
}

#[derive(Deserialize)]
struct KeyCreateBody {
    name: String,
}

async fn keys_create_handler(
    State(state): State<AppState>,
    Json(body): Json<KeyCreateBody>,
) -> impl IntoResponse {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut hasher = Sha256::new();
    hasher.update(state.auth_secret.as_bytes());
    hasher.update(body.name.as_bytes());
    hasher.update(nanos.to_le_bytes());
    let digest = hex::encode(hasher.finalize());
    let raw_key = format!("sk_mt_{}", &digest[..40]);

    match state.db.create_api_key(&body.name, &raw_key).await {
        Ok(()) => {
            state.gateway.refresh_all().await;
            (
                StatusCode::OK,
                Json(serde_json::json!({ "success": true, "key": raw_key })),
            )
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err })),
        ),
    }
}

async fn keys_delete_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let ok = state.db.delete_api_key(&id).await;
    if ok {
        state.gateway.refresh_all().await;
    }
    Json(serde_json::json!({ "success": ok }))
}

async fn logs_list_handler(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.gateway.list_call_logs())
}

async fn refresh_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.gateway.refresh_all().await;
    Json(serde_json::json!({
        "success": true,
        "toolsTotal": state.gateway.tools_count()
    }))
}

async fn serve_ui(State(state): State<AppState>) -> Response {
    let index = state.public_dir.join("index.html");
    match tokio::fs::read_to_string(index).await {
        Ok(html) => Html(html).into_response(),
        Err(_) => Html(
            "<h1>MetaMCP Rust Gateway</h1><p>Endpoint MCP em <code>POST /mcp</code></p>",
        )
        .into_response(),
    }
}

pub fn build_router(state: AppState, public_dir: &Path) -> Router {
    let mcp_routes = Router::new()
        .route(
            "/mcp",
            post(mcp_post_handler)
                .get(mcp_get_handler)
                .delete(mcp_delete_handler),
        )
        .route(
            "/metamcp/{endpoint}/mcp",
            post(mcp_endpoint_post_handler)
                .get(mcp_get_handler)
                .delete(mcp_delete_handler),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            mcp_auth_middleware,
        ));

    let admin_routes = Router::new()
        .route("/servers", get(servers_list_handler).post(servers_upsert_handler))
        .route("/servers/import", post(servers_import_handler))
        .route(
            "/servers/{id}",
            put(servers_update_handler).delete(servers_delete_handler),
        )
        .route("/servers/{id}/toggle", post(servers_toggle_handler))
        .route("/servers/{id}/test", post(servers_test_handler))
        .route("/tools", get(tools_list_handler))
        .route("/tools/call", post(tools_call_handler))
        .route("/tools/{name}/toggle", post(tools_toggle_handler))
        .route(
            "/namespaces",
            get(namespaces_list_handler).post(namespaces_create_handler),
        )
        .route("/namespaces/{id}", delete(namespaces_delete_handler))
        .route(
            "/namespaces/{id}/servers/{server_id}",
            post(namespaces_server_toggle_handler),
        )
        .route("/keys", get(keys_list_handler).post(keys_create_handler))
        .route("/keys/{id}", delete(keys_delete_handler))
        .route("/logs", get(logs_list_handler))
        .route("/refresh", post(refresh_handler))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            mcp_auth_middleware,
        ));

    let assets_dir = public_dir.join("assets");

    Router::new()
        .route("/health", get(health_handler))
        .route("/api/auth/login", post(auth_login_handler))
        .merge(mcp_routes)
        .nest("/api", admin_routes)
        .nest_service("/assets", ServeDir::new(assets_dir))
        .fallback(get(serve_ui))
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers([
                    header::CONTENT_TYPE,
                    header::AUTHORIZATION,
                    header::HeaderName::from_static("x-mcp-token"),
                ]),
        )
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
