# Medina backend

Rust modular monolith: Axum + Tokio + PostgreSQL (SQLx). Scope: [SCOPE.md](SCOPE.md). Status: [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md).

## Quick start

Prerequisites: [rustup](https://rustup.rs) (installs the toolchain pinned in `rust-toolchain.toml`) and Docker.

```bash
cd Backend
cp .env.example .env                                  # dev DB on :5433, Keycloak on :8180
docker compose -f deploy/compose.dev.yml up -d --wait # PostgreSQL 17 + Keycloak (realm `medina`)
cargo run -p medina-cli -- migrate run                # apply migrations
cargo run -p medina-cli -- dev seed                   # synthetic org, branches, invited dev users
cargo run -p medina-api                               # http://127.0.0.1:8080
cargo run -p medina-worker                            # background jobs (separate terminal)
```

Check it:

```bash
curl localhost:8080/health/live                 # {"status":"ok"}
curl localhost:8080/health/ready                # 200 ready, 503 when DB is down or migrations are pending
curl localhost:8080/api-docs/openapi.json       # generated OpenAPI 3.1
```

Sign in as a dev user and call the API (dev users and passwords: [runbook](docs/runbooks/local-development.md)):

```bash
TOKEN=$(curl -s -X POST http://localhost:8180/realms/medina/protocol/openid-connect/token \
  -d grant_type=password -d client_id=medina-dev-tools \
  -d username=agent.a@medina.test -d password=medina-dev-password | jq -r .access_token)
curl -s localhost:8080/api/v1/me -H "Authorization: Bearer $TOKEN" | jq
```

## Authentication and access

Keycloak signs people in. The API verifies Keycloak access tokens and decides access itself from roles, permissions and branch grants stored in Postgres. See [ADR 0004](docs/adr/0004-identity-strategy.md), [ADR 0005](docs/adr/0005-authorization-model.md) and the role/permission matrix in [docs/access_model.md](docs/access_model.md).

Onboarding a person: an administrator invites their email (`POST /api/v1/users`) with roles and branches, the person signs in through Keycloak, and their first sign-in with that verified email links the accounts. Bootstrap the first administrator with:

```bash
cargo run -p medina-cli -- org create --code MEDINA --name "Medina Remedies"
cargo run -p medina-cli -- user invite --org MEDINA --email you@example.com --name "You" --role system_admin --branches all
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
| `crates/infrastructure` | Postgres adapters, Keycloak/OIDC token verifier, config, logging |
| `crates/api` | HTTP routes, DTOs, error envelope, OpenAPI |
| `crates/worker` | Durable job runner (leases, heartbeat, retry, dead-letter) |
| `crates/cli` | `medina migrate`, `openapi`, `org create`, `user invite`, `dev seed` |
| `tests/e2e` | Database-backed integration tests |
| `migrations/` | Append-only SQL migrations |
| `deploy/keycloak` | Development Keycloak realm (clients, dev users, brute-force policy) |
| `docs/` | ADRs, business decisions, status, API spec, access model, runbooks |

## CLI

```bash
cargo run -p medina-cli -- migrate status
cargo run -p medina-cli -- migrate run
cargo run -p medina-cli -- openapi
```

Migrations run as a deploy step, never at API startup (PRD §16).
