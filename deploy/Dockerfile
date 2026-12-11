# Akış Headless Sunucu Docker İmajı (N02)
# Kullanım:
#   docker build -f deploy/Dockerfile -t akis-headless .
#   docker run -d --name akis --user 1000:1000 \
#     -v /yol/config:/config -v /yol/downloads:/downloads \
#     -p 8463:8463 -p 6800:6800 akis-headless

FROM rust:1.88-slim AS builder
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p akis-cli

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 1000 akis \
 && mkdir -p /config /downloads \
 && chown -R akis:akis /config /downloads

COPY --from=builder /src/target/release/akis /usr/local/bin/akis

ENV AKIS_DATA=/config \
    AKIS_DOWNLOADS=/downloads \
    AKIS_LISTEN=0.0.0.0 \
    AKIS_PORT=8463 \
    AKIS_ARIA2=0 \
    AKIS_ARIA2_PORT=6800

VOLUME ["/config", "/downloads"]
EXPOSE 8463 6800
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/akis", "serve"]
