# Build Stage
FROM rust:1.75-slim AS builder
WORKDIR /app
COPY . .
RUN apt-get update && apt-get install -y pkg-config libssl-dev && \
    cargo build --release

# Runtime Stage
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /app/target/release/vortcoin-cli /usr/local/bin/vortcoin-cli
# Expose P2P dan RPC
EXPOSE 3690 8545
# Default command (bisa di-override saat docker run)
ENTRYPOINT ["vortcoin-cli"]

