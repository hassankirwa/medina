# ADR 0002: Runtime-checked SQL for now

Status: accepted (2026-11-16)

## Context
SQLx offers compile-time checked `query!` macros. These need a live database or committed `.sqlx` offline metadata at build time.

## Decision
Use runtime `sqlx::query`/`query_as`/`query_scalar` with explicit binds. Correctness comes from database-backed tests in `tests/e2e`, which CI always runs against real Postgres.

## Revisit
When repository code grows in increments 2–3, consider switching to `query!` with `cargo sqlx prepare` and a CI check that `.sqlx` is current.
