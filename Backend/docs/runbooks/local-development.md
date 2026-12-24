# Runbook: local development

- **Start or stop Postgres and Keycloak:** `docker compose -f deploy/compose.dev.yml up -d --wait` / `down`. Add `-v` to `down` to wipe data, including Keycloak's imported realm.
- **Keycloak admin console:** http://localhost:8180/admin (`admin` / `admin_dev_only`), realm `medina`. Realm changes made in the console are lost on `down -v`; put lasting ones in `deploy/keycloak/medina-realm.json`. The realm is imported only when it does not already exist.
- **Medina login theme:** Keycloak serves `deploy/keycloak/themes/medina` (mounted by `compose.dev.yml`; `start-dev` disables theme caching, so edits show on reload). The realm JSON sets it as the login theme, but a Keycloak whose realm was imported before that change keeps the default theme. Set it once with:
  ```bash
  docker exec medina-dev-keycloak-1 sh -c '/opt/keycloak/bin/kcadm.sh config credentials --server http://localhost:8080 --realm master --user admin --password admin_dev_only && /opt/keycloak/bin/kcadm.sh update realms/medina -s loginTheme=medina'
  ```
  (or wipe and re-import with `down -v`). After pulling a `compose.dev.yml` change, run `up -d` again so the theme mount is added.
- **Dev users:** `admin@`, `admin2@`, `agent.a@`, `supervisor@`, `warehouse@`, `warehouse.a@`, `branch.b@`, `auditor@`, `head.a@`, `head.main@`, `director@`, `finance@`, `buyer@`, `receiving@`, `verifier@`, `outsider@medina.test`, all with password `medina-dev-password`. `outsider` has no Medina access (shows `ACCOUNT_NOT_PROVISIONED`). Run `APP_ENV=development cargo run -p medina-cli -- dev seed` to create the matching Medina organization, branches and invitations. Both admins are system admins and super admins (`super_admin`, BD-40, BD-46): every module, but never approving their own work, which is why there are two. There is no catalogue steward role any more (BD-46): `buyer@`, `warehouse@` and the heads of branch draft catalogue records and stage imports; `head.main@` and `head.a@` approve them. The seed never changes a user that already exists: on an older dev database, migration `20261210000001` moves former steward holders (admins to super admin, others to procurement officer), or reset the database. Roles, passwords and click-by-click tests for every user: [docs/testing/TESTING_GUIDE.md](../../../docs/testing/TESTING_GUIDE.md).
- **Branches:** `dev seed` creates eleven, named after the real towns and marked "(dev)". Stock, staff and customers are only at Nairobi (`MAIN`), Kakamega (`BR-A`) and Mombasa (`BR-B`). A real organization gets its branches from a file instead (columns `code,name,kind`):
  ```bash
  cargo run -p medina-cli -- org import-branches --org MEDINA --file deploy/branches/medina.csv
  ```
  It creates each branch with one location to hold stock, and leaves branches already there as they are, so it is safe to run again. Check the codes first: they cannot change later. Do not run it on a database that has had `dev seed`, where Kakamega and Mombasa already exist as `BR-A` and `BR-B` and would appear twice.
