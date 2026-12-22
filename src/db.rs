use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard};
use tokio_postgres::{Client as PgClient, NoTls};

use crate::models::McpServerConfig;

pub enum DbBackend {
    Postgres(AsyncMutex<PgClient>, String),
    Sqlite(Mutex<Connection>),
}

pub struct DbService {
    backend: DbBackend,
}

async fn connect_pg(pg_url: &str) -> Result<PgClient, String> {
    let (client, connection) = tokio_postgres::connect(pg_url, NoTls)
        .await
        .map_err(|e| format!("Falha ao conectar no PostgreSQL: {e}"))?;
    tokio::spawn(async move {
        if let Err(err) = connection.await {
            tracing::error!("Conexão PostgreSQL encerrada: {err}");
        }
    });
    Ok(client)
}

impl DbService {
    pub async fn connect(sqlite_path: &Path) -> Result<Self, String> {
        if let Some(pg_url) = resolve_database_url() {
            tracing::info!("Conectando ao PostgreSQL existente do MetaMCP (modo zero-downtime)...");
            let client = connect_pg(&pg_url).await?;
            return Ok(Self {
                backend: DbBackend::Postgres(AsyncMutex::new(client), pg_url),
            });
        }

        if let Some(parent) = sqlite_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(sqlite_path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS mcp_servers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                namespace TEXT NOT NULL,
                url TEXT NOT NULL,
                transport TEXT NOT NULL DEFAULT 'streamable_http',
                auth_header TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                timeout_ms INTEGER NOT NULL DEFAULT 15000
            );
            ",
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            backend: DbBackend::Sqlite(Mutex::new(conn)),
        })
    }

    #[allow(dead_code)]
    pub fn open_sqlite_only(sqlite_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = sqlite_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(sqlite_path)?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS mcp_servers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                namespace TEXT NOT NULL,
                url TEXT NOT NULL,
                transport TEXT NOT NULL DEFAULT 'streamable_http',
                auth_header TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                timeout_ms INTEGER NOT NULL DEFAULT 15000
            );
            ",
        )?;
        Ok(Self {
            backend: DbBackend::Sqlite(Mutex::new(conn)),
        })
    }

    pub fn is_postgres(&self) -> bool {
        matches!(self.backend, DbBackend::Postgres(_, _))
    }

    pub fn seed_from_env_if_empty(&self) {
        let DbBackend::Sqlite(ref mutex) = self.backend else {
            return;
        };
        let count: i64 = mutex
            .lock()
            .ok()
            .and_then(|c| {
                c.query_row("SELECT COUNT(*) FROM mcp_servers", [], |r| r.get(0))
                    .ok()
            })
            .unwrap_or(0);

        if count > 0 {
            return;
        }

        if let Ok(raw) = std::env::var("MCP_SERVERS_JSON") {
            if let Ok(list) = serde_json::from_str::<Vec<McpServerConfig>>(&raw) {
                for srv in list {
                    let _ = self.upsert_sqlite_server(&srv);
                }
            }
        }
    }

    async fn pg_guard(&self) -> Option<AsyncMutexGuard<'_, PgClient>> {
        let DbBackend::Postgres(ref mutex, ref pg_url) = self.backend else {
            return None;
        };
        let mut guard = mutex.lock().await;
        if guard.is_closed() {
            if let Ok(new_client) = connect_pg(pg_url).await {
                *guard = new_client;
            }
        }
        Some(guard)
    }

    pub async fn list_servers(&self) -> Vec<McpServerConfig> {
        if let Some(client) = self.pg_guard().await {
            return list_postgres_servers(&client).await.unwrap_or_else(|e| {
                tracing::error!("Erro ao listar mcp_servers do PostgreSQL: {e}");
                Vec::new()
            });
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            return list_sqlite_servers(mutex);
        }
        Vec::new()
    }

    pub async fn list_active_api_keys(&self) -> Vec<String> {
        let Some(client) = self.pg_guard().await else {
            return Vec::new();
        };
        let Ok(rows) = client
            .query("SELECT key FROM api_keys WHERE is_active = true", &[])
            .await
        else {
            return Vec::new();
        };
        rows.into_iter()
            .filter_map(|r| r.try_get::<_, String>(0).ok())
            .collect()
    }

    pub async fn find_user_credential(
        &self,
        email: &str,
    ) -> Option<(String, String, String, String)> {
        let client = self.pg_guard().await?;
        let row = client
            .query_opt(
                "SELECT u.id, u.name, u.email, a.password
                 FROM users u
                 JOIN accounts a ON a.user_id = u.id
                 WHERE LOWER(u.email) = LOWER($1) AND a.provider_id = 'credential' AND a.password IS NOT NULL
                 LIMIT 1",
                &[&email.trim()],
            )
            .await
            .ok()??;
        Some((
            row.try_get(0).ok()?,
            row.try_get(1).ok()?,
            row.try_get(2).ok()?,
            row.try_get(3).ok()?,
        ))
    }

    pub async fn upsert_server(&self, srv: &McpServerConfig) -> Result<(), String> {
        if let Some(client) = self.pg_guard().await {
            client
                .execute(
                    "INSERT INTO mcp_servers (name, type, url, bearer_token)
                     VALUES ($1, 'STREAMABLE_HTTP'::mcp_server_type, $2, $3)
                     ON CONFLICT (name, user_id) DO UPDATE SET url = EXCLUDED.url, bearer_token = EXCLUDED.bearer_token",
                    &[&srv.name, &srv.url, &srv.auth_header],
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        self.upsert_sqlite_server(srv).map_err(|e| e.to_string())
    }

    fn upsert_sqlite_server(&self, srv: &McpServerConfig) -> rusqlite::Result<()> {
        let DbBackend::Sqlite(ref mutex) = self.backend else {
            return Ok(());
        };
        let conn = mutex.lock().expect("db mutex");
        conn.execute(
            "INSERT OR REPLACE INTO mcp_servers (id, name, namespace, url, transport, auth_header, enabled, timeout_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                srv.id,
                srv.name,
                srv.namespace,
                srv.url,
                srv.transport,
                srv.auth_header,
                if srv.enabled { 1 } else { 0 },
                srv.timeout_ms as i64
            ],
        )?;
        Ok(())
    }

    pub async fn set_enabled(&self, id: &str, enabled: bool) -> bool {
        if let Some(client) = self.pg_guard().await {
            let status = if enabled { "ACTIVE" } else { "INACTIVE" };
            return client
                .execute(
                    "UPDATE namespace_server_mappings SET status = $1::mcp_server_status WHERE mcp_server_uuid::text = $2",
                    &[&status, &id],
                )
                .await
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return false;
            };
            return conn
                .execute(
                    "UPDATE mcp_servers SET enabled = ?1 WHERE id = ?2",
                    params![if enabled { 1 } else { 0 }, id],
                )
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        false
    }

    pub async fn delete_server(&self, id: &str) -> bool {
        if let Some(client) = self.pg_guard().await {
            return client
                .execute("DELETE FROM mcp_servers WHERE uuid::text = $1", &[&id])
                .await
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return false;
            };
            return conn
                .execute("DELETE FROM mcp_servers WHERE id = ?1", params![id])
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        false
    }
}

