# 1. Build da UI estática Vue 3
FROM oven/bun:1-alpine AS frontend-builder
WORKDIR /app/frontend

COPY frontend/package.json ./
RUN bun install

COPY frontend ./
RUN bun ./node_modules/vite/bin/vite.js build

# 2. Build do Gateway MCP em Rust (Axum + Tokio + SQLite)
FROM rust:1-bookworm AS rust-builder
WORKDIR /app

COPY Cargo.toml Cargo.lock* ./
RUN mkdir -p src && echo "fn main() {}" > src/main.rs && cargo build --release && rm -rf src

COPY src ./src
RUN touch src/main.rs && cargo build --release

# 3. Runtime Ultraleve (~15-20 MB RAM)
FROM debian:bookworm-slim AS runner
WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*

COPY --from=rust-builder /app/target/release/metamcp-rust /app/metamcp-rust
COPY --from=frontend-builder /app/public ./public

RUN mkdir -p /app/data

EXPOSE 12008
ENV PORT=12008
ENV HOST=0.0.0.0
ENV MALLOC_ARENA_MAX=2

CMD ["/app/metamcp-rust"]
