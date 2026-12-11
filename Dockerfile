# syntax=docker/dockerfile:1
FROM rust:1.100-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY web ./web
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/app/target,sharing=locked \
    cargo build --locked --release --no-default-features --features web --bin s3ui-web \
    && cp target/release/s3ui-web /usr/local/bin/s3ui-web

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 s3ui \
    && useradd --uid 10001 --gid s3ui --no-create-home --shell /usr/sbin/nologin s3ui \
    && install -d -m 0700 -o s3ui -g s3ui /data
COPY --from=build /usr/local/bin/s3ui-web /usr/local/bin/s3ui-web
ENV S3UI_BIND=0.0.0.0:8080 S3UI_DATA_DIR=/data
USER s3ui:s3ui
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s CMD ["curl", "-fsS", "-H", "Host: localhost", "http://127.0.0.1:8080/healthz"]
ENTRYPOINT ["/usr/local/bin/s3ui-web"]
