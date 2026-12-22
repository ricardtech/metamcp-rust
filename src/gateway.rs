use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::db::DbService;
use crate::models::{
    CachedTool, CallLogEntry, JsonRpcRequest, JsonRpcResponse, McpServerConfig, ServerHealthStatus,
    ServerTestResult,
};

const MAX_CIRCUIT_FAILURES: u32 = 3;
const MAX_CALL_LOGS: usize = 100;
const MAX_CONCURRENT_SYNC: usize = 2;
const IDLE_SCHEMA_TTL: Duration = Duration::from_secs(900);

#[derive(Default)]
struct RegistryState {
    tools_by_server: HashMap<String, (Instant, Vec<CachedTool>)>,
    tool_index: HashMap<String, (String, String)>, // namespaced_name -> (server_id, original_name)
    servers_by_id: HashMap<String, McpServerConfig>,
    health: HashMap<String, ServerHealthStatus>,
    api_keys: Vec<String>,
    disabled_tools: HashSet<String>,
    call_logs: VecDeque<CallLogEntry>,
}

pub struct McpGateway {
    db: Arc<DbService>,
    http: reqwest::Client,
    state: RwLock<RegistryState>,
    log_seq: AtomicU64,
}

impl McpGateway {
    pub fn new(db: Arc<DbService>, http: reqwest::Client) -> Self {
        Self {
            db,
            http,
            state: RwLock::new(RegistryState::default()),
            log_seq: AtomicU64::new(1),
        }
    }

