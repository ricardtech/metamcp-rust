# Changelog

Todas as mudanças notáveis deste projeto serão documentadas neste arquivo.

## [1.3.3] - 28/12/2026

### 📊 Métricas de Código
- **Total**: **4.416 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.vue` · `1` `.css`).

### Corrigido (PostgreSQL)
- **Serialização de Enum `mcp_server_type` e `jsonb` no `tokio-postgres` (`src/db.rs`):**
  - **Causa Raiz:** Nas queries `upsert_server` (`$2::mcp_server_type`, `$5::jsonb`) e `update_server` (`$3::mcp_server_type`, `$7::jsonb`), o `tokio-postgres` tentava serializar `&str`/`String` diretamente como o enum customizado `mcp_server_type`, falhando ao cadastrar/editar servidores pelo painel com `error serializing parameter 1`.
  - **Solução:** Adicionado cast explícito via `::text::mcp_server_type` e `::text::jsonb`.

## [1.3.2] - 22/12/2026

### 📊 Métricas de Código
- **Total**: **4.416 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.vue` · `1` `.css`).

### Corrigido (Segurança & Estabilidade)
- **Bloqueio Definitivo de Loop Recursivo (`os error 24: Too many open files` & pico `1.80 GB` RSS):**
  - **Causa Raiz:** O servidor `mcp-centralizado-endpoint` apontava para o próprio endpoint do MetaMCP (`https://mcp.ricardtech.top/metamcp/mcp-centralizado/mcp`), gerando tempestade recursiva de requisições HTTP a cada ciclo de `refresh_all()` (30 min), esgotando os `1024` file descriptors e elevando o `VmHWM` para `1.80 GB`.
  - **Solução (`src/gateway.rs`, `src/routes.rs`):** Adicionada detecção estática `is_self_loop_url` (bloqueia `APP_URL`, `/metamcp/` e loopback `127.0.0.1:12008`/`localhost:12008`/`metamcp:12008` antes de abrir socket) + cabeçalho de proteção `X-MetaMCP-Hop: 1` com resposta `408/508 Loop Detected` em `/mcp` e `/metamcp/{endpoint}/mcp`.

## [1.3.1] - 22/12/2026

### 📊 Métricas de Código
- **Total**: **4.394 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.vue` · `1` `.css`).

### Otimizado
- **Cache de Schemas Sob Demanda por MCP (`src/models.rs`, `src/gateway.rs`, `src/routes.rs`, `src/main.rs`):**
  - **Causa Raiz:** Mesmo com `mimalloc`, o gateway mantinha permanentemente em RAM os 821+ schemas JSON completos (`serde_json::Value` DOM trees) de todos os 14 servidores MCP, clonando o vetor inteiro a cada `/health` (a cada 30s) e disparando os 14 upstreams simultaneamente no `JoinSet`, elevando o RSS para `~198 MB`.
  - **Solução:**
    - `CachedTool.input_schema` e `UpstreamTool.input_schema` migrados de `serde_json::Value` para `Box<serde_json::value::RawValue>` (`features = ["raw_value"]`), reduzindo dezenas de milhares de alocações em heap para 1 única string compacta por ferramenta.
    - Novo `McpGateway::tools_count()` sem clonagem usado em `/health` e `/api/refresh`.
    - Cache `tools_by_server` sob demanda com `Semaphore(MAX_CONCURRENT_SYNC = 2)` na descoberta/sync e expiração automática de schemas ociosos (`IDLE_SCHEMA_TTL = 900s` / 15 min) com `shrink_to_fit()` executada a cada `300s` — mantendo apenas os MCPs efetivamente em uso em memória.

## [1.3.0] - 21/12/2026

### 📊 Métricas de Código
- **Total**: **4.262 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.vue` · `1` `.css`).

### Adicionado & Otimizado
- **Correção Crítica de Consumo de Memória RAM (`1.75 GB` → `~20-35 MB`):**
  - **Causa Raiz:** Fragmentação de arenas do `glibc malloc` (`64 MB` por worker thread Tokio) causada por re-sincronização completa de 821 schemas JSON a cada `60s` (`1.48 GB/h` de tráfego HTTP e retenção permanente em RSS).
  - **Solução (`Cargo.toml`, `src/main.rs`, `Dockerfile`):** Substituído alocador global por **`mimalloc 0.1`**, fixado `worker_threads = 2`, intervalo de background refresh ajustado para `1800s` (30 min), `pool_max_idle_per_host(2)` no Reqwest e `MALLOC_ARENA_MAX=2`.
- **Instalar Servidor MCP (`POST /api/servers/import`, `frontend/src/App.vue`):**
  - Modal **Instalar MCP** com presets rápidos (Context7, GitHub, Gemini API Docs, Dozzle) e importador em lote de JSON padrão `mcpServers` (`url`, `serverUrl`, `httpUrl`, `headers`, `bearerToken`).
- **Instalar no Cliente (1-Clique):**
  - Gerador interativo na aba **Namespaces & Endpoints** para **Antigravity**, **Claude Code (CLI)**, **Cursor**, **VS Code** (com deep-link `vscode:mcp/install`), **Windsurf** e **OpenCode**.

## [1.2.0] - 21/12/2026

### 📊 Métricas de Código
- **Total**: **3.929 linhas** de código em **9 arquivos-fonte** (`5` `.rs` · `2` `.ts` · `1` `.vue` · `1` `.css`).

### Adicionado & Corrigido
- **Autenticação Upstream Completa (`src/db.rs`, `src/gateway.rs`):**
  - **Causa Raiz do `HTTP 401`:** Servidores cadastrados no PostgreSQL com credenciais em `mcp_servers.headers` (`jsonb`) ou `oauth_sessions.tokens` (`access_token`) não recebiam esses cabeçalhos porque apenas `bearer_token` era lido.
  - **Solução:** Leitura integral de `mcp_servers.headers` e `oauth_sessions.tokens` no PostgreSQL, além de suporte a `headers` JSON no SQLite e aplicação automática em todas as chamadas `tools/list` e `tools/call`.
- **Streamable HTTP & SSE (`src/gateway.rs`):**
  - **Causa Raiz do erro JSON:** Upstreams modernos retornam `text/event-stream` (`data: {...}`) ou exigem handshake `initialize` + `Mcp-Session-Id`.
  - **Solução:** Parser híbrido JSON + SSE (`parse_mcp_jsonrpc_body`) e handshake automático `initialize` com propagação de `Mcp-Session-Id`.
- **CRUD Completo, Teste Sob Demanda, Namespaces, API Keys, Playground & Logs (`src/routes.rs`, `src/db.rs`, `src/gateway.rs`):**
  - Endpoints `PUT /api/servers/{id}`, `POST /api/servers/{id}/test`, `POST /api/tools/{name}/toggle`, `POST /api/tools/call`, `GET/POST/DELETE /api/namespaces`, `POST /api/namespaces/{id}/servers/{server_id}`, `GET/POST/DELETE /api/keys` e `GET /api/logs`.
  - Filtro de endpoint por namespace em `POST /metamcp/{endpoint}/mcp`.
- **UI Neutra & Tema Claro/Escuro (`frontend/src/App.vue`, `frontend/src/style.css`):**
  - Paleta neutra Zinc com alternância manual Claro/Escuro (`@custom-variant dark`), botões **Testar** e **Editar** em cada servidor, **Tool Playground**, **Namespaces & Endpoints** (com snippet copiável), **API Keys** e **Logs MCP**.
- **Governança Open-Source:** `.env.example` documentado, `LICENSE` (MIT) e templates de Issue em `.github/ISSUE_TEMPLATE/`.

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
