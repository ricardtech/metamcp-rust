# MetaMCP Rust Gateway `v1.2.0`

<!-- ricardtech-metrics:start -->
<p align="center">
  <a href="https://github.com/alaxricardsilva/ricardtech-metrics">
    <img src="https://raw.githubusercontent.com/alaxricardsilva/ricardtech-metrics/main/charts/metamcp-rust.svg" alt="Métricas do Repositório" />
  </a>
</p>
<!-- ricardtech-metrics:end -->

Agregador MCP Streamable HTTP (`POST/GET/DELETE /mcp` e `/metamcp/{endpoint}/mcp`) de alta performance em **Rust (`Axum 0.8 + Tokio + Reqwest + tokio-postgres / SQLite`)** com **UI estática em Vue 3 + Tailwind CSS v4**, compatível *drop-in* com o banco PostgreSQL (`users`, `accounts`, `mcp_servers`, `api_keys`) e `.env` do `MetaMCP` oficial (`428,6 MiB` → **`~15–20 MB RAM`**).

## 🚀 Recursos

- **Agregador MCP Streamable HTTP (`POST/GET/DELETE /mcp`):** Suporte completo a `initialize`, `tools/list` e `tools/call` (JSON-RPC 2.0) com prefixo `<namespace>__<tool>`.
- **Cache Concorrente & Circuit-Breaker:** Descoberta paralela de ferramentas via `tokio::task::JoinSet`, timeout configurável por servidor e abertura automática de *circuit-breaker* após 3 falhas consecutivas.
- **Segurança:** Autenticação por `x-mcp-token` ou `Authorization: Bearer` com comparação em tempo constante (`subtle::ConstantTimeEq`).
- **UI Administrativa Estática (Vue 3):** Servida diretamente pelo binário Rust em `/` (sem Node.js/Next.js SSR).
- **Persistência SQLite (`data/metamcp.sqlite`):** Registro dinâmico de servidores MCP (`mcp_servers`) com seed opcional via `MCP_SERVERS_JSON`.

## 🐳 Execução via Docker

```bash
cp .env.example .env
docker compose up -d
```
