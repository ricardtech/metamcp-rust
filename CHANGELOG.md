# Changelog

Todas as mudanças notáveis deste projeto serão documentadas neste arquivo.

## [1.0.0] - 21/12/2026

### 📊 Métricas de Código
- **Total**: **1.114 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.html` · `1` `.vue`).

### Adicionado
- **Gateway Agregador MCP em Rust (`src/`):**
  - `src/main.rs`, `src/routes.rs`, `src/gateway.rs`, `src/db.rs`, `src/models.rs`.
  - Protocolo MCP Streamable HTTP (`POST/GET/DELETE /mcp`), namespace `<namespace>__<tool>`, cache concorrente de `tools/list`, *circuit-breaker* (3 falhas) e autenticação `x-mcp-token`/`Bearer` com `subtle::ConstantTimeEq`.
  - Persistência de servidores em SQLite (`data/metamcp.sqlite`, WAL) + seed via `MCP_SERVERS_JSON`.
- **UI Administrativa Estática (`frontend/` → `public/`):**
  - Painel em Vue 3 + Vite + Tailwind CSS v4 compilado em `463ms` (`68.31 kB` bundle).
- **Docker & Testes:**
  - `Dockerfile` multi-stage (`oven/bun:1-alpine` + `rust:1-bookworm` + `debian:bookworm-slim`) e `docker-compose.yml` com `.env.example`.
  - `cargo test` validado no `srv01br` (`/tmp/metamcp_rust_build`, `rust:1-bookworm`) com **0 warnings** (**1 passed, 0 failed**).
