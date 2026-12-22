# Changelog

Todas as mudanças notáveis deste projeto serão documentadas neste arquivo.

## [1.1.2] - 21/12/2026

### 📊 Métricas de Código
- **Total**: **1.928 linhas** de código em **10 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.html` · `1` `.vue` · `1` `.css`).

### Corrigido / Adicionado
- **Tailwind CSS v4 & Dashboard Completo (`frontend/src/style.css`, `App.vue`):**
  - **Causa Raiz do visual quebrado:** Faltava `@import "tailwindcss";` no bundle Vite, fazendo o HTML renderizar sem folhas de estilo.
  - **Solução:** Adicionado `src/style.css` (`@import "tailwindcss";`), `lucide-vue-next` e redesenhado o painel escuro com sidebar, cards de métricas, abas **Servidores MCP**, **Ferramentas** (busca/filtro por namespace) e **Endpoints MCP**.
- **Login por E-mail e Senha Compatível com PostgreSQL (`POST /api/auth/login`):**
  - Validação direta nas tabelas `users` + `accounts` (`provider_id = 'credential'`) usando `scrypt` (`N=16384, r=16, p=1`) no formato nativo do `better-auth` + sessão HMAC-SHA256 assinada com `BETTER_AUTH_SECRET`.

## [1.1.0] - 21/12/2026

### 📊 Métricas de Código
- **Total**: **1.361 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.html` · `1` `.vue`).

### Adicionado
- **Suporte Drop-in ao PostgreSQL do MetaMCP (`tokio-postgres 0.7`, `src/db.rs`):**
  - Lê automaticamente `DATABASE_URL` (ou `POSTGRES_HOST`, `POSTGRES_PORT`, `POSTGRES_USER`, `POSTGRES_PASSWORD`, `POSTGRES_DB`) para conectar diretamente ao PostgreSQL existente em produção, sem recadastrar servidores nem API keys (**zero downtime**).
  - Consulta `mcp_servers` + `namespace_server_mappings` (`ACTIVE`/`INACTIVE`) e valida `x-mcp-token` / `Authorization: Bearer` contra as chaves ativas de `api_keys` (com `subtle::ConstantTimeEq`).
  - Adicionada rota `/metamcp/{endpoint}/mcp` além de `/mcp` para compatibilidade total com clientes existentes.
- **Docker Hub & Testes:**
  - `cargo test` no `srv01br` (**1 passed, 0 failed**).
  - Imagem `alaxricard/metamcp-rust:1.1.0` (`:latest`) publicada no Docker Hub (`sha256:e51c9e452a56943bc2d42a28fa1dd3d3c063a52d5962216648580341a5896f61`).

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
