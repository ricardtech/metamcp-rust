use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

use crate::db::DbService;
use crate::gateway::McpGateway;
use crate::models::{JsonRpcRequest, McpServerConfig};

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DbService>,
    pub gateway: Arc<McpGateway>,
    pub auth_token: Option<String>,
    pub public_dir: std::path::PathBuf,
    pub started_at: Instant,
}

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    ab.ct_eq(bb).into()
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

        if !env_ok && !db_ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "Token MCP inválido ou ausente" })),
            )
                .into_response());
        }
    }
    Ok(next.run(req).await)
}

async fn mcp_post_handler(
    State(state): State<AppState>,
    Json(req): Json<JsonRpcRequest>,
) -> impl IntoResponse {
    Json(state.gateway.handle_rpc(req).await)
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
    let tools_count = state.gateway.list_cached_tools().len();
    Json(serde_json::json!({
        "status": "ok",
        "runtime": "Rust (Axum)",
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
    Json(state.gateway.list_cached_tools())
}

async fn refresh_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.gateway.refresh_all().await;
    Json(serde_json::json!({
        "success": true,
        "toolsTotal": state.gateway.list_cached_tools().len()
    }))
}

async fn serve_ui(State(state): State<AppState>) -> Response {
    let index = state.public_dir.join("index.html");
    match tokio::fs::read_to_string(index).await {
        Ok(html) => Html(html).into_response(),
        Err(_) => Html("<h1>MetaMCP Rust Gateway</h1><p>Endpoint MCP em <code>POST /mcp</code></p>").into_response(),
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
            post(mcp_post_handler)
                .get(mcp_get_handler)
                .delete(mcp_delete_handler),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            mcp_auth_middleware,
        ));

    let admin_routes = Router::new()
        .route("/servers", get(servers_list_handler).post(servers_upsert_handler))
        .route("/servers/{id}/toggle", post(servers_toggle_handler))
        .route("/servers/{id}", delete(servers_delete_handler))
        .route("/tools", get(tools_list_handler))
        .route("/refresh", post(refresh_handler))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            mcp_auth_middleware,
        ));

    let assets_dir = public_dir.join("assets");

    Router::new()
        .route("/health", get(health_handler))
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
