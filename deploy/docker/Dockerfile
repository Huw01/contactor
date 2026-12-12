# syntax=docker/dockerfile:1
# Contactor: one image, one binary. Build context: the repo root.
#   docker build -f deploy/docker/Dockerfile -t contactor .
# The binary embeds the dashboard pages, API schema, replay fixture and vehicle registry.
# Runtime data (SQLite db, logs, optional .env) lives ONLY under /data (= $CONTACTOR_DATA_DIR). Mount it.

FROM rust:1.85-slim-bookworm AS build
WORKDIR /src/engine
COPY engine/Cargo.toml engine/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && echo '' > src/lib.rs \
    && cargo build --release --locked && rm -rf src target/release/deps/contactor* target/release/contactor*
COPY dashboard /src/dashboard
COPY vehicles /src/vehicles
COPY engine/src ./src
RUN find src -type f -exec touch {} +
RUN cargo build --release --locked && ./target/release/contactor --self-test

FROM debian:bookworm-slim AS runtime
# ca-certificates: Open-Meteo weather lookups go over HTTPS (rustls). Not needed with CONTACTOR_OFFLINE=1.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home --shell /usr/sbin/nologin contactor \
    && install -d -o 10001 -g 10001 -m 0700 /data
COPY --from=build /src/engine/target/release/contactor /usr/local/bin/contactor
ENV CONTACTOR_DATA_DIR=/data CONTACTOR_IN_CONTAINER=1
VOLUME ["/data"]
USER 10001:10001
EXPOSE 8767
ENTRYPOINT ["/usr/local/bin/contactor"]
# Dashboard by default. 0.0.0.0 is accepted only because CONTACTOR_IN_CONTAINER=1; publish it on 127.0.0.1 only.
# Engine: override with --follow (or --init, --replay-db, --self-test).
CMD ["serve", "--host", "0.0.0.0", "--mode", "auto", "--port", "8767"]
