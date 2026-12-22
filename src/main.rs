mod db;
mod gateway;
mod models;
mod routes;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing_subscriber::EnvFilter;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use crate::db::DbService;
use crate::gateway::McpGateway;
use crate::routes::{build_router, AppState};

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(12008);
    let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let data_dir = PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| "./data".to_string()));
    let public_dir =
        PathBuf::from(std::env::var("PUBLIC_DIR").unwrap_or_else(|_| "./public".to_string()));
    let auth_token = std::env::var("MCP_AUTH_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let db = Arc::new(
        DbService::connect(&data_dir.join("metamcp.sqlite"))
            .await
            .expect("Falha ao inicializar banco de dados"),
    );
    db.seed_from_env_if_empty();

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .pool_max_idle_per_host(2)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()
        .expect("Falha ao criar Reqwest client");

    let gateway = Arc::new(McpGateway::new(Arc::clone(&db), http));

    let gw_bg = Arc::clone(&gateway);
    tokio::spawn(async move {
        // Sincroniza na inicialização e depois a cada 30 min; expira schemas ociosos (>15 min) a cada 5 min
        let mut refresh_ticker = tokio::time::interval(Duration::from_secs(1800));
        let mut evict_ticker = tokio::time::interval(Duration::from_secs(300));
        evict_ticker.tick().await;
        loop {
            tokio::select! {
                _ = refresh_ticker.tick() => {
                    gw_bg.refresh_all().await;
                }
                _ = evict_ticker.tick() => {
                    gw_bg.evict_idle_schemas(Duration::from_secs(900));
                }
            }
        }
    });

    let auth_secret = std::env::var("BETTER_AUTH_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "metamcp-rust-default-session-key".to_string());

    let state = AppState {
        db,
        gateway,
        auth_token,
        auth_secret,
        public_dir: public_dir.clone(),
        started_at: Instant::now(),
    };

    let app = build_router(state, &public_dir);
    let addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("Falha ao abrir porta TCP");

    tracing::info!("MetaMCP Rust Gateway rodando em http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("Erro fatal no servidor HTTP");
}
