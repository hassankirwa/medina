# ADR 0001: Stack and workspace layout

Status: accepted (2026-11-16)

## Decision
- Rust 1.99.0 pinned in `rust-toolchain.toml`, edition 2024, `Cargo.lock` committed.
- Axum 0.8, Tokio 1.54, SQLx 0.9 (Postgres, rustls), utoipa 6 (OpenAPI 3.1), tracing with JSON logs, tower-http 0.7 (request ID, trace, timeout).
- PostgreSQL 17 for development and CI.
- rust_decimal 1.43 for exact amounts (added 2026-11-18, increment 2a.2). Its serde feature is off on purpose: domain types such as `PositiveAmount` parse and print decimals as strings, so a JSON number is never read through a float. SQLx's `rust_decimal` feature is switched on when the first `numeric` column is read (2a.6).
- A single Cargo workspace with `domain`, `application`, `infrastructure`, `api`, `worker`, `cli` and `tests/e2e`, following PRD §5–6.
- The backend lives in `Backend/` of the Medina monorepo (not a separate `medina-backend` repo), next to `Frontend/` and `KB/`.

## Consequences
Versions were chosen from crates.io on 2026-11-16 and verified by compiling and running the test suite. They are not copied from examples. Upgrades go through the lockfile and CI.