    pub async fn refresh_all(&self) {
        let (servers, api_keys, disabled_tools) = tokio::join!(
            self.db.list_servers(),
            self.db.list_active_api_keys(),
            self.db.list_disabled_tools()
        );
        let active_timestamps: HashMap<String, Instant> = self
            .state
            .read()
            .map(|g| {
                g.tools_by_server
                    .iter()
                    .filter(|(_, (ts, _))| ts.elapsed() <= IDLE_SCHEMA_TTL)
                    .map(|(id, (ts, _))| (id.clone(), *ts))
                    .collect()
            })
            .unwrap_or_default();

        let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_SYNC));
        let mut join_set = JoinSet::new();

        for srv in servers.iter().filter(|s| s.enabled).cloned() {
            let client = self.http.clone();
            let permit_sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let _permit = permit_sem.acquire_owned().await;
                let res = fetch_upstream_tools(&client, &srv).await;
                (srv, res)
            });
        }

        let mut next_tools_by_server: HashMap<String, (Instant, Vec<CachedTool>)> = HashMap::new();
        let mut next_index = HashMap::new();
        let mut next_servers = HashMap::new();
        let mut next_health = HashMap::new();

        for srv in &servers {
            next_servers.insert(srv.id.clone(), srv.clone());
            if !srv.enabled {
                next_health.insert(
                    srv.id.clone(),
                    build_health_status(srv, false, 0, 0, Some("Desativado".to_string())),
                );
            }
        }

        while let Some(joined) = join_set.join_next().await {
            if let Ok((srv, outcome)) = joined {
                match outcome {
                    Ok(upstream_tools) => {
                        let count = upstream_tools.len();
                        let keep_schemas = active_timestamps.get(&srv.id).copied();
                        let mut server_tools = if keep_schemas.is_some() {
                            Vec::with_capacity(count)
                        } else {
                            Vec::new()
                        };
                        for t in upstream_tools {
                            let namespaced = format!("{}__{}", srv.namespace, t.name);
                            let is_enabled = !disabled_tools.contains(&namespaced);
                            next_index.insert(
                                namespaced.clone(),
                                (srv.id.clone(), t.name.clone()),
                            );
                            if keep_schemas.is_some() {
                                server_tools.push(CachedTool {
                                    server_id: srv.id.clone(),
                                    namespace: srv.namespace.clone(),
                                    original_name: t.name,
                                    name: namespaced,
                                    description: t.description,
                                    input_schema: t.input_schema,
                                    enabled: is_enabled,
                                });
                            }
                        }
                        if let Some(ts) = keep_schemas {
                            next_tools_by_server.insert(srv.id.clone(), (ts, server_tools));
                        }
                        next_health.insert(
                            srv.id.clone(),
                            build_health_status(&srv, true, 0, count, None),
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
                            build_health_status(
                                &srv,
                                false,
                                prev_failures.saturating_add(1),
                                0,
                                Some(err),
                            ),
                        );
                    }
                }
            }
        }

        if let Ok(mut guard) = self.state.write() {
            guard.tools_by_server = next_tools_by_server;
            guard.tools_by_server.shrink_to_fit();
            guard.tool_index = next_index;
            guard.tool_index.shrink_to_fit();
            guard.servers_by_id = next_servers;
            guard.health = next_health;
            guard.api_keys = api_keys;
            guard.disabled_tools = disabled_tools;
        }
    }

    pub async fn test_server(&self, id: &str) -> Result<ServerTestResult, String> {
        let srv = {
            let guard = self.state.read().map_err(|_| "lock error".to_string())?;
            guard.servers_by_id.get(id).cloned()
        };
        let srv = match srv {
            Some(s) => s,
            None => self
                .db
                .list_servers()
                .await
                .into_iter()
                .find(|s| s.id == id)
                .ok_or_else(|| "Servidor não encontrado".to_string())?,
        };

        let start = Instant::now();
        match fetch_upstream_tools(&self.http, &srv).await {
            Ok(tools) => {
                let latency_ms = start.elapsed().as_millis() as u64;
                let names: Vec<String> = tools.into_iter().map(|t| t.name).collect();
                Ok(ServerTestResult {
                    ok: true,
                    latency_ms,
                    tools_count: names.len(),
                    tools: names,
                    error: None,
                })
            }
            Err(err) => {
                let latency_ms = start.elapsed().as_millis() as u64;
                Ok(ServerTestResult {
                    ok: false,
                    latency_ms,
                    tools_count: 0,
                    tools: Vec::new(),
                    error: Some(err),
                })
            }
        }
    }

    pub fn is_valid_api_key(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        let Ok(guard) = self.state.read() else {
            return false;
        };
        guard.api_keys.iter().any(|k| k == token)
    }

    pub async fn list_server_statuses(&self) -> Vec<ServerHealthStatus> {
        let cached = self
            .state
            .read()
            .map(|g| {
                let mut list: Vec<_> = g.health.values().cloned().collect();
                list.sort_by(|a, b| a.namespace.cmp(&b.namespace));
                list
            })
            .unwrap_or_default();

        if !cached.is_empty() {
            return cached;
        }

        self.db
            .list_servers()
            .await
            .into_iter()
            .map(|s| {
                build_health_status(
                    &s,
                    false,
                    0,
                    0,
                    Some("Aguardando sincronização".to_string()),
                )
            })
            .collect()
    }

    pub fn tools_count(&self) -> usize {
        self.state
            .read()
            .map(|g| g.tool_index.len())
            .unwrap_or(0)
    }

    pub fn evict_idle_schemas(&self, max_idle: Duration) -> usize {
        let Ok(mut guard) = self.state.write() else {
            return 0;
        };
        let before = guard.tools_by_server.len();
        guard
            .tools_by_server
            .retain(|_, (last_used, _)| last_used.elapsed() <= max_idle);
        let removed = before.saturating_sub(guard.tools_by_server.len());
        if removed > 0 {
            guard.tools_by_server.shrink_to_fit();
        }
        removed
    }

    pub async fn list_tools_for_servers(
        &self,
        allowed_server_ids: Option<&HashSet<String>>,
    ) -> Vec<CachedTool> {
        let (target_servers, disabled_tools) = {
            let Ok(guard) = self.state.read() else {
                return Vec::new();
            };
            let missing: Vec<McpServerConfig> = guard
                .servers_by_id
                .values()
                .filter(|s| s.enabled)
                .filter(|s| {
                    allowed_server_ids
                        .map(|ids| ids.contains(&s.id))
                        .unwrap_or(true)
                })
                .filter(|s| !guard.tools_by_server.contains_key(&s.id))
                .cloned()
                .collect();
            (missing, guard.disabled_tools.clone())
        };

        if !target_servers.is_empty() {
            let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_SYNC));
            let mut join_set = JoinSet::new();
            for srv in target_servers {
                let client = self.http.clone();
                let permit_sem = Arc::clone(&sem);
                join_set.spawn(async move {
                    let _permit = permit_sem.acquire_owned().await;
                    let res = fetch_upstream_tools(&client, &srv).await;
                    (srv, res)
                });
            }

            let mut loaded: Vec<(String, Vec<CachedTool>)> = Vec::new();
            while let Some(joined) = join_set.join_next().await {
                if let Ok((srv, Ok(upstream_tools))) = joined {
                    let mut list = Vec::with_capacity(upstream_tools.len());
                    for t in upstream_tools {
                        let namespaced = format!("{}__{}", srv.namespace, t.name);
                        let is_enabled = !disabled_tools.contains(&namespaced);
                        list.push(CachedTool {
                            server_id: srv.id.clone(),
                            namespace: srv.namespace.clone(),
                            original_name: t.name,
                            name: namespaced,
                            description: t.description,
                            input_schema: t.input_schema,
                            enabled: is_enabled,
                        });
                    }
                    loaded.push((srv.id, list));
                }
            }

            if !loaded.is_empty() {
                if let Ok(mut guard) = self.state.write() {
                    let now = Instant::now();
                    for (sid, list) in loaded {
                        guard.tools_by_server.insert(sid, (now, list));
                    }
                }
            }
        }

        let Ok(mut guard) = self.state.write() else {
            return Vec::new();
        };
        let now = Instant::now();
        let mut result = Vec::new();
        for (sid, (ts, tools)) in guard.tools_by_server.iter_mut() {
            if allowed_server_ids.map(|ids| ids.contains(sid)).unwrap_or(true) {
                *ts = now;
                result.extend(tools.iter().cloned());
            }
        }
        result.sort_by(|a, b| a.name.cmp(&b.name));
        result
    }

    pub fn list_call_logs(&self) -> Vec<CallLogEntry> {
        self.state
            .read()
            .map(|g| g.call_logs.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn record_log(&self, server_name: &str, tool_name: &str, latency_ms: u64, ok: bool, error: Option<String>) {
        let id = self.log_seq.fetch_add(1, Ordering::Relaxed);
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let entry = CallLogEntry {
            id,
            timestamp: secs.to_string(),
            server_name: server_name.to_string(),
            tool_name: tool_name.to_string(),
            latency_ms,
            ok,
            error,
        };
        if let Ok(mut guard) = self.state.write() {
            guard.call_logs.push_front(entry);
            while guard.call_logs.len() > MAX_CALL_LOGS {
                guard.call_logs.pop_back();
            }
        }
    }

    pub async fn call_tool_direct(
        &self,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let target = {
            let Ok(guard) = self.state.read() else {
                return Err("Erro interno de leitura do cache".to_string());
            };
            guard.tool_index.get(tool_name).and_then(|(sid, orig)| {
                let srv = guard.servers_by_id.get(sid)?.clone();
                Some((srv, orig.clone()))
            })
        };
        let Some((srv, orig_name)) = target else {
            return Err(format!("Ferramenta não encontrada: {tool_name}"));
        };
        let start = Instant::now();
        match call_upstream_tool(&self.http, &srv, &orig_name, arguments).await {
            Ok(res) => {
                self.record_log(&srv.name, tool_name, start.elapsed().as_millis() as u64, true, None);
                Ok(res)
            }
            Err(err) => {
                self.record_log(
                    &srv.name,
                    tool_name,
                    start.elapsed().as_millis() as u64,
                    false,
                    Some(err.clone()),
                );
                Err(err)
            }
        }
    }

    pub async fn handle_rpc(
        &self,
        req: JsonRpcRequest,
        endpoint_filter: Option<&str>,
    ) -> JsonRpcResponse {
        let allowed_server_ids = match endpoint_filter {
            Some(ep) if !ep.trim().is_empty() => self.db.resolve_endpoint_server_ids(ep).await,
            _ => None,
        };

        match req.method.as_str() {
            "initialize" => JsonRpcResponse::ok(
                req.id,
                serde_json::json!({
                    "protocolVersion": "2024-11-05",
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
                let tools: Vec<_> = self
                    .list_tools_for_servers(allowed_server_ids.as_ref())
                    .await
                    .into_iter()
                    .filter(|t| t.enabled)
                    .map(|t| {
                        serde_json::json!({
                            "name": t.name,
                            "description": t.description.unwrap_or_default(),
                            "inputSchema": t.input_schema
                        })
                    })
                    .collect();
                JsonRpcResponse::ok(req.id, serde_json::json!({ "tools": tools }))
            }
            "tools/call" => {
                let Some(tool_name) = req
                    .params
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                else {
                    return JsonRpcResponse::err(
                        req.id,
                        -32602,
                        "Parâmetro 'name' ausente em tools/call",
                    );
                };

                let args = req
                    .params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));

                let target = {
                    let Ok(guard) = self.state.read() else {
                        return JsonRpcResponse::err(
                            req.id,
                            -32603,
                            "Erro interno de leitura do cache",
                        );
                    };
                    if guard.disabled_tools.contains(&tool_name) {
                        return JsonRpcResponse::err(
                            req.id,
                            -32003,
                            format!("Ferramenta '{tool_name}' está desativada"),
                        );
                    }
                    guard.tool_index.get(&tool_name).and_then(|(sid, orig)| {
                        let srv = guard.servers_by_id.get(sid)?.clone();
                        let failures = guard
                            .health
                            .get(sid)
                            .map(|h| h.consecutive_failures)
                            .unwrap_or(0);
                        Some((srv, orig.clone(), failures))
                    })
                };

                let Some((srv, orig_name, failures)) = target else {
                    return JsonRpcResponse::err(
                        req.id,
                        -32601,
                        format!("Ferramenta não encontrada: {tool_name}"),
                    );
                };

                if let Some(ref allowed) = allowed_server_ids {
                    if !allowed.contains(&srv.id) {
                        return JsonRpcResponse::err(
                            req.id,
                            -32601,
                            format!("Ferramenta '{tool_name}' não pertence a este endpoint"),
                        );
                    }
                }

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

                let start = Instant::now();
                match call_upstream_tool(&self.http, &srv, &orig_name, args).await {
                    Ok(res) => {
                        self.record_log(
                            &srv.name,
                            &tool_name,
                            start.elapsed().as_millis() as u64,
                            true,
                            None,
                        );
                        JsonRpcResponse::ok(req.id, res)
                    }
                    Err(err) => {
                        self.record_log(
                            &srv.name,
                            &tool_name,
                            start.elapsed().as_millis() as u64,
                            false,
                            Some(err.clone()),
                        );
                        JsonRpcResponse::err(req.id, -32000, err)
                    }
                }
            }
            other => JsonRpcResponse::err(req.id, -32601, format!("Método não suportado: {other}")),
        }
    }
}

fn build_health_status(
    srv: &McpServerConfig,
    healthy: bool,
    consecutive_failures: u32,
    tools_count: usize,
    last_error: Option<String>,
) -> ServerHealthStatus {
    let mut header_keys: Vec<String> = srv.headers.keys().cloned().collect();
    header_keys.sort();
    ServerHealthStatus {
        id: srv.id.clone(),
        name: srv.name.clone(),
        namespace: srv.namespace.clone(),
        url: srv.url.clone(),
        transport: srv.transport.clone(),
        enabled: srv.enabled,
        timeout_ms: srv.timeout_ms,
        healthy,
        consecutive_failures,
        tools_count,
        last_error,
        has_bearer: srv.auth_header.as_deref().is_some_and(|s| !s.trim().is_empty()),
        has_oauth: srv.has_oauth,
        header_keys,
    }
}

struct UpstreamTool {
    name: String,
    description: Option<String>,
    input_schema: Box<serde_json::value::RawValue>,
}

fn is_self_loop_url(raw_url: &str) -> bool {
    let lower = raw_url.trim().to_ascii_lowercase();
    if let Ok(app_url) = std::env::var("APP_URL") {
        let base = app_url.trim().trim_end_matches('/').to_ascii_lowercase();
        if !base.is_empty() && lower.starts_with(&base) {
            return true;
        }
    }
    lower.contains("://127.0.0.1:12008")
        || lower.contains("://localhost:12008")
        || lower.contains("://metamcp:12008")
        || lower.contains("/metamcp/")
}

fn apply_server_headers(
    mut req: reqwest::RequestBuilder,
    srv: &McpServerConfig,
) -> reqwest::RequestBuilder {
    req = req.header("X-MetaMCP-Hop", "1");
    let mut has_explicit_auth = false;
    for (k, v) in &srv.headers {
        if k.eq_ignore_ascii_case("authorization") {
            has_explicit_auth = true;
        }
        req = req.header(k.as_str(), v.as_str());
    }
    if !has_explicit_auth {
        if let Some(auth) = srv.auth_header.as_deref().filter(|s| !s.trim().is_empty()) {
            req = req.header("Authorization", auth);
        }
    }
    req
}

fn parse_mcp_jsonrpc_body(raw_text: &str) -> Result<serde_json::Value, String> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err("Resposta vazia do servidor MCP".to_string());
    }
    if let Ok(direct) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return Ok(direct);
    }
    // Suporte a Streamable HTTP via SSE (text/event-stream)
    let mut last_json: Option<serde_json::Value> = None;
    for line in trimmed.lines() {
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:") {
            let payload = data.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(payload) {
                if val.get("result").is_some() || val.get("error").is_some() {
                    return Ok(val);
                }
                last_json = Some(val);
            }
        }
    }
    last_json.ok_or_else(|| {
        let preview: String = trimmed.chars().take(120).collect();
        format!("Resposta não-JSON do upstream: {preview}")
    })
}

