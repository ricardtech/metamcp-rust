use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};

use crate::models::McpServerConfig;

pub struct DbService {
    conn: Mutex<Connection>,
}

impl DbService {
    pub fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path)?;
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
        )?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn seed_from_env_if_empty(&self) {
        let count: i64 = self
            .conn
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
                    let _ = self.upsert_server(&srv);
                }
            }
        }
    }

    pub fn list_servers(&self) -> Vec<McpServerConfig> {
        let Ok(conn) = self.conn.lock() else {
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

    pub fn upsert_server(&self, srv: &McpServerConfig) -> rusqlite::Result<()> {
        let conn = self.conn.lock().expect("db mutex");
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

    pub fn set_enabled(&self, id: &str, enabled: bool) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        conn.execute(
            "UPDATE mcp_servers SET enabled = ?1 WHERE id = ?2",
            params![if enabled { 1 } else { 0 }, id],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    pub fn delete_server(&self, id: &str) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        conn.execute("DELETE FROM mcp_servers WHERE id = ?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }
}
