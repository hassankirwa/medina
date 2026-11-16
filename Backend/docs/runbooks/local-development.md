# Runbook: local development

- **Start or stop the DB:** `docker compose -f deploy/compose.dev.yml up -d --wait` / `down`. Add `-v` to `down` to wipe data.
- **Port 5433 is in use:** change the host port in `deploy/compose.dev.yml` and in `DATABASE_URL`.
- **`/health/ready` returns 503 with `schema: N pending migration(s)`:** run `cargo run -p medina-cli -- migrate run`.
- **`/health/ready` returns 503 with `database: unreachable`:** the DB is down or `DATABASE_URL` is wrong. The API keeps running and recovers once the DB comes back.
- **Inspect dead-lettered jobs:** `SELECT id, kind, attempts, last_error FROM jobs WHERE status = 'dead';`