fn resolve_database_url() -> Option<String> {
    if let Ok(url) = std::env::var("DATABASE_URL") {
        let trimmed = url.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    let host = std::env::var("POSTGRES_HOST").ok()?;
    let user = std::env::var("POSTGRES_USER").ok()?;
    let pass = std::env::var("POSTGRES_PASSWORD").ok()?;
    let port = std::env::var("POSTGRES_PORT").unwrap_or_else(|_| "5432".to_string());
    let db = std::env::var("POSTGRES_DB").unwrap_or_else(|_| "metamcp".to_string());
    if host.trim().is_empty() || user.trim().is_empty() {
        return None;
    }
    Some(format!("postgresql://{user}:{pass}@{host}:{port}/{db}"))
}

async fn list_postgres_servers(client: &PgClient) -> Result<Vec<McpServerConfig>, tokio_postgres::Error> {
    let query = "
        SELECT
            s.uuid::text AS id,
            s.name AS name,
            s.type::text AS transport,
            COALESCE(s.url, '') AS url,
            s.bearer_token AS bearer_token,
            COALESCE(BOOL_OR(m.status::text = 'ACTIVE'), true) AS enabled
        FROM mcp_servers s
        LEFT JOIN namespace_server_mappings m ON m.mcp_server_uuid = s.uuid
        WHERE s.url IS NOT NULL AND s.url <> '' AND s.type::text <> 'STDIO'
        GROUP BY s.uuid, s.name, s.type, s.url, s.bearer_token
        ORDER BY s.name ASC
    ";

    let rows = client.query(query, &[]).await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let id: String = r.try_get("id").ok()?;
            let name: String = r.try_get("name").ok()?;
            let transport_raw: String = r.try_get("transport").ok()?;
            let url: String = r.try_get("url").ok()?;
            let bearer: Option<String> = r.try_get("bearer_token").ok().flatten();
            let enabled: bool = r.try_get("enabled").unwrap_or(true);

            let auth_header = bearer
                .map(|b| b.trim().to_string())
                .filter(|b| !b.is_empty())
                .map(|b| {
                    if b.to_lowercase().starts_with("bearer ") {
                        b
                    } else {
                        format!("Bearer {b}")
                    }
                });

            Some(McpServerConfig {
                id,
                namespace: name.clone(),
                name,
                url,
                transport: transport_raw.to_lowercase(),
                auth_header,
                enabled,
                timeout_ms: 15_000,
            })
        })
        .collect())
}

fn list_sqlite_servers(mutex: &Mutex<Connection>) -> Vec<McpServerConfig> {
    let Ok(conn) = mutex.lock() else {
        return Vec::new();
    };
    let mut stmt = match conn.prepare(
        "SELECT id, name, namespace, url, transport, auth_header, enabled, timeout_ms
         FROM mcp_servers ORDER BY namespace ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = match stmt.query_map([], |r| {
        Ok(McpServerConfig {
            id: r.get(0)?,
            name: r.get(1)?,
            namespace: r.get(2)?,
            url: r.get(3)?,
            transport: r.get(4)?,
            auth_header: r.get(5)?,
            enabled: r.get::<_, i64>(6)? != 0,
            timeout_ms: r.get::<_, i64>(7)? as u64,
        })
    }) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };

    rows.filter_map(Result::ok).collect()
}
