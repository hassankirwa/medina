# Medina backend

Rust modular monolith: Axum + Tokio + PostgreSQL (SQLx). Scope: [SCOPE.md](SCOPE.md). Status: [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md).

## Quick start

Prerequisites: [rustup](https://rustup.rs) (installs the toolchain pinned in `rust-toolchain.toml`) and Docker.

```bash
cd Backend
cp .env.example .env                                  # dev DB on localhost:5433
docker compose -f deploy/compose.dev.yml up -d --wait # start PostgreSQL 17
cargo run -p medina-cli -- migrate run                # apply migrations
cargo run -p medina-api                               # http://127.0.0.1:8080
cargo run -p medina-worker                            # background jobs (separate terminal)
```

Check it:

```bash
curl localhost:8080/health/live                 # {"status":"ok"}
curl localhost:8080/health/ready                # 200 ready, 503 when DB is down or migrations are pending
curl localhost:8080/api-docs/openapi.json       # generated OpenAPI 3.1
```

## Checks (same as CI)

```bash
DATABASE_URL=postgres://medina:medina_dev_only@localhost:5433/medina_dev ./scripts/check.sh
```

This runs fmt, clippy (`-D warnings`), migrations, all tests and an OpenAPI drift check. Database tests use `#[sqlx::test]`, which creates and drops a database per test. They **fail** rather than skip when `DATABASE_URL` is unset. After changing endpoints, run `./scripts/openapi.sh` and commit `docs/api/openapi.json`.

## Layout

| Path | Role |
| --- | --- |
| `crates/domain` | Business types and pure rules. No I/O |
| `crates/application` | Use cases, ports (traits), transaction boundaries |
| `crates/infrastructure` | Postgres adapters, config, logging |
| `crates/api` | HTTP routes, DTOs, error envelope, OpenAPI |
| `crates/worker` | Durable job runner (leases, heartbeat, retry, dead-letter) |
| `crates/cli` | `medina migrate run\|status`, `medina openapi` |
| `tests/e2e` | Database-backed integration tests |
| `migrations/` | Append-only SQL migrations |
| `docs/` | ADRs, business decisions, status, API spec, runbooks |

## CLI

```bash
cargo run -p medina-cli -- migrate status
cargo run -p medina-cli -- migrate run
cargo run -p medina-cli -- openapi
```

Migrations run as a deploy step, never at API startup (PRD §16).
