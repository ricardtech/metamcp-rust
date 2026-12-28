use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard};
use tokio_postgres::{Client as PgClient, NoTls};

use crate::models::{
    ApiKeyInfo, McpServerConfig, NamespaceServerItem, NamespaceSummary, UpdateServerRequest,
};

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

fn init_sqlite_schema(conn: &Connection) -> rusqlite::Result<()> {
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
            headers TEXT NOT NULL DEFAULT '{}',
            enabled INTEGER NOT NULL DEFAULT 1,
            timeout_ms INTEGER NOT NULL DEFAULT 15000
        );

        CREATE TABLE IF NOT EXISTS namespaces (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            description TEXT
        );

        CREATE TABLE IF NOT EXISTS namespace_servers (
            namespace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'ACTIVE',
            PRIMARY KEY (namespace_id, server_id)
        );

        CREATE TABLE IF NOT EXISTS api_keys (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            key TEXT NOT NULL UNIQUE,
            is_active INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS disabled_tools (
            tool_name TEXT PRIMARY KEY
        );
        ",
    )?;
    // Migração segura para bancos SQLite criados antes da v1.2.0
    let _ = conn.execute(
        "ALTER TABLE mcp_servers ADD COLUMN headers TEXT NOT NULL DEFAULT '{}'",
        [],
    );
    Ok(())
}

impl DbService {
    pub async fn connect(sqlite_path: &Path) -> Result<Self, String> {
        if let Some(pg_url) = resolve_database_url() {
            tracing::info!("Conectando ao PostgreSQL existente do MetaMCP (modo zero-downtime)...");
            let client = connect_pg(&pg_url).await?;
            let _ = client
                .batch_execute(
                    "CREATE TABLE IF NOT EXISTS metamcp_disabled_tools (
                        tool_name TEXT PRIMARY KEY
                    );",
                )
                .await;
            return Ok(Self {
                backend: DbBackend::Postgres(AsyncMutex::new(client), pg_url),
            });
        }

