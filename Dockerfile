# Multi-stage build for VCFighter-Rust
FROM rust:1.85-bookworm AS builder

WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev cmake clang libclang-dev git curl \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml ./
# Pre-warm dependencies layer
RUN mkdir -p src && echo "fn main() {}" > src/main.rs \
    && cargo build --release || true
COPY src ./src
RUN touch src/main.rs && cargo build --release

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates ffmpeg libssl3 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/vcfighter-rust /usr/local/bin/vcfighter-rust
RUN mkdir -p /app/recordings

ENV PORT=8080
ENV RUST_LOG=info
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["sh", "-c", "test -f /proc/1/cmdline"]

CMD ["vcfighter-rust"]
