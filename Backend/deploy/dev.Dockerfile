# syntax=docker/dockerfile:1
# Local development image for compose.yaml in the repo root: a debug build, with the cargo registry and
# target folder kept in BuildKit caches so a code change does not rebuild every dependency.
# Production builds use deploy/Dockerfile.
FROM rust:1.99.0-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked -p medina-api -p medina-worker -p medina-cli \
    && mkdir -p /out \
    && cp target/debug/medina-api target/debug/medina-worker target/debug/medina /out/

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 medina
COPY --from=build /out/ /usr/local/bin/
USER medina
ENV API_BIND_ADDR=0.0.0.0:8080
EXPOSE 8080
CMD ["medina-api"]