        if let Some(parent) = sqlite_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(sqlite_path).map_err(|e| e.to_string())?;
        init_sqlite_schema(&conn).map_err(|e| e.to_string())?;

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
        init_sqlite_schema(&conn)?;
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
        if let Some(client) = self.pg_guard().await {
            let Ok(rows) = client
                .query("SELECT key FROM api_keys WHERE is_active = true", &[])
                .await
            else {
                return Vec::new();
            };
            return rows
                .into_iter()
                .filter_map(|r| r.try_get::<_, String>(0).ok())
                .collect();
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return Vec::new();
            };
            let Ok(mut stmt) = conn.prepare("SELECT key FROM api_keys WHERE is_active = 1") else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
                return Vec::new();
            };
            return rows.filter_map(Result::ok).collect();
        }
        Vec::new()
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
            let headers_json = serde_json::to_string(&srv.headers).unwrap_or_else(|_| "{}".to_string());
            let transport_pg = to_pg_transport(&srv.transport);
            client
                .execute(
                    "INSERT INTO mcp_servers (name, type, url, bearer_token, headers, user_id)
                     VALUES ($1, $2::text::mcp_server_type, $3, $4, $5::text::jsonb, (SELECT id FROM users LIMIT 1))
                     ON CONFLICT (name, user_id) DO UPDATE
                     SET url = EXCLUDED.url,
                         type = EXCLUDED.type,
                         bearer_token = COALESCE(EXCLUDED.bearer_token, mcp_servers.bearer_token),
                         headers = CASE WHEN EXCLUDED.headers <> '{}'::jsonb THEN EXCLUDED.headers ELSE mcp_servers.headers END",
                    &[&srv.name, &transport_pg, &srv.url, &srv.auth_header, &headers_json],
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        self.upsert_sqlite_server(srv).map_err(|e| e.to_string())
    }

    pub async fn update_server(&self, id: &str, req: &UpdateServerRequest) -> Result<bool, String> {
        if let Some(client) = self.pg_guard().await {
            let transport_pg = to_pg_transport(req.transport.as_deref().unwrap_or("streamable_http"));
            let clear_auth = req.clear_auth.unwrap_or(false);
            let clear_headers = req.clear_headers.unwrap_or(false);
            let new_auth = req
                .auth_header
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let new_headers_json = req
                .headers
                .as_ref()
                .filter(|h| !h.is_empty())
                .map(|h| serde_json::to_string(h).unwrap_or_else(|_| "{}".to_string()));

            let updated = client
                .execute(
                    "UPDATE mcp_servers
                     SET name = $1,
                         url = $2,
                         type = $3::text::mcp_server_type,
                         bearer_token = CASE
                             WHEN $4 THEN NULL
                             WHEN $5::text IS NOT NULL THEN $5::text
                             ELSE bearer_token
                         END,
                         headers = CASE
                             WHEN $6 THEN '{}'::jsonb
                             WHEN $7::text IS NOT NULL THEN $7::text::jsonb
                             ELSE headers
                         END
                     WHERE uuid::text = $8",
                    &[
                        &req.name.trim(),
                        &req.url.trim(),
                        &transport_pg,
                        &clear_auth,
                        &new_auth,
                        &clear_headers,
                        &new_headers_json,
                        &id,
                    ],
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(updated > 0);
        }

        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let conn = mutex.lock().map_err(|_| "db mutex".to_string())?;
            let existing: Option<(Option<String>, String)> = conn
                .query_row(
                    "SELECT auth_header, headers FROM mcp_servers WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            let Some((old_auth, old_headers)) = existing else {
                return Ok(false);
            };
            let next_auth = if req.clear_auth.unwrap_or(false) {
                None
            } else if let Some(a) = req.auth_header.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(a.to_string())
            } else {
                old_auth
            };
            let next_headers = if req.clear_headers.unwrap_or(false) {
                "{}".to_string()
            } else if let Some(h) = req.headers.as_ref().filter(|m| !m.is_empty()) {
                serde_json::to_string(h).unwrap_or_else(|_| "{}".to_string())
            } else {
                old_headers
            };
            let next_ns = req
                .namespace
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(req.name.trim());
            let next_transport = req.transport.as_deref().unwrap_or("streamable_http");
            let next_timeout = req.timeout_ms.unwrap_or(15_000) as i64;
            let n = conn
                .execute(
                    "UPDATE mcp_servers
                     SET name = ?1, namespace = ?2, url = ?3, transport = ?4, auth_header = ?5, headers = ?6, timeout_ms = ?7
                     WHERE id = ?8",
                    params![
                        req.name.trim(),
                        next_ns,
                        req.url.trim(),
                        next_transport,
                        next_auth,
                        next_headers,
                        next_timeout,
                        id
                    ],
                )
                .map_err(|e| e.to_string())?;
            return Ok(n > 0);
        }
        Ok(false)
    }

    fn upsert_sqlite_server(&self, srv: &McpServerConfig) -> rusqlite::Result<()> {
        let DbBackend::Sqlite(ref mutex) = self.backend else {
            return Ok(());
        };
        let conn = mutex.lock().expect("db mutex");
        let headers_json = serde_json::to_string(&srv.headers).unwrap_or_else(|_| "{}".to_string());
        conn.execute(
            "INSERT OR REPLACE INTO mcp_servers (id, name, namespace, url, transport, auth_header, headers, enabled, timeout_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                srv.id,
                srv.name,
                srv.namespace,
                srv.url,
                srv.transport,
                srv.auth_header,
                headers_json,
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

    pub async fn list_disabled_tools(&self) -> HashSet<String> {
        if let Some(client) = self.pg_guard().await {
            let Ok(rows) = client
                .query("SELECT tool_name FROM metamcp_disabled_tools", &[])
                .await
            else {
                return HashSet::new();
            };
            return rows
                .into_iter()
                .filter_map(|r| r.try_get::<_, String>(0).ok())
                .collect();
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return HashSet::new();
            };
            let Ok(mut stmt) = conn.prepare("SELECT tool_name FROM disabled_tools") else {
                return HashSet::new();
            };
            let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
                return HashSet::new();
            };
            return rows.filter_map(Result::ok).collect();
        }
        HashSet::new()
    }

    pub async fn set_tool_enabled(&self, tool_name: &str, enabled: bool) -> Result<(), String> {
        if let Some(client) = self.pg_guard().await {
            if enabled {
                client
                    .execute(
                        "DELETE FROM metamcp_disabled_tools WHERE tool_name = $1",
                        &[&tool_name],
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                client
                    .execute(
                        "INSERT INTO metamcp_disabled_tools (tool_name) VALUES ($1) ON CONFLICT DO NOTHING",
                        &[&tool_name],
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let conn = mutex.lock().map_err(|_| "db mutex".to_string())?;
            if enabled {
                conn.execute(
                    "DELETE FROM disabled_tools WHERE tool_name = ?1",
                    params![tool_name],
                )
                .map_err(|e| e.to_string())?;
            } else {
                conn.execute(
                    "INSERT OR IGNORE INTO disabled_tools (tool_name) VALUES (?1)",
                    params![tool_name],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub async fn list_namespaces(&self) -> Vec<NamespaceSummary> {
        if let Some(client) = self.pg_guard().await {
            let Ok(ns_rows) = client
                .query(
                    "SELECT uuid::text, name, description FROM namespaces ORDER BY name ASC",
                    &[],
                )
                .await
            else {
                return Vec::new();
            };
            let map_rows = client
                .query(
                    "SELECT m.namespace_uuid::text, m.mcp_server_uuid::text, s.name, m.status::text
                     FROM namespace_server_mappings m
                     JOIN mcp_servers s ON s.uuid = m.mcp_server_uuid
                     ORDER BY s.name ASC",
                    &[],
                )
                .await
                .unwrap_or_default();

            let mut map_by_ns: HashMap<String, Vec<NamespaceServerItem>> = HashMap::new();
            for r in map_rows {
                if let (Ok(ns_id), Ok(srv_id), Ok(srv_name), Ok(status)) =
                    (r.try_get(0), r.try_get(1), r.try_get(2), r.try_get(3))
                {
                    map_by_ns.entry(ns_id).or_default().push(NamespaceServerItem {
                        server_id: srv_id,
                        server_name: srv_name,
                        status,
                    });
                }
            }

            return ns_rows
                .into_iter()
                .filter_map(|r| {
                    let id: String = r.try_get(0).ok()?;
                    let name: String = r.try_get(1).ok()?;
                    let description: Option<String> = r.try_get(2).ok().flatten();
                    let servers = map_by_ns.remove(&id).unwrap_or_default();
                    Some(NamespaceSummary {
                        id,
                        name,
                        description,
                        servers,
                    })
                })
                .collect();
        }

        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return Vec::new();
            };
            let Ok(mut stmt) = conn.prepare("SELECT id, name, description FROM namespaces ORDER BY name ASC") else {
                return Vec::new();
            };
            let ns_list: Vec<(String, String, Option<String>)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .ok()
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default();

            let mut out = Vec::new();
            for (id, name, description) in ns_list {
                let mut srv_stmt = conn
                    .prepare(
                        "SELECT ns.server_id, COALESCE(s.name, ns.server_id), ns.status
                         FROM namespace_servers ns
                         LEFT JOIN mcp_servers s ON s.id = ns.server_id
                         WHERE ns.namespace_id = ?1",
                    )
                    .ok();
                let servers = srv_stmt
                    .as_mut()
                    .and_then(|st| {
                        st.query_map(params![&id], |r| {
                            Ok(NamespaceServerItem {
                                server_id: r.get(0)?,
                                server_name: r.get(1)?,
                                status: r.get(2)?,
                            })
                        })
                        .ok()
                    })
                    .map(|rows| rows.filter_map(Result::ok).collect())
                    .unwrap_or_default();
                out.push(NamespaceSummary {
                    id,
                    name,
                    description,
                    servers,
                });
            }
            return out;
        }
        Vec::new()
    }

    pub async fn create_namespace(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<(), String> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err("Nome do namespace é obrigatório.".to_string());
        }
        if let Some(client) = self.pg_guard().await {
            client
                .execute(
                    "INSERT INTO namespaces (name, description, user_id)
                     VALUES ($1, $2, (SELECT id FROM users LIMIT 1))
                     ON CONFLICT (name, user_id) DO UPDATE SET description = EXCLUDED.description",
                    &[&clean_name, &description],
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let conn = mutex.lock().map_err(|_| "db mutex".to_string())?;
            let id = format!("ns-{}", clean_name.to_lowercase());
            conn.execute(
                "INSERT OR REPLACE INTO namespaces (id, name, description) VALUES (?1, ?2, ?3)",
                params![id, clean_name, description],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub async fn delete_namespace(&self, id: &str) -> bool {
        if let Some(client) = self.pg_guard().await {
            return client
                .execute("DELETE FROM namespaces WHERE uuid::text = $1", &[&id])
                .await
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return false;
            };
            return conn
                .execute("DELETE FROM namespaces WHERE id = ?1", params![id])
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        false
    }

    pub async fn set_namespace_server_status(
        &self,
        namespace_id: &str,
        server_id: &str,
        active: bool,
    ) -> Result<(), String> {
        let status = if active { "ACTIVE" } else { "INACTIVE" };
        if let Some(client) = self.pg_guard().await {
            client
                .execute(
                    "INSERT INTO namespace_server_mappings (namespace_uuid, mcp_server_uuid, status)
                     VALUES ($1::uuid, $2::uuid, $3::mcp_server_status)
                     ON CONFLICT (namespace_uuid, mcp_server_uuid)
                     DO UPDATE SET status = EXCLUDED.status",
                    &[&namespace_id, &server_id, &status],
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let conn = mutex.lock().map_err(|_| "db mutex".to_string())?;
            conn.execute(
                "INSERT OR REPLACE INTO namespace_servers (namespace_id, server_id, status) VALUES (?1, ?2, ?3)",
                params![namespace_id, server_id, status],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub async fn resolve_endpoint_server_ids(&self, endpoint_or_ns: &str) -> Option<HashSet<String>> {
        if let Some(client) = self.pg_guard().await {
            let rows = client
                .query(
                    "SELECT m.mcp_server_uuid::text
                     FROM namespace_server_mappings m
                     JOIN namespaces n ON n.uuid = m.namespace_uuid
                     LEFT JOIN endpoints e ON e.namespace_uuid = n.uuid
                     WHERE (LOWER(n.name) = LOWER($1) OR LOWER(e.name) = LOWER($1))
                       AND m.status = 'ACTIVE'",
                    &[&endpoint_or_ns],
                )
                .await
                .ok()?;
            if rows.is_empty() {
                return None;
            }
            return Some(
                rows.into_iter()
                    .filter_map(|r| r.try_get::<_, String>(0).ok())
                    .collect(),
            );
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let conn = mutex.lock().ok()?;
            let mut stmt = conn
                .prepare(
                    "SELECT ns.server_id
                     FROM namespace_servers ns
                     JOIN namespaces n ON n.id = ns.namespace_id
                     WHERE LOWER(n.name) = LOWER(?1) AND ns.status = 'ACTIVE'",
                )
                .ok()?;
            let ids: HashSet<String> = stmt
                .query_map(params![endpoint_or_ns], |r| r.get::<_, String>(0))
                .ok()?
                .filter_map(Result::ok)
                .collect();
            if ids.is_empty() {
                return None;
            }
            return Some(ids);
        }
        None
    }

    pub async fn list_api_keys(&self) -> Vec<ApiKeyInfo> {
        if let Some(client) = self.pg_guard().await {
            let Ok(rows) = client
                .query(
                    "SELECT uuid::text, name, key, is_active, created_at::text
                     FROM api_keys ORDER BY created_at DESC",
                    &[],
                )
                .await
            else {
                return Vec::new();
            };
            return rows
                .into_iter()
                .filter_map(|r| {
                    let id: String = r.try_get(0).ok()?;
                    let name: String = r.try_get(1).ok()?;
                    let key: String = r.try_get(2).ok()?;
                    let is_active: bool = r.try_get(3).unwrap_or(true);
                    let created_at: String = r.try_get(4).unwrap_or_default();
                    Some(ApiKeyInfo {
                        id,
                        name,
                        key_prefix: mask_key(&key),
                        is_active,
                        created_at,
                    })
                })
                .collect();
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return Vec::new();
            };
            let Ok(mut stmt) = conn.prepare(
                "SELECT id, name, key, is_active, created_at FROM api_keys ORDER BY created_at DESC",
            ) else {
                return Vec::new();
            };
            let Ok(rows) = stmt.query_map([], |r| {
                let key: String = r.get(2)?;
                Ok(ApiKeyInfo {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    key_prefix: mask_key(&key),
                    is_active: r.get::<_, i64>(3)? != 0,
                    created_at: r.get(4)?,
                })
            }) else {
                return Vec::new();
            };
            return rows.filter_map(Result::ok).collect();
        }
        Vec::new()
    }

    pub async fn create_api_key(&self, name: &str, raw_key: &str) -> Result<(), String> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err("Nome da API Key é obrigatório.".to_string());
        }
        if let Some(client) = self.pg_guard().await {
            client
                .execute(
                    "INSERT INTO api_keys (name, key, user_id, is_active)
                     VALUES ($1, $2, (SELECT id FROM users LIMIT 1), true)",
                    &[&clean_name, &raw_key],
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let conn = mutex.lock().map_err(|_| "db mutex".to_string())?;
            let now = chrono_like_now();
            conn.execute(
                "INSERT INTO api_keys (id, name, key, is_active, created_at) VALUES (?1, ?2, ?3, 1, ?4)",
                params![format!("key-{}", now), clean_name, raw_key, now],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub async fn delete_api_key(&self, id: &str) -> bool {
        if let Some(client) = self.pg_guard().await {
            return client
                .execute("DELETE FROM api_keys WHERE uuid::text = $1", &[&id])
                .await
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        if let DbBackend::Sqlite(ref mutex) = self.backend {
            let Ok(conn) = mutex.lock() else {
                return false;
            };
            return conn
                .execute("DELETE FROM api_keys WHERE id = ?1", params![id])
                .map(|n| n > 0)
                .unwrap_or(false);
        }
        false
    }
}

fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 10 {
        return "••••••••".to_string();
    }
    let start: String = chars.iter().take(6).collect();
    let end: String = chars.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{start}••••{end}")
}

fn chrono_like_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}")
}

fn to_pg_transport(raw: &str) -> &'static str {
    match raw.trim().to_uppercase().as_str() {
        "SSE" => "SSE",
        "STDIO" => "STDIO",
        _ => "STREAMABLE_HTTP",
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

async fn list_postgres_servers(
    client: &PgClient,
) -> Result<Vec<McpServerConfig>, tokio_postgres::Error> {
    let query = "
        SELECT
            s.uuid::text AS id,
            s.name AS name,
            s.type::text AS transport,
            COALESCE(s.url, '') AS url,
            s.bearer_token AS bearer_token,
            COALESCE(s.headers::text, '{}') AS headers_json,
            o.tokens::text AS oauth_tokens_json,
            COALESCE(BOOL_OR(m.status::text = 'ACTIVE'), true) AS enabled
        FROM mcp_servers s
        LEFT JOIN namespace_server_mappings m ON m.mcp_server_uuid = s.uuid
        LEFT JOIN oauth_sessions o ON o.mcp_server_uuid = s.uuid
        WHERE s.url IS NOT NULL AND s.url <> '' AND s.type::text <> 'STDIO'
        GROUP BY s.uuid, s.name, s.type, s.url, s.bearer_token, s.headers, o.tokens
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
            let headers_json: String = r.try_get("headers_json").unwrap_or_else(|_| "{}".to_string());
            let oauth_tokens_json: Option<String> = r.try_get("oauth_tokens_json").ok().flatten();
            let enabled: bool = r.try_get("enabled").unwrap_or(true);

            let parsed_headers: HashMap<String, String> =
                serde_json::from_str::<HashMap<String, String>>(&headers_json)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
                    .collect();

            let has_oauth = oauth_tokens_json.is_some();
            let oauth_access = oauth_tokens_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                .and_then(|val| {
                    val.get("access_token")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string)
                })
                .filter(|t| !t.trim().is_empty());

            let auth_header = bearer
                .map(|b| b.trim().to_string())
                .filter(|b| !b.is_empty())
                .or(oauth_access)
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
                headers: parsed_headers,
                has_oauth,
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
        "SELECT id, name, namespace, url, transport, auth_header, headers, enabled, timeout_ms
         FROM mcp_servers ORDER BY namespace ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = match stmt.query_map([], |r| {
        let headers_raw: String = r.get(6)?;
        let headers: HashMap<String, String> =
            serde_json::from_str(&headers_raw).unwrap_or_default();
        Ok(McpServerConfig {
            id: r.get(0)?,
            name: r.get(1)?,
            namespace: r.get(2)?,
            url: r.get(3)?,
            transport: r.get(4)?,
            auth_header: r.get(5)?,
            headers,
            has_oauth: false,
            enabled: r.get::<_, i64>(7)? != 0,
            timeout_ms: r.get::<_, i64>(8)? as u64,
        })
    }) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };

    rows.filter_map(Result::ok).collect()
}
