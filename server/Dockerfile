FROM node:22-slim AS web-builder

WORKDIR /web
COPY package.json package-lock.json tsconfig.json vite.config.ts index.html ./
COPY public public
COPY src src
RUN npm ci && npm run build

FROM rust:slim-bookworm AS builder

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates/fritz-api crates/fritz-api
COPY crates/fritz-store crates/fritz-store
COPY crates/fritz-server crates/fritz-server

# Remove src-tauri from workspace inside server build
RUN sed -i '/"src-tauri",/d' Cargo.toml \
 && cargo build --release --package fritz-server

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/fritz-server /usr/local/bin/fritz-server
COPY --from=web-builder /web/dist /app/web

ENV BIND_ADDR=0.0.0.0:8787
ENV DATA_DIR=/data
ENV WEB_DIR=/app/web

VOLUME ["/data"]
EXPOSE 8787

ENTRYPOINT ["/usr/local/bin/fritz-server"]
