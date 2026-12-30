# Stage 1: Build Svelte 5 + TypeScript SPA
FROM node:22-slim AS frontend-builder
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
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

ARG APP_VERSION=
ARG GIT_SHA=dev
ENV APP_VERSION=${APP_VERSION}
ENV GIT_SHA=${GIT_SHA}

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY migrations ./migrations

RUN cargo build --release --bin badminton-openskill

# Stage 3: Minimal runtime image
FROM debian:trixie-slim AS runtime
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /usr/sbin/nologin appuser

COPY --from=rust-builder /src/target/release/badminton-openskill /app/badminton-openskill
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
