# Implementation status

Current increment: 0 (foundation), complete; CI green on PR #1

Workflow delivered: a developer starts Postgres, runs migrations, API and worker, checks health and readiness, views the generated OpenAPI, and runs the CI checks locally.

Migrations added:
- `20261116000001_platform_jobs.sql`: durable jobs table (ADR 0003)

Endpoints/use cases implemented:
- `GET /health/live`: process liveness
- `GET /health/ready`: DB reachable and all migrations applied; 503 otherwise, with no credentials or SQL in the body
- `GET /api-docs/openapi.json`: generated OpenAPI 3.1 (committed copy in `docs/api/openapi.json`)
- Error envelope `{code, message, request_id, details}`; `x-request-id` assigned or propagated on every response
- Worker: job runner with lease, heartbeat, fencing, retry backoff and dead-letter; graceful shutdown on SIGTERM/Ctrl-C
- CLI: `medina migrate run|status`, `medina openapi`

Tests/checks actually run and results (2026-11-16, macOS, Postgres 17):
- `./scripts/check.sh` against Docker Postgres (port 5433): all passed
  - fmt and clippy `-D warnings`: clean
  - 29 tests: 5 domain, 6 config, 7 HTTP/health, 11 job queue (including 8 concurrent workers claiming 40 jobs with no duplicates, lease reclaim and fencing, heartbeat takeover)
  - OpenAPI drift check: no drift
- Same test suite against Homebrew Postgres 17 (port 5432): all passed
- `cargo audit`: clean, with one documented lockfile-only ignore (`.cargo/audit.toml`)
- Manual smoke test of the real binaries: migrate, API health/ready/404, worker dead-lettered an unknown job kind, both exited 0 on SIGTERM
- GitHub Actions on PR #1: `check` passed (3m02s), `audit` passed (19s)

Evidence/demo commands: see [../README.md](../README.md) quick start.

Business decisions still required: see [BUSINESS_DECISIONS.md](BUSINESS_DECISIONS.md). BD-14 (identity strategy, ADR 0004 proposed) is needed before increment 1. BD-01 (base units) and BD-07 (costing) are recorded as open and do not affect increment 0.

Known limitations:
- No synthetic seed yet: there are no business tables to seed until increment 1 (organizations, branches, users).
- No job kinds are registered yet. Every enqueued job is dead-lettered until handlers exist.
- No operator command to list or requeue dead jobs (planned with increment 11 monitoring).
- No metrics endpoint yet; structured logs only.
- Performance targets (PRD §16) not yet measured.

Next increment and dependencies: increment 1 (organization, identity and access). It needs BD-14 confirmed (or ADR 0004 accepted as proposed).
