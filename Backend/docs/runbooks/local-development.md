# Runbook: local development

- **Start or stop Postgres and Keycloak:** `docker compose -f deploy/compose.dev.yml up -d --wait` / `down`. Add `-v` to `down` to wipe data, including Keycloak's imported realm.
- **Keycloak admin console:** http://localhost:8180/admin (`admin` / `admin_dev_only`), realm `medina`. Realm changes made in the console are lost on `down -v`; put lasting ones in `deploy/keycloak/medina-realm.json`. The realm is imported only when it does not already exist.
- **Medina login theme:** Keycloak serves `deploy/keycloak/themes/medina` (mounted by `compose.dev.yml`; `start-dev` disables theme caching, so edits show on reload). The realm JSON sets it as the login theme, but a Keycloak whose realm was imported before that change keeps the default theme. Set it once with:
  ```bash
  docker exec medina-dev-keycloak-1 sh -c '/opt/keycloak/bin/kcadm.sh config credentials --server http://localhost:8080 --realm master --user admin --password admin_dev_only && /opt/keycloak/bin/kcadm.sh update realms/medina -s loginTheme=medina'
  ```
  (or wipe and re-import with `down -v`). After pulling a `compose.dev.yml` change, run `up -d` again so the theme mount is added.
- **Dev users:** `admin@`, `agent.a@`, `supervisor@`, `warehouse@`, `branch.b@`, `auditor@`, `head.a@`, `head.main@`, `director@`, `outsider@medina.test`, all with password `medina-dev-password`. `outsider` has no Medina access (shows `ACCOUNT_NOT_PROVISIONED`). Run `APP_ENV=development cargo run -p medina-cli -- dev seed` to create the matching Medina organization, branches and invitations.
- **Get a token for curl** (dev realm only):
  ```bash
  TOKEN=$(curl -s -X POST http://localhost:8180/realms/medina/protocol/openid-connect/token \
    -d grant_type=password -d client_id=medina-dev-tools \
    -d username=admin@medina.test -d password=medina-dev-password | jq -r .access_token)
  curl -s localhost:8080/api/v1/me -H "Authorization: Bearer $TOKEN" | jq
  ```
- **`401 UNAUTHENTICATED` with a fresh token:** check `OIDC_ISSUER_URL` matches the token's `iss` exactly (`http://localhost:8180/realms/medina`). Keycloak fixes it with `KC_HOSTNAME`.
- **`403 ACCOUNT_NOT_PROVISIONED`:** the Keycloak user has no Medina invitation, or their Keycloak email is not verified or does not match the invited email.
- **`/health/ready` reports `identity_provider: signing keys unavailable`:** Keycloak is down or `OIDC_JWKS_URL` is wrong. Every authenticated request fails closed until keys load.
- **Locked out after failed logins:** Keycloak brute-force protection. Unlock in the admin console under Users → the user → "Brute force" or wait (up to 15 min).
- **Port 5433 is in use:** change the host port in `deploy/compose.dev.yml` and in `DATABASE_URL`.
- **`/health/ready` returns 503 with `schema: N pending migration(s)`:** run `cargo run -p medina-cli -- migrate run`.
- **`/health/ready` returns 503 with `database: unreachable`:** the DB is down or `DATABASE_URL` is wrong. The API keeps running and recovers once the DB comes back.
- **Inspect dead-lettered jobs:** `SELECT id, kind, attempts, last_error FROM jobs WHERE status = 'dead';`
- **Windows: `aws-lc-sys` build fails with "NASM command not found":** NASM is installed but not on the shell's `PATH` (Git Bash/UCRT64 does not always inherit it). Add it for the session with `export PATH="$PATH:/c/Program Files/NASM"`, or set `AWS_LC_SYS_PREBUILT_NASM=1` to use aws-lc's prebuilt objects.
- **Windows: `check.sh` says `docs/api/openapi.json is stale` with no API change:** Git checked the file out with CRLF line endings (`core.autocrlf=true`) and the generator writes LF. Confirm with `diff <(tr -d '\r' < docs/api/openapi.json) <(tr -d '\r' < /tmp/medina-openapi.json)`; empty output means no real drift.
- **Windows: API fails to start with `os error 10013` on 127.0.0.1:8080:** the port is reserved by Windows. Set `API_BIND_ADDR=127.0.0.1:8081`, or check `netsh int ipv4 show excludedportrange protocol=tcp`.
