#!/usr/bin/env bash
# Runs the same checks as CI. Requires DATABASE_URL pointing at a Postgres server
# (sqlx::test creates and drops an isolated database per test).
set -euo pipefail
cd "$(dirname "$0")/.."

: "${DATABASE_URL:?DATABASE_URL must be set; database tests are never skipped}"

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -q -p medina-cli -- migrate run
cargo test --workspace
cargo run -q -p medina-cli -- openapi > /tmp/medina-openapi.json
diff -u docs/api/openapi.json /tmp/medina-openapi.json \
  || { echo "docs/api/openapi.json is stale: run scripts/openapi.sh"; exit 1; }
echo "all checks passed"