async fn send_jsonrpc_with_session(
    client: &reqwest::Client,
    srv: &McpServerConfig,
    payload: &serde_json::Value,
    session_id: Option<&str>,
) -> Result<(serde_json::Value, Option<String>), (Option<u16>, String)> {
    let mut req = client
        .post(&srv.url)
        .timeout(Duration::from_millis(srv.timeout_ms.max(1000)))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    req = apply_server_headers(req, srv).json(payload);

    let res = req.send().await.map_err(|e| (None, format!("Rede: {e}")))?;
    let status = res.status();
    let next_sid = res
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);

    if !status.is_success() {
        return Err((Some(status.as_u16()), format!("HTTP {}", status.as_u16())));
    }

    let text = res.text().await.map_err(|e| (None, format!("Leitura: {e}")))?;
    let parsed = parse_mcp_jsonrpc_body(&text).map_err(|e| (Some(status.as_u16()), e))?;
    Ok((parsed, next_sid))
}

async fn initialize_session(
    client: &reqwest::Client,
    srv: &McpServerConfig,
) -> Option<String> {
    let init_payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "metamcp-rust", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let (_, sid) = send_jsonrpc_with_session(client, srv, &init_payload, None)
        .await
        .ok()?;
    if let Some(ref session_id) = sid {
        let notif = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        });
        let _ = send_jsonrpc_with_session(client, srv, &notif, Some(session_id)).await;
    }
    sid
}

