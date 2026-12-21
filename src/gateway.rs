use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::task::JoinSet;

use crate::db::DbService;
use crate::models::{
    CachedTool, JsonRpcRequest, JsonRpcResponse, McpServerConfig, ServerHealthStatus,
};

const MAX_CIRCUIT_FAILURES: u32 = 3;

#[derive(Default)]
struct RegistryState {
    tools: Vec<CachedTool>,
    tool_index: HashMap<String, (String, String)>, // namespaced_name -> (server_id, original_name)
    servers_by_id: HashMap<String, McpServerConfig>,
    health: HashMap<String, ServerHealthStatus>,
    api_keys: Vec<String>,
}

pub struct McpGateway {
    db: Arc<DbService>,
    http: reqwest::Client,
    state: RwLock<RegistryState>,
}

impl McpGateway {
    pub fn new(db: Arc<DbService>, http: reqwest::Client) -> Self {
        Self {
            db,
            http,
            state: RwLock::new(RegistryState::default()),
        }
    }

    pub async fn refresh_all(&self) {
        let (servers, api_keys) = tokio::join!(self.db.list_servers(), self.db.list_active_api_keys());
        let mut join_set = JoinSet::new();

        for srv in servers.iter().filter(|s| s.enabled).cloned() {
            let client = self.http.clone();
            join_set.spawn(async move {
                let res = fetch_upstream_tools(&client, &srv).await;
                (srv, res)
            });
        }

        let mut next_tools = Vec::new();
        let mut next_index = HashMap::new();
        let mut next_servers = HashMap::new();
        let mut next_health = HashMap::new();

        for srv in &servers {
            next_servers.insert(srv.id.clone(), srv.clone());
            if !srv.enabled {
                next_health.insert(
                    srv.id.clone(),
                    ServerHealthStatus {
                        id: srv.id.clone(),
                        name: srv.name.clone(),
                        namespace: srv.namespace.clone(),
                        url: srv.url.clone(),
                        transport: srv.transport.clone(),
                        enabled: false,
                        timeout_ms: srv.timeout_ms,
                        healthy: false,
                        consecutive_failures: 0,
                        tools_count: 0,
                        last_error: Some("Desativado".to_string()),
                    },
                );
            }
        }

        while let Some(joined) = join_set.join_next().await {
            if let Ok((srv, outcome)) = joined {
                match outcome {
                    Ok(upstream_tools) => {
                        let count = upstream_tools.len();
                        for t in upstream_tools {
                            let namespaced = format!("{}__{}", srv.namespace, t.name);
                            next_index.insert(
                                namespaced.clone(),
                                (srv.id.clone(), t.name.clone()),
                            );
                            next_tools.push(CachedTool {
                                server_id: srv.id.clone(),
                                namespace: srv.namespace.clone(),
                                original_name: t.name,
                                name: namespaced,
                                description: t.description,
                                input_schema: t.input_schema,
                            });
                        }
                        next_health.insert(
                            srv.id.clone(),
                            ServerHealthStatus {
                                id: srv.id,
                                name: srv.name,
                                namespace: srv.namespace,
                                url: srv.url,
                                transport: srv.transport,
                                enabled: true,
                                timeout_ms: srv.timeout_ms,
                                healthy: true,
                                consecutive_failures: 0,
                                tools_count: count,
                                last_error: None,
                            },
                        );
                    }
                    Err(err) => {
                        let prev_failures = self
                            .state
                            .read()
                            .ok()
                            .and_then(|st| st.health.get(&srv.id).map(|h| h.consecutive_failures))
                            .unwrap_or(0);
                        next_health.insert(
                            srv.id.clone(),
                            ServerHealthStatus {
                                id: srv.id,
                                name: srv.name,
                                namespace: srv.namespace,
                                url: srv.url,
                                transport: srv.transport,
                                enabled: true,
                                timeout_ms: srv.timeout_ms,
                                healthy: false,
                                consecutive_failures: prev_failures.saturating_add(1),
                                tools_count: 0,
                                last_error: Some(err),
                            },
                        );
                    }
                }
            }
        }

        if let Ok(mut guard) = self.state.write() {
            guard.tools = next_tools;
            guard.tool_index = next_index;
            guard.servers_by_id = next_servers;
            guard.health = next_health;
            guard.api_keys = api_keys;
        }
    }

    pub fn is_valid_api_key(&self, candidate: &str) -> bool {
        if candidate.is_empty() {
            return false;
        }
        let Ok(guard) = self.state.read() else {
            return false;
        };
        guard.api_keys.iter().any(|k| {
            let kb = k.as_bytes();
            let cb = candidate.as_bytes();
            kb.len() == cb.len() && subtle::ConstantTimeEq::ct_eq(kb, cb).into()
        })
    }

    pub fn list_cached_tools(&self) -> Vec<CachedTool> {
        self.state
            .read()
            .map(|st| st.tools.clone())
            .unwrap_or_default()
    }

    pub async fn list_server_statuses(&self) -> Vec<ServerHealthStatus> {
        let servers = self.db.list_servers().await;
        let guard = self.state.read().ok();
        servers
            .into_iter()
            .map(|srv| {
                if let Some(st) = guard.as_ref().and_then(|g| g.health.get(&srv.id)) {
                    st.clone()
                } else {
                    ServerHealthStatus {
                        id: srv.id,
                        name: srv.name,
                        namespace: srv.namespace,
                        url: srv.url,
                        transport: srv.transport,
                        enabled: srv.enabled,
                        timeout_ms: srv.timeout_ms,
                        healthy: false,
                        consecutive_failures: 0,
                        tools_count: 0,
                        last_error: None,
                    }
                }
            })
            .collect()
    }

