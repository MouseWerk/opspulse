# OpsPulse: Server-Image mit eingebettetem Frontend.
#
# Bauen:   podman build -t localhost/opspulse:latest -f Containerfile .
# Das Image enthält auch den Host-Agent (/usr/local/bin/opspulse-agent), damit
# deploy/install-agent.sh ihn ohne Rust-Toolchain auf den Host kopieren kann.
# Beide Binaries sind statisch gegen musl gelinkt und laufen damit auf jeder
# unterstützten Distribution, unabhängig von deren glibc (RHEL 9: 2.34).

# --- 1. Frontend ---------------------------------------------------------------
FROM docker.io/library/node:22-bookworm-slim AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ ./
RUN npm run build

# --- 2. Rust-Binaries ------------------------------------------------------------
FROM docker.io/library/rust:1-bookworm AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends musl-tools \
 && rm -rf /var/lib/apt/lists/*
RUN rustup target add "$(uname -m)-unknown-linux-musl"
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY --from=frontend /src/frontend/dist ./frontend/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    TARGET="$(uname -m)-unknown-linux-musl" \
 && cargo build --release --locked --target "$TARGET" -p opspulse-server -p opspulse-agent \
 && mkdir -p /out \
 && cp "target/$TARGET/release/opspulse-server" "target/$TARGET/release/opspulse-agent" /out/

# --- 3. Laufzeit ---------------------------------------------------------------
# Kein Shell, kein Paketmanager. UID 0 im Container: bei rootless Podman ist
# das der unprivilegierte Host-Benutzer, dem der Agent-Socket vertraut.
FROM gcr.io/distroless/static-debian12
COPY --from=build /out/opspulse-server /usr/local/bin/opspulse-server
COPY --from=build /out/opspulse-agent /usr/local/bin/opspulse-agent
ENV OPSPULSE_LISTEN=0.0.0.0:7480 \
    OPSPULSE_DATA_DIR=/data \
    OPSPULSE_AGENT_SOCKET=/run/opspulse/agent.sock \
    OPSPULSE_PODMAN_SOCKET=/run/podman/podman.sock
VOLUME ["/data"]
EXPOSE 7480
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["/usr/local/bin/opspulse-server", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/opspulse-server"]

LABEL org.opencontainers.image.title="OpsPulse" \
      org.opencontainers.image.description="Self-hosted Linux, Podman and Caddy control plane" \
      org.opencontainers.image.source="https://github.com/MouseWerk/opspulse" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later"
