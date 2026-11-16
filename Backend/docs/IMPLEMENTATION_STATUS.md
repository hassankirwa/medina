# Implementation status

Current increment: 1 (organization, identity and access), complete locally. Increment 0 is complete with CI green on PR #1.

## Increment 1: organization, identity and access

**Workflow delivered:** a person signs in through Keycloak. The API verifies the access token, links the Keycloak account to a Medina invitation on first sign-in (verified email only), and returns their organization, roles, permissions and accessible branches. They select a working branch, which the server validates. Administrators create branches and locations, invite users with roles and branch scope, change access, suspend or reactivate members, and revoke sessions. Every change is audited.

**Decisions:** Keycloak via OIDC (ADR 0004, BD-14 decided). Authorization model with roles, permissions and separately granted branch scope (ADR 0005). Role/permission matrix: [access_model.md](access_model.md).

**Migration added:** `20261116000002_identity_organization.sql` adds organizations, branches, locations, permissions, roles, role_permissions, users, memberships, membership_roles, branch_grants, revoked_sessions, audit_events (append-only by trigger) and idempotency_records. It seeds 41 permissions, 11 system roles and 66 role grants. See the [data dictionary](data_dictionary.md).

**Invariants enforced:**
- Every branch, location, grant and working branch reference is kept inside one organization by composite `(organization_id, id)` foreign keys, not only by application filters.
- One main warehouse per organization (partial unique index).
- No administrator bypass: `system_admin` has no stock, sales or pricing permission (tested).
- Users cannot change their own access or status. The organization always keeps one active user administrator, and concurrent demotions are serialized (tested with racing requests).
- Access is read from the database on each request, so revocation, suspension and grant changes apply on the next request.
- Audit events cannot be updated, deleted or truncated (trigger, tested).
- Creates and action commands require `Idempotency-Key`. A replay returns the stored result, a changed payload or a different user reusing the key gets `409 IDEMPOTENCY_CONFLICT`, and 8 concurrent identical requests create one branch (tested).
- Edits require `expected_version` (`409 VERSION_CONFLICT`).

**Endpoints (all under `/api/v1`, documented in `docs/api/openapi.json`):**

| Endpoint | Permission |
| --- | --- |
| `GET /me`, `GET /me/branches`, `PUT /me/working-branch`, `POST /me/sign-out` | any active member |
| `GET /branches`, `GET /branches/{id}`, `GET /branches/{id}/locations` | any member; scoped to their branches unless `organization.branch.manage` |
| `POST /branches`, `PATCH /branches/{id}`, `POST /branches/{id}/locations` | `organization.branch.manage` |
| `GET /roles`, `GET /users`, `GET /users/{id}` | `identity.user.read` |
| `POST /users`, `PUT /users/{id}/access`, `POST /users/{id}/suspend`, `POST /users/{id}/reactivate` | `identity.user.manage` |
| `POST /users/{id}/revoke-sessions` | `identity.session.revoke` |
| `GET /audit-events` | `audit.read` |

Errors now use UPPER_SNAKE codes (`UNAUTHENTICATED`, `ACCOUNT_NOT_PROVISIONED`, `ACCOUNT_DISABLED`, `FORBIDDEN`, `NOT_FOUND`, `VALIDATION_FAILED` with field details, `DUPLICATE_CODE`, `MAIN_WAREHOUSE_EXISTS`, `ALREADY_MEMBER`, `VERSION_CONFLICT`, `IDEMPOTENCY_CONFLICT`, `INVALID_STATE`, `INTERNAL`). The previous `not_found` code became `NOT_FOUND`. `/health/ready` adds an `identity_provider` check (signing keys loaded).

**CLI:** `medina org create`, `medina user invite` (bootstrap the first administrator), and `medina dev seed`, which refuses to run unless `APP_ENV=development`. All CLI writes are audited as `operator_cli`.

**Dev environment:** `deploy/compose.dev.yml` now also runs Keycloak 26.8.0 on :8180 and imports realm `medina` with clients `medina-web` (PKCE), `medina-api` (audience) and `medina-dev-tools` (dev-only password grant). The realm has brute-force lockout, a password policy, and 7 synthetic users.

## Tests/checks actually run (2026-11-16, Apple M1 Pro, macOS 26.7.3, Postgres 17 in Docker)

