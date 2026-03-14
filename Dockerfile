FROM rust:1.83-slim AS builder
WORKDIR /app

# Cache dependencies
COPY Cargo.toml Cargo.lock* ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release 2>/dev/null; rm -rf src

# Build real source
COPY src/ src/
RUN touch src/main.rs && cargo build --release

FROM debian:bookworm-slim
COPY --from=builder /app/target/release/mdless /usr/local/bin/mdless
ENTRYPOINT ["mdless"]
