# Build context: Backend/   e.g. docker build -f deploy/Dockerfile -t medina-backend .
FROM rust:1.99.0-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p medina-api -p medina-worker -p medina-cli

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 medina
COPY --from=build /src/target/release/medina-api /src/target/release/medina-worker /src/target/release/medina /usr/local/bin/
USER medina
ENV API_BIND_ADDR=0.0.0.0:8080 LOG_FORMAT=json
EXPOSE 8080
# Run `medina migrate run` as a separate deploy step; the API never migrates on startup.
CMD ["medina-api"]
