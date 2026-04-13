# syntax=docker/dockerfile:1

FROM rust:1.87-bookworm AS builder
WORKDIR /app

# Cache dependency compilation first
COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release

FROM debian:bookworm-slim AS runtime
WORKDIR /app

RUN useradd -r -s /usr/sbin/nologin appuser

COPY --from=builder /app/target/release/your-binary-name /usr/local/bin/app

USER appuser
ENV RUST_LOG=info

CMD ["app"]
