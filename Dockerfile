# syntax=docker/dockerfile:1.7

# Stage 1: Build Svelte 5 + TypeScript SPA
FROM node:26-slim AS frontend-builder
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY frontend/ ./
RUN npm run check && npm run build

# Stage 2: Build release Rust binary (trixie matches runtime glibc & libssl3)
FROM rust:1-slim-trixie AS rust-builder
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libssl-dev \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY migrations ./migrations

# Keep version/SHA build args late so Cargo registry/target caches stay hot across commits
ARG APP_VERSION=
ARG GIT_SHA=dev
ENV APP_VERSION=${APP_VERSION}
ENV GIT_SHA=${GIT_SHA}

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --release --bin badminton-openskill \
    && cp /src/target/release/badminton-openskill /usr/local/bin/badminton-openskill

# Stage 3: Minimal runtime image
FROM debian:trixie-slim AS runtime
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /usr/sbin/nologin appuser

COPY --from=rust-builder /usr/local/bin/badminton-openskill /app/badminton-openskill
COPY --from=frontend-builder /src/frontend/dist /app/frontend/dist
COPY data /app/data

# Keep /app owned by root (read-only for appuser) since the web container never writes to disk
USER appuser

ENV HOST=0.0.0.0 \
    PORT=8080 \
    DATA_DIR=/app/data \
    FRONTEND_DIST_DIR=/app/frontend/dist \
    ENABLE_DAILY_SYNC=true \
    RUST_LOG=info,mssql_tds=warn

EXPOSE 8080
ENTRYPOINT ["/app/badminton-openskill"]
CMD ["serve"]