- **Prototype data:** the same `dev seed` also adds the walkthrough's synthetic data (`crates/cli/src/prototype.rs`): four approved products (Synthamox, Paratestamol, Ibusynth, Synthetic Syringe 5 ml), two synthetic suppliers (`SYN-SUP-01`, `SYN-SUP-02`) and six purchase orders:
- **UAT staff and medicines:** `cargo run -p medina-cli -- dev uat-users` runs `dev seed`, names the branches after the towns their sample customers and routes are in (BR-A Mombasa, BR-B Kisumu), drops "(dev)" and "(demo)" from the company, store, route, customer and contact names, and invites 22 fictional staff (`crates/cli/src/uat_users.rs`): head office (managing director `margaret.wairimu@`, finance, sales supervisor, procurement, auditor, two admins) and a branch manager, warehouse operator, receiving clerk, quality verifier and telesales agent at each of Nairobi (MAIN), Mombasa (BR-A) and Kisumu (BR-B), all `@medinaremedies.test`. Their Keycloak accounts are in the realm file; on a Keycloak that imported the realm earlier, run `./scripts/uat-keycloak-users.sh`. `dev uat-seed` does the same, then adds 50 real medicines as sold in Kenya (`crates/cli/src/uat_seed.rs`), recorded as the UAT staff's work: brand, composition, pack, storage and prescription status from the MYDAWA online pharmacy, and the PPB registration number where the Board's public register lists that brand and strength (the rest are left empty). Supplier, lots, quantities and prices are TEST values. Stock is at `MAIN` (five in quarantine) and, for 25 of them, `BR-A`. Safe to re-run. Passwords and a demo walkthrough: [docs/testing/UAT_README.md](../../../docs/testing/UAT_README.md).
  - two received and released: MAIN.WH and BR-A.STORE now have sellable stock, and one box at MAIN is held as damaged;
  - one partly received, its delivery in quarantine awaiting release (the verifier's queue);
  - one issued and waiting for goods, one awaiting the director's approval, one draft;
  - pricing settings in force (proposed by `finance@`, approved by `director@`). No selling prices or transfers are seeded: create them in the app (see the testing guide).
  - document details in force (Settings → Documents; proposed by `admin@`, approved by `admin2@`): the Medina logo (`crates/cli/assets/medina-logo.png`), Medina Remedies' address (Along ICD Road, opposite Hifadhi House, Nairobi), phones `+254 724 553 242 / +254 735 409 421`, `info@medinaremedies.co.ke`, no website yet, brand colour `#3957a6` (the logo's blue) and the watermark on, so purchase order and branded invoice PDFs come out branded.

  Each step is taken as the dev user whose job it is: `buyer@` drafts catalogue records and `head.main@` approves them; `buyer@` orders and `director@` approves; `receiving@` receives and `verifier@` releases. Every step has a fixed idempotency key, so running the seed again changes nothing. Search as `agent.a@` with `branch_id` of BR-A, or as `warehouse@` with MAIN, to see the stock.
- **New dev users after a realm change:** Keycloak imports the realm only when it does not exist. To add one user and leave everyone else signed in as they are (example: `warehouse.a@`, added 2026-12-16), create it, then run `dev seed` for its Medina invitation:
  ```bash
  docker exec medina-dev-keycloak-1 sh -c '
    k=/opt/keycloak/bin/kcadm.sh; u=warehouse.a@medina.test
    $k config credentials --server http://localhost:8080 --realm master --user admin --password admin_dev_only &&
    $k create users -r medina -s username=$u -s email=$u -s emailVerified=true -s enabled=true -s firstName=Dev -s "lastName=Warehouse A" &&
    $k set-password -r medina --username $u --new-password medina-dev-password'
  ```
  To pick up every change in `medina-realm.json` without wiping Postgres, recreate only Keycloak's data:
  ```bash
  docker compose -f deploy/compose.dev.yml rm -sf keycloak
  docker volume rm medina-dev_medina-keycloak
  docker compose -f deploy/compose.dev.yml up -d --wait keycloak
  ```
  Keycloak gives every user a new ID, and Medina links a user to the ID they first signed in with, so users who had signed in before now get `ACCOUNT_NOT_PROVISIONED`. Unlink them (dev database only) and they link again on their next sign-in:
  ```bash
  docker exec medina-dev-postgres-1 psql -U medina -d medina_dev -c \
    "UPDATE users SET status = 'invited', idp_issuer = NULL, idp_subject = NULL, linked_at = NULL
     WHERE status = 'active' AND email LIKE '%@medina.test'"
  ```
- **Get a token for curl** (dev realm only):
  ```bash
  TOKEN=$(curl -s -X POST http://localhost:8180/realms/medina/protocol/openid-connect/token \
    -d grant_type=password -d client_id=medina-dev-tools \
    -d username=admin@medina.test -d password=medina-dev-password | jq -r .access_token)
  curl -s localhost:8080/api/v1/me -H "Authorization: Bearer $TOKEN" | jq
  ```
- **Email (Mailpit):** `compose.dev.yml` runs Mailpit, which catches every email the API sends (purchase orders emailed with their PDF); nothing leaves the machine. Start it with `docker compose -f deploy/compose.dev.yml up -d mailpit`; read the emails at http://localhost:8025 (or `curl -s localhost:8025/api/v1/messages`). If another Mailpit already holds 1025/8025, start this one with `MAILPIT_SMTP_PORT=1026 MAILPIT_UI_PORT=8026` and set `SMTP_PORT=1026`. The API sends through `SMTP_HOST`/`SMTP_PORT` (`.env`: `localhost`/`1025`, `SMTP_TLS=none`, `MAIL_FROM`); with `SMTP_HOST` unset, email is disabled and the Email screen says so. Outside `APP_ENV=development`, `SMTP_TLS` (`starttls` or `tls`) and `MAIL_FROM` are required and plain SMTP is refused; `SMTP_USERNAME` and `SMTP_PASSWORD` go together and the password is never logged.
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