- `./scripts/check.sh`: **all passed.** fmt clean, clippy `-D warnings` clean, migrations applied, **88 tests passed**, no OpenAPI drift.
  - Unit: domain 17 (permission scope checks, codes), application 8 (revocation cutoff, input validation), infrastructure 10 (config, including https-outside-development).
  - `tests/e2e/auth.rs` (12): forged signature, wrong issuer/audience, expired, future `iat`, missing `iat`, ID token, unknown `kid`, HS256 algorithm confusion and `alg: none` all return 401. Not-provisioned identities get 403. An invitation is claimed only with a verified email, is bound to the subject afterwards and cannot be taken over. Sign-out rejects the session including refreshed tokens. Admin revocation works. A disabled user is rejected. A multi-organization user must select an organization. The remote JWKS path is tested against a local HTTP server: an encryption key is ignored, key rotation is picked up, refresh is rate-limited, and an unreachable IdP fails closed.
  - `tests/e2e/access.rs` (9): workspace contents. Working-branch validation (403 same organization, 404 other organization, 409 inactive). A removed grant clears the working branch. Branch reads by guessed ID return 404. Every admin endpoint returns 404 for another organization's IDs. A cross-organization grant is refused by both the API and the database. Permissions gate admin endpoints.
  - `tests/e2e/admin.rs` (14): branch lifecycle and validation, locations kept inside their branch, idempotent invite (replay, conflict, missing key), concurrent same-key creates, per-user keys, versioned and audited access changes, no self-change, racing admin demotions, suspend/reactivate, pagination, roles catalogue, permission catalogue equals code, admin holds no stock permission, audit append-only.
  - Increment 0 suites unchanged and passing (health 7, jobs 11).
- `cargo audit`: no vulnerabilities across 283 crates (existing documented ignore unchanged).
- **Migration upgrade:** `medina migrate run` on the existing dev database at schema version 1 applied version 2 cleanly. Every e2e test also migrates an empty database.
- **Manual smoke test against real Keycloak 26.8.0** (API binary, `APP_ENV=development`):
  - Readiness reported `identity_provider: signing keys loaded`. One key was loaded; Keycloak's RSA-OAEP encryption key was skipped.
  - Agent `/me` showed role `telesales_agent`, branch `BR-A` and its 7 branch permissions.
  - A Keycloak user without an invitation got 403 `ACCOUNT_NOT_PROVISIONED`. No token got 401. The agent calling `/users` got 403. Selecting the ungranted `BR-B` got 403.
  - Sign-out returned 204, reusing the token then got 401, and a fresh sign-in got 200.
  - First sign-ins linked `admin` and `agent.a`.
  - The JSON logs contained no tokens or passwords.
  - `medina dev seed` was refused with `APP_ENV=production` and is idempotent on re-run.

## Business decisions still required

See [BUSINESS_DECISIONS.md](BUSINESS_DECISIONS.md). New: BD-16 (who holds sensitive approvals; until decided, nobody can perform them), BD-17 (production Keycloak operation and staff MFA policy), BD-18 (real branch list), BD-19 (initial users and administrators). BD-01 and BD-07 remain open and block increment 3 opening stock only.

## Known limitations

- Roles are per membership, not per branch: a user's roles apply at every branch in their scope (ADR 0005).
- Location-level scope is not modelled; branch scope covers all of a branch's locations.
- `revoked_sessions` rows are never pruned yet; a worker job is needed (rows are tiny and expire after 30 days).
- Disabling a user globally has no API. Suspension is per organization; global disable is SQL-only for now.
- Worker service identities are not implemented (no worker job acts on business data yet).
- Idempotency records are kept indefinitely; a retention policy is needed before high-volume commands arrive.
- No metrics endpoint yet; structured logs only. Performance targets (PRD §16) not yet measured.
- The Keycloak login theme for the "Centered Medina Remedies Sign-In" design is not built.
- No synthetic seed beyond `dev seed` (organization, 3 branches, 4 locations, 6 invited users).

## Medina roles (after increment 1)

Migration `20261116000003_medina_roles.sql` adds Medina's team roles (BD-25): `sales_clerk`, `receiving_clerk`, `receiving_verifier`, `branch_manager` (head of branch), `director`, and `finance_officer`, which replaces `accounts_user`. It also adds permission `procurement.po.read` and assigns every previously unassigned approval (BD-16). That gives 16 roles, 42 permissions and 121 grants.

- `scripts/access_model.py` regenerates the matrix in `docs/access_model.md` from the database.
- Dev users added: `head.a@`, `head.main@`, `director@medina.test`.
- `./scripts/check.sh` passed with **91 tests**. The 3 new ones check that recorders never hold the matching approval, that a head of branch's approvals are limited to their branch, and that the director reads everything but cannot administer users.

## Design decisions recorded after increment 1 (docs only)

- ADR 0006 (accepted): local-first operation, with one node per site including main, and sync to a cloud hub.
- ADR 0007 (proposed): governed settings with comments and maker–checker approval. To be built before increment 4.
- ADR 0008 (accepted): replenishment and purchasing policy, designed in [planning_design.md](planning_design.md).
- Increment 3 must keep daily available-stock history; increment 5 must record lost demand. Both are needed by planning.

## Next increment and dependencies

Increment 2 (catalogue and migration staging). It needs the legacy stock report file for staging tests; BD-02 must be decided before a live catalogue, but not for development.
