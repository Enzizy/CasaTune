# CasaTune server image: the Rust API + the built web app in one container.

# ── Web app ──────────────────────────────────────────────────────────────
FROM node:24-bookworm-slim AS web
WORKDIR /src/apps/web
COPY apps/web/package.json apps/web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY apps/web/ ./
RUN npm run build

# ── Server ───────────────────────────────────────────────────────────────
FROM rust:1-bookworm AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# The workspace lists the desktop app too; give cargo just its manifest so
# it resolves without pulling the desktop sources into this image.
COPY apps/desktop/src-tauri/Cargo.toml apps/desktop/src-tauri/Cargo.toml
RUN mkdir -p apps/desktop/src-tauri/src \
 && echo "fn main() {}" > apps/desktop/src-tauri/src/main.rs \
 && touch apps/desktop/src-tauri/src/lib.rs
RUN cargo build --release -p casatune-server

# ── Runtime ──────────────────────────────────────────────────────────────
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates ffmpeg fonts-dejavu-core \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 casatune
WORKDIR /app
COPY --from=server /src/target/release/casatune-server /app/casatune-server
COPY --from=web /src/apps/web/dist /app/web
ENV BIND_ADDR=0.0.0.0:4000 \
    WEB_DIST=/app/web \
    RUST_LOG=casatune_server=info,tower_http=info
USER casatune
EXPOSE 4000
CMD ["/app/casatune-server"]
