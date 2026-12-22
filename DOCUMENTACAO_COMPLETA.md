# 📘 Documentação Oficial Completa — MetaMCP Rust Gateway (Ecossistema Ricard Tech)

> **Versão Documentada**: **`v1.1.2`**  
> **Imagem Docker Alvo**: `alaxricard/metamcp-rust:1.1.2` (`alaxricard/metamcp-rust:latest`)  
> **Stack**: Backend **Rust** (`Axum 0.8 + Tokio + Reqwest 0.13 + tokio-postgres 0.7 / SQLite rusqlite 0.44 + subtle`) + UI Estática **Vue 3** (`frontend/`: Vite 8.4 + Tailwind CSS v4)  
> **Última Atualização**: 21/12/2026

---

## 1. Arquitetura Geral & Estrutura de Diretórios

- `src/models.rs`: Modelos `McpServerConfig`, `ServerHealthStatus`, `CachedTool`, `JsonRpcRequest`, `JsonRpcResponse` e `JsonRpcError`.
- `src/db.rs`: `DbService` com SQLite em modo `WAL` (`data/metamcp.sqlite`), tabela `mcp_servers`, seed inicial via `MCP_SERVERS_JSON` e operações CRUD (`list_servers`, `upsert_server`, `set_enabled`, `delete_server`).
- `src/gateway.rs`: `McpGateway` com agregação paralela (`tokio::task::JoinSet`), cache em memória protegido por `RwLock`, mapeamento `<namespace>__<tool>`, *circuit-breaker* (`MAX_CIRCUIT_FAILURES = 3`) e roteamento de `initialize`, `tools/list` e `tools/call`.
- `src/routes.rs`: Endpoints MCP (`/mcp` com `POST/GET/DELETE`), middleware `mcp_auth_middleware` (`x-mcp-token` / `Authorization: Bearer` com `subtle::ConstantTimeEq`), API administrativa (`/api/servers`, `/api/servers/{id}/toggle`, `/api/tools`, `/api/refresh`, `/health`) e serviço estático de `./public`.
- `src/main.rs`: Inicialização, refresh automático de ferramentas a cada 60s e *graceful shutdown* (`SIGINT`/`SIGTERM`).
- `frontend/`: UI Vue 3 + Vite + Tailwind CSS v4 compilada para `./public/`.
- `Dockerfile` & `docker-compose.yml` & `.env.example`: Build multi-stage e orquestração sem segredos embutidos.

---

## 2. Variáveis de Ambiente (`.env`)

- `PORT` (padrão `12008`), `HOST` (padrão `0.0.0.0`)
- `DATA_DIR` (`./data`), `PUBLIC_DIR` (`./public`)
- `MCP_AUTH_TOKEN` (token exigido em `x-mcp-token` / `Authorization: Bearer`)
- `MCP_SERVERS_JSON` (JSON inicial com lista de servidores MCP HTTP quando o banco está vazio)

---

## 3. Build, Testes & Métricas

- **Build Frontend**: `cd frontend && bun install && bun ./node_modules/vite/bin/vite.js build` (`463ms`)
- **Testes Rust (no SRV01BR `/tmp`)**: `docker run --rm -v /tmp/metamcp_rust_build:/app -w /app rust:1-bookworm cargo test` (`0 warnings`, `1 passed; 0 failed`)
- **Métricas de Código**: **1.928 linhas** de código em **10 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.html` · `1` `.vue` · `1` `.css`).