async fn fetch_upstream_tools(
    client: &reqwest::Client,
    srv: &McpServerConfig,
) -> Result<Vec<UpstreamTool>, String> {
    if is_self_loop_url(&srv.url) {
        return Err("Loop recursivo bloqueado: URL aponta para o próprio MetaMCP".to_string());
    }
    let payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    });

    let body = match send_jsonrpc_with_session(client, srv, &payload, None).await {
        Ok((val, _)) => val,
        Err((Some(400 | 404 | 406), _)) | Err((_, _)) => {
            if let Some(sid) = initialize_session(client, srv).await {
                send_jsonrpc_with_session(client, srv, &payload, Some(&sid))
                    .await
                    .map(|(v, _)| v)
                    .map_err(|(_, e)| e)?
            } else {
                send_jsonrpc_with_session(client, srv, &payload, None)
                    .await
                    .map(|(v, _)| v)
                    .map_err(|(_, e)| e)?
            }
        }
    };

    if let Some(err) = body.get("error") {
        return Err(format!("MCP Error: {err}"));
    }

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
                .and_then(|v| serde_json::value::to_raw_value(v).ok())
                .unwrap_or_else(|| {
                    serde_json::value::RawValue::from_string(r#"{"type":"object"}"#.to_string())
                        .expect("valid static json")
                });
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

    let body = match send_jsonrpc_with_session(client, srv, &payload, None).await {
        Ok((val, _)) => val,
        Err((Some(400 | 404 | 406), _)) => {
            if let Some(sid) = initialize_session(client, srv).await {
                send_jsonrpc_with_session(client, srv, &payload, Some(&sid))
                    .await
                    .map(|(v, _)| v)
                    .map_err(|(_, e)| e)?
            } else {
                return Err("Sessão MCP recusada pelo servidor upstream".to_string());
            }
        }
        Err((_, e)) => return Err(e),
    };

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
            .handle_rpc(
                JsonRpcRequest {
                    jsonrpc: Some("2.0".to_string()),
                    id: Some(serde_json::json!(1)),
                    method: "initialize".to_string(),
                    params: serde_json::json!({}),
                },
                None,
            )
            .await;
        assert!(resp.error.is_none());
        let result = resp.result.unwrap();
        assert_eq!(result["serverInfo"]["name"], "metamcp-rust");
    }

    #[test]
    fn parses_sse_and_json_responses() {
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n\n";
        let parsed = parse_mcp_jsonrpc_body(sse).unwrap();
        assert!(parsed.get("result").is_some());
    }
}