    pub async fn handle_rpc(&self, req: JsonRpcRequest) -> JsonRpcResponse {
        match req.method.as_str() {
            "initialize" => JsonRpcResponse::ok(
                req.id,
                serde_json::json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {
                        "tools": { "listChanged": true }
                    },
                    "serverInfo": {
                        "name": "metamcp-rust",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            ),
            "notifications/initialized" | "ping" => {
                JsonRpcResponse::ok(req.id, serde_json::json!({}))
            }
            "tools/list" => {
                let tools = self.list_cached_tools();
                let wire_tools: Vec<serde_json::Value> = tools
                    .into_iter()
                    .map(|t| {
                        serde_json::json!({
                            "name": t.name,
                            "description": t.description.unwrap_or_default(),
                            "inputSchema": t.input_schema,
                        })
                    })
                    .collect();
                JsonRpcResponse::ok(req.id, serde_json::json!({ "tools": wire_tools }))
            }
            "tools/call" => {
                let Some(tool_name) = req.params.get("name").and_then(|v| v.as_str()) else {
                    return JsonRpcResponse::err(req.id, -32602, "Parâmetro 'name' obrigatório");
                };
                let args = req
                    .params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));

                let target = {
                    let guard = self.state.read().ok();
                    guard.and_then(|g| {
                        let (srv_id, orig) = g.tool_index.get(tool_name)?.clone();
                        let srv = g.servers_by_id.get(&srv_id)?.clone();
                        let failures = g
                            .health
                            .get(&srv_id)
                            .map(|h| h.consecutive_failures)
                            .unwrap_or(0);
                        Some((srv, orig, failures))
                    })
                };

                let Some((srv, orig_name, failures)) = target else {
                    return JsonRpcResponse::err(
                        req.id,
                        -32601,
                        format!("Ferramenta não encontrada: {tool_name}"),
                    );
                };

                if !srv.enabled {
                    return JsonRpcResponse::err(
                        req.id,
                        -32001,
                        format!("Servidor '{}' está desativado", srv.name),
                    );
                }

                if failures >= MAX_CIRCUIT_FAILURES {
                    return JsonRpcResponse::err(
                        req.id,
                        -32002,
                        format!(
                            "Circuit-breaker aberto para '{}' ({failures} falhas consecutivas)",
                            srv.name
                        ),
                    );
                }

                match call_upstream_tool(&self.http, &srv, &orig_name, args).await {
                    Ok(res) => JsonRpcResponse::ok(req.id, res),
                    Err(err) => JsonRpcResponse::err(req.id, -32000, err),
                }
            }
            other => JsonRpcResponse::err(req.id, -32601, format!("Método não suportado: {other}")),
        }
    }
}

struct UpstreamTool {
    name: String,
    description: Option<String>,
    input_schema: serde_json::Value,
}

async fn fetch_upstream_tools(
    client: &reqwest::Client,
    srv: &McpServerConfig,
) -> Result<Vec<UpstreamTool>, String> {
    let payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    });

    let mut req = client
        .post(&srv.url)
        .timeout(Duration::from_millis(srv.timeout_ms.max(1000)))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(&payload);

    if let Some(auth) = srv.auth_header.as_deref().filter(|s| !s.trim().is_empty()) {
        req = req.header("Authorization", auth);
    }

    let res = req.send().await.map_err(|e| format!("Rede: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }

    let body: serde_json::Value = res.json().await.map_err(|e| format!("JSON: {e}"))?;
    let arr = body
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(|t| t.as_array())
        .ok_or_else(|| "Resposta sem result.tools".to_string())?;

    Ok(arr
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.to_string();
            let description = item
                .get("description")
                .and_then(|d| d.as_str())
                .map(ToString::to_string);
            let input_schema = item
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({ "type": "object" }));
            Some(UpstreamTool {
                name,
                description,
                input_schema,
            })
        })
        .collect())
}

async fn call_upstream_tool(
    client: &reqwest::Client,
    srv: &McpServerConfig,
    tool_name: &str,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments
        }
    });

    let mut req = client
        .post(&srv.url)
        .timeout(Duration::from_millis(srv.timeout_ms.max(1000)))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(&payload);

    if let Some(auth) = srv.auth_header.as_deref().filter(|s| !s.trim().is_empty()) {
        req = req.header("Authorization", auth);
    }

    let res = req.send().await.map_err(|e| format!("Rede: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }

    let body: serde_json::Value = res.json().await.map_err(|e| format!("JSON: {e}"))?;
    if let Some(err) = body.get("error") {
        return Err(err.to_string());
    }
    Ok(body
        .get("result")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initialize_returns_mcp_capabilities() {
        let db = Arc::new(DbService::open_sqlite_only(std::path::Path::new(":memory:")).unwrap());
        let gw = McpGateway::new(db, reqwest::Client::new());
        let resp = gw
            .handle_rpc(JsonRpcRequest {
                jsonrpc: Some("2.0".to_string()),
                id: Some(serde_json::json!(1)),
                method: "initialize".to_string(),
                params: serde_json::json!({}),
            })
            .await;
        assert!(resp.error.is_none());
        let result = resp.result.unwrap();
        assert_eq!(result["serverInfo"]["name"], "metamcp-rust");
    }
}
