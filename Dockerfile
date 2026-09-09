# Backend image. Built from the workspace root so the migration crate is available.
FROM rust:1.98-slim-trixie AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY migration ./migration
COPY src ./src
RUN cargo build --release --locked

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/ourtab-server /usr/local/bin/ourtab-server
ENV BIND_ADDR=0.0.0.0:3000
EXPOSE 3000
CMD ["ourtab-server"]
