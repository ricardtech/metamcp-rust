# 📘 Documentação Oficial Completa — MetaMCP Rust Gateway (Ecossistema Ricard Tech)

> **Versão Documentada**: **`v1.3.0`**  
> **Imagem Docker Alvo**: `alaxricard/metamcp-rust:1.3.0` (`alaxricard/metamcp-rust:latest`)  
> **Stack**: Backend **Rust** (`Axum 0.8 + Tokio (2 workers) + mimalloc 0.1 + Reqwest 0.13 + tokio-postgres 0.7 / SQLite rusqlite 0.44 + scrypt + hmac + subtle`) + UI Estática **Vue 3** (`frontend/`: Vite 8.4 + Tailwind CSS v4 + `lucide-vue-next`)  
> **Última Atualização**: 21/12/2026

---

## 1. Arquitetura Geral & Estrutura de Diretórios

- `src/models.rs`: Modelos `McpServerConfig` (incluindo `headers: HashMap<String, String>` e `has_oauth`), `ServerHealthStatus` (com `has_bearer`, `has_oauth`, `header_keys` sem expor segredos), `UpdateServerRequest`, `ServerTestResult`, `CachedTool` (`enabled`), `NamespaceSummary`, `NamespaceServerItem`, `ApiKeyInfo`, `CallLogEntry`, `JsonRpcRequest`, `JsonRpcResponse` e `JsonRpcError`.
- `src/db.rs`: `DbService` dual-backend (`PostgreSQL` drop-in sobre o banco oficial do MetaMCP ou `SQLite` WAL em `data/metamcp.sqlite`).
  - Lê `mcp_servers` (`bearer_token`, `headers::text`, `type`, `url`), `oauth_sessions.tokens` (`access_token`), `namespace_server_mappings`, `namespaces`, `endpoints`, `api_keys` e `users` + `accounts` (`better-auth` `scrypt`).
  - Operações completas: `list_servers`, `upsert_server`, `update_server`, `set_enabled`, `delete_server`, `list_disabled_tools`, `set_tool_enabled`, `list_namespaces`, `create_namespace`, `delete_namespace`, `set_namespace_server_status`, `resolve_endpoint_server_ids`, `list_api_keys`, `create_api_key`, `delete_api_key`.
- `src/gateway.rs`: `McpGateway` com descoberta paralela (`tokio::task::JoinSet`), parser híbrido JSON + SSE (`text/event-stream`), handshake automático `initialize` + `Mcp-Session-Id`, aplicação de `headers` customizados e `Authorization`, *circuit-breaker* (`MAX_CIRCUIT_FAILURES = 3`), `test_server` (teste sob demanda com latência em ms), `call_tool_direct` (Playground) e ring buffer de auditoria (`MAX_CALL_LOGS = 100`).
- `src/routes.rs`: Endpoints MCP (`/mcp` e `/metamcp/{endpoint}/mcp` com filtro por namespace), autenticação `POST /api/auth/login` (`better-auth` `scrypt` + HMAC-SHA256), middleware `mcp_auth_middleware` (`x-mcp-token` / `Authorization: Bearer` com `subtle::ConstantTimeEq`), API administrativa (`/api/servers`, `PUT /api/servers/{id}`, `POST /api/servers/{id}/test`, `POST /api/servers/{id}/toggle`, `DELETE /api/servers/{id}`, `/api/tools`, `/api/tools/call`, `/api/tools/{name}/toggle`, `/api/namespaces`, `/api/keys`, `/api/logs`, `/api/refresh`, `/health`) e serviço estático de `./public`.
- `src/main.rs`: Inicialização, refresh automático a cada 60s e *graceful shutdown* (`SIGINT`/`SIGTERM`).
- `frontend/`: UI neutra Zinc em Vue 3 + Vite + Tailwind CSS v4 com seletor de tema Claro/Escuro (`@custom-variant dark`), abas **Servidores** (com **Testar** e **Editar**), **Ferramentas & Playground**, **Namespaces & Endpoints**, **API Keys** e **Logs MCP**.
- `.env.example`, `LICENSE` (MIT), `.github/ISSUE_TEMPLATE/`, `Dockerfile`, `docker-compose.yml`.

---

## 2. Variáveis de Ambiente (`.env`)

- `PORT` (padrão `12008`), `HOST` (padrão `0.0.0.0`), `APP_URL`
- `DATA_DIR` (`./data`), `PUBLIC_DIR` (`./public`)
- `DATABASE_URL` (ou `POSTGRES_HOST`, `POSTGRES_PORT`, `POSTGRES_USER`, `POSTGRES_PASSWORD`, `POSTGRES_DB`)
- `BETTER_AUTH_SECRET` (segredo HMAC-SHA256 para tokens de sessão do painel)
- `MCP_AUTH_TOKEN` e `MCP_SERVERS_JSON` (modo standalone SQLite)

---

## 3. Build, Testes & Métricas

- **Build Frontend**: `cd frontend && bun run build` (`2.42s`, `25.17 kB` CSS, `120.71 kB` JS)
- **Métricas de Código**: **4.394 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.vue` · `1` `.css`).
- **Otimização de Memória & Anti-Loop (`v1.3.0`–`v1.3.3`)**:
  - `v1.3.0`: `#[global_allocator] static GLOBAL: mimalloc::MiMalloc`, `worker_threads = 2`, `refresh_all` a cada `1800s` e `MALLOC_ARENA_MAX=2` (eliminando retenção de arenas `64 MB` do `glibc`).
  - `v1.3.1`: `Box<serde_json::value::RawValue>` em `CachedTool.input_schema`, `McpGateway::tools_count()` sem clonagem, `Semaphore(2)` e cache sob demanda `tools_by_server` com TTL de `900s` (`evict_idle_schemas` + `shrink_to_fit()`).
  - `v1.3.2`: Bloqueio anti-loop recursivo (`is_self_loop_url` + header `X-MetaMCP-Hop: 1` com `508 Loop Detected`), impedindo tempestade de sockets (`Too many open files` / `VmHWM 1.80 GB`) quando um upstream aponta para o próprio MetaMCP.
  - `v1.3.3`: Correção de serialização PostgreSQL (`src/db.rs` — `upsert_server` e `update_server`) usando `::text::mcp_server_type` e `::text::jsonb` para evitar `error serializing parameter 1` ao cadastrar/editar servidores MCP via painel.
- **Instalação (`v1.3.0`)**: `POST /api/servers/import` (importador `mcpServers` + presets) e gerador 1-clique para clientes MCP (`Antigravity`, `Claude CLI`, `Cursor`, `VS Code`, `Windsurf`, `OpenCode`).
