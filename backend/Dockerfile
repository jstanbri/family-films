# syntax=docker/dockerfile:1
#
# Cross-compiles on the build machine, so `--platform linux/arm64` (for a Raspberry Pi)
# works without emulation:   docker build --platform linux/arm64 -t family-films:arm64 backend
# A plain `docker build` / `docker compose build` targets the machine you're on.

# ── Stage 1: build ───────────────────────────────────────────────────────────
FROM --platform=$BUILDPLATFORM rust:1-bookworm AS builder
ARG TARGETARCH

RUN apt-get update && apt-get install -y --no-install-recommends \
        gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
    && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc

RUN case "$TARGETARCH" in \
        arm64) echo aarch64-unknown-linux-gnu ;; \
        *)     echo x86_64-unknown-linux-gnu ;; \
    esac > /rust-target

WORKDIR /app

# Cache dependencies separately
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
RUN mkdir src && echo "fn main() {}" > src/main.rs \
    && cargo build --release --target "$(cat /rust-target)" \
    && rm -rf src

# Build the real app
COPY src ./src
COPY assets ./assets
COPY templates ./templates
RUN touch src/main.rs \
    && cargo build --release --target "$(cat /rust-target)" \
    && cp "target/$(cat /rust-target)/release/family-films" /family-films

# ── Stage 2: runtime ─────────────────────────────────────────────────────────
# Nothing is installed here (TLS roots are compiled in), so this stage never
# executes foreign-architecture code.
FROM debian:bookworm-slim

WORKDIR /app

COPY --from=builder /family-films .
COPY --from=builder /app/templates ./templates
COPY --from=builder /app/migrations ./migrations

EXPOSE 3000

CMD ["./family-films"]
