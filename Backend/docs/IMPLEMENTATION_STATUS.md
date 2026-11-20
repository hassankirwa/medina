# Implementation status

Current increment: **2 (catalogue and migration staging), in progress; slice 2a complete on `braison`, PR to `main` next; 2b next.** Increment 1 is complete locally. Increment 0 is complete with CI green on PR #1.

## Work log
One row per work session (AGENTS.md). Step IDs refer to the plan files linked below.

| Date | Author | Time worked | Steps | What changed | Checks |
| --- | --- | --- | --- | --- | --- |
| 2026-11-18 | Braison (`notbraison`) | planning session, ended ~13:45 EAT | 2a.0 | Read the KB and increment 1 code. Wrote the increment 2 plan (slices 2a–2d) in `docs/braison/`, this status entry and the work-log rule in AGENTS.md. No code. | None needed (docs only) |
| 2026-11-18 | Braison (`notbraison`) | short session, ~14:00 EAT | 2a.1 | Q1–Q5 accepted as proposed and recorded in ADR 0009. `planning_design.md` §15 states what planning relies on from the catalogue. 2a plan and tracker updated. No code. | None needed (docs only) |
| 2026-11-18 | Braison (`notbraison`) | afternoon session (duration not tracked) | 2a.2 | Added `rust_decimal` 1.43 (serde off) and `medina_domain::shared::amount::PositiveAmount` (exact, normalized, ≤6 decimals, ≤12 integer digits, string-only JSON) with 8 unit tests; `From<AmountError> for AppError`; ADR 0001 note; Windows notes in the local-development runbook. | `check.sh` on Windows 11 (Postgres 17 in Docker, `AWS_LC_SYS_PREBUILT_NASM=1`): fmt and clippy clean, migrations applied, **99 tests passed** (100 after the review fixes). OpenAPI step reported drift that is CRLF line endings only (identical once carriage returns are ignored; API unchanged vs `main`). |
| 2026-11-18 | Braison (`notbraison`) | review (duration not tracked) | 2a.2 review | Restored LF line endings in this file (the 2a.2 commit had stored it as CRLF). Trailing zeros are stripped before parsing so `1.` followed by 30 zeros is read as 1 instead of malformed; test added. Unit test for `From<AmountError> for AppError`. | `check.sh`: fmt and clippy clean, **100 tests passed**, OpenAPI step again differs only by carriage returns. |
| 2026-11-18 | Braison (`notbraison`) | session (duration not tracked) | 2a.3 | Catalogue domain module `medina_domain::catalogue` (lifecycle, strength, classification, naming, identity) and six typed IDs, with 30 unit tests. Four-eyes rule tightened to "approver is not a maker" (drafter, editors, submitter); ADR 0009 updated. No migration, store or endpoint yet. | `check.sh`: fmt and clippy clean, **130 tests passed**; OpenAPI step differs only by carriage returns. |
| 2026-11-18 | Braison (`notbraison`) | review (duration not tracked) | 2a.3 review | Fixed: a medicine sent with device attributes now gets the right field in its error; `StockCode::from_sequence` capped at 18 digits so every code it makes can be parsed back and fits a bigint; `review()` refuses an approval when no makers are passed (`MakersUnknown`) instead of silently skipping four-eyes. Tests added for each. | `check.sh`: fmt and clippy clean, **131 tests passed**; OpenAPI step differs only by carriage returns. |
| 2026-11-18 | Braison (`notbraison`) | session (duration not tracked) | 2a.4 | Migration `20261118000001_catalogue_core.sql`: six catalogue tables, `formulation_ingredients`, `catalogue_reviews` (append-only), `catalogue_duplicate_flags`; enums mirroring the domain; `exact_amount` domain; triggers freezing approved identity and requiring approved parents; stock-code sequence. 11 schema tests (`catalogue_schema.rs`). `build.rs` in `infrastructure` and `tests/e2e` so new migrations trigger a rebuild (they were silently missing locally). Data dictionary updated. | Migration applied to the dev DB. `check.sh`: fmt and clippy clean, **142 tests passed**; OpenAPI step differs only by carriage returns. One earlier run failed `jobs::heartbeat_extends_lease_and_detects_takeover` (timing-based, pre-existing; passed 5/5 alone and on rerun). |
| 2026-11-18 | Braison (`notbraison`) | review (duration not tracked) | 2a.4 review | New migration `20261118000002_catalogue_guards.sql` (the committed one is not edited): status may only move along the lifecycle and every record starts as a draft (an approved record could be set back to draft and its identity rewritten); ingredient-row guard locks the formulation (`FOR SHARE`) so it cannot race a submit; review rows must describe a real transition; three FK indexes. 3 tests, including a lock-based race test shown to fail without the lock. Noted for 2a.6: makers must include every editor from audit events. | Migration applied to the dev DB. `check.sh`: fmt and clippy clean, **145 tests passed**; OpenAPI step differs only by carriage returns. One earlier run hit "can't find crate" build errors from a concurrent Cargo build; clean on rerun. |
| 2026-11-18 | Braison (`notbraison`) | implementation (duration not tracked) | 2a.5 | Application catalogue module: `CatalogueStore` port (create/update draft, review, get, list, duplicate flags) and use cases with permission checks, visibility by status, field-precise input validation, and `decide_review` for the store to apply under lock (four-eyes, complete record, approved parents, no blocking duplicate flags). New `AppError::SelfApproval` / `Precondition` mapped to `SELF_APPROVAL`, `INCOMPLETE_RECORD`, `DUPLICATE_UNRESOLVED`. Domain: `CatalogueEntity`, `DuplicateResolution`, `DuplicateFlagId`, `sku_label`. 17 unit tests; schema vocabulary test covers the two new enums. | fmt and clippy clean, **162 tests passed**. First `check.sh` run hit the known flaky `jobs::heartbeat_extends_lease_and_detects_takeover`; passed on rerun. OpenAPI differs only by carriage returns. |
| 2026-11-18 | Braison (`notbraison`) | review (duration not tracked) | 2a.5 review | Five findings fixed. (1) A maker could clear their own record's duplicate flag as `not_duplicate`: added `decide_resolution`, which the store applies with the flagged record's makers (`SELF_APPROVAL`). (2) It was not defined which side of a flag blocks approval: now only flags raised on the record, so confirming B as a copy of A cannot block A. (3) Formulation labels would follow ingredient ID order: drafts carry `label_order`; 2a.6 must persist it. (4) A product's brand could belong to another manufacturer: contract added for 2a.6. (5) Explicit permission check for duplicate flags. 7 new unit tests, including use cases against a fake store (permissions, hidden records, status filters); test-only `Principal::for_tests`. | fmt and clippy clean, **169 tests passed** on the second run. The first `check.sh` run hit the flaky `jobs::heartbeat_extends_lease_and_detects_takeover` again (2 of the last 3 runs). OpenAPI differs only by carriage returns. |
| 2026-11-18 | Braison (`notbraison`) | implementation (duration not tracked) | 2a.6 | Postgres catalogue store (`postgres/catalogue.rs`): create/edit drafts, review steps, get/list, duplicate flags, each one transaction with row lock, audit event and idempotency. Rules come from the application (`ensure_draft`, `decide_review`, `decide_resolution`). Makers include every creator, editor and submitter from audit events. Labels are built from parent names and rebuilt at approval. Flags are raised on the new or edited record, and stale ones are dropped on edit. Migration `20261118000003_catalogue_store.sql`: ingredient `position`, `products.name`, and a brand/manufacturer trigger. Records are now (de)serializable for audit and idempotent replay. Schema test updated for `products.name`. 11 Postgres store tests and 3 unit tests; two mutation checks fail as expected. | Migration applied to the dev DB. fmt and clippy clean, **183 tests passed** (jobs suite included this run). OpenAPI differs only by carriage returns. |
| 2026-11-19 | Braison (`notbraison`) | review (duration not tracked) | 2a.6 review | Four findings fixed. (1) Race: two concurrent creates of the same identity could not see each other's uncommitted rows, so neither was flagged and both could be approved; writers now serialize on `pg_advisory_xact_lock` per (org, entity, identity key) before searching, and the key format is documented for the 2d import. (2) Device duplicate keys ignored the name, so a sterile syringe and sterile gloves from one manufacturer were flagged as twins, blocking approval; the name is now part of the key. (3) "a ingredient" error wording. (4) The list status filter cast to text and could not use the status index. Tests: deterministic Postgres race test (an uncommitted twin under the lock; without the fix it fails with "missed the twin"), plus device-key and lock-key unit tests. | Docker was down at first; tests ran after restart. fmt and clippy clean, **185 tests passed**. OpenAPI differs only by carriage returns. |
| 2026-11-19 | Braison (`notbraison`) | implementation (duration not tracked) | 2a.7 | Catalogue API under `/api/v1/catalogue`: list, create, get, replace (`PUT` with `expected_version`), review steps (submit/approve/reject/deactivate), duplicate-flag list and resolve. Request DTOs refuse unknown fields; vocabularies appear as enums in OpenAPI. Creates and review steps take `Idempotency-Key`. Errors: `SELF_APPROVAL` (403), `INCOMPLETE_RECORD` and `DUPLICATE_UNRESOLVED` (409). New unit test: every OpenAPI `$ref` resolves (it caught two unregistered path enums). Two API tests in `tests/e2e/tests/catalogue.rs` (full ingredient-to-SKU flow; duplicate product blocked until answered); a mutation of the approve mapping fails both. Deviations from the plan table recorded in `increment_2a_catalogue_core.md`. | fmt and clippy clean, **188 tests passed**. OpenAPI regenerated: catalogue paths and schemas added, nothing removed. |
| 2026-11-19 | Braison (`notbraison`) | review (duration not tracked) | 2a.7 review | Three findings fixed. (1) OpenAPI: create bodies were `oneOf`, which a bare `{"name": …}` fails (it matches three shapes), and replace bodies were `allOf` with closed shapes, which no body can satisfy; both are now hand-written `anyOf`, with `expected_version` in every replace branch. (2) Type errors in bodies reported field `body`; parsing now uses `serde_path_to_error` (`device_attributes.gauge`). (3) A retry spelling out a null default hit `IDEMPOTENCY_CONFLICT`; the key now hashes the parsed draft. Tests: 2 API tests (field paths, null replay; both failed before the fix) and 2 schema unit tests (one fails when `expected_version` is dropped from a branch). New dependency `serde_path_to_error` (already in the lock file via axum). | fmt and clippy clean, **192 tests passed**. OpenAPI regenerated; no dangling refs. |
| 2026-11-19 | Braison (`notbraison`) | implementation (duration not tracked) | 2a.8 | API test suite for the catalogue (`tests/e2e/tests/catalogue.rs`, 17 tests). Covers the 2a gate (telesales sees a SKU only once approved, cannot change it; another organization gets 404), reject/deactivate reasons with review history and audit order, parent approval, edit locking and stale versions, product kind rules, separate identities (with a flagged-twin control), idempotent replay/conflict/8 concurrent creates, two racing approvers, audit per command including flag resolution, and paging. Four mutation checks (reader visibility, parent check, organization filter, review-step key) each fail their test. | First `check.sh` run hit the known flaky `jobs::heartbeat_extends_lease_and_detects_takeover`; rerun clean: fmt and clippy clean, **205 tests passed**. No OpenAPI change. |
| 2026-11-19 | Braison (`notbraison`) | review (duration not tracked) | 2a.8 review | Two findings fixed. (1) The racing-approvers test passed with the row lock removed (both requests ran in one task, so they never overlapped, and the lifecycle trigger does not catch approved → approved); it now spawns eight approvals and fails 5 of 5 runs without `FOR UPDATE`. (2) An answered duplicate flag could be answered again, flipping `duplicate` to `not_duplicate`; `decide_resolution` now refuses non-open flags (`INVALID_STATE`), backed by migration `20261119000001_duplicate_flag_answers.sql` (trigger). Also added tests for late review-step replay, cross-user key reuse, stale flag versions and a confirmed duplicate staying blocked. Removing the application rule fails the API test (the trigger alone gives a 500). Data dictionary updated. | Migration applied to the dev DB by `check.sh`. fmt and clippy clean, **209 tests passed**. No OpenAPI change. |
| 2026-11-19 | Braison (`notbraison`) | session (duration not tracked) | 2a.9 | Closed 2a against the test standard. Gaps filled: every route checked for 403 without its permission (including flag resolve and submit for read-only users); another organization gets 404 resolving our flag; 8 concurrent review steps with one key run once; racing approve and reject decide once (fails 3 of 3 without the row lock); racing creates of one name make one record (`DUPLICATE_CODE`). Gate fixture marked synthetic ("Synthetic Amoxicillin 500 mg capsule"). Status: 2a done, delivery summary, known limitations. Data dictionary checked: complete. `gh` is not installed here, so the PR is opened from the desktop app. | fmt and clippy clean, **211 tests passed** on the second run; the first hit the known flaky `jobs::heartbeat_extends_lease_and_detects_takeover`. No OpenAPI change. |
| 2026-11-20 | Braison (`notbraison`) | session (duration not tracked) | 2b.0, 2b.1 | Started slice 2b (packaging). 2b.0: four design questions decided and recorded in [ADR 0010](adr/0010-packaging-units-and-conversions.md): each UOM version, barcode and alias reviewed on its own (four-eyes); `inventory_units` an org table, seeded, codes in 2a's lower-case format; every conversion an integer factor to base; a barcode is unique among active barcodes and reusable after deactivation. 2b.1: domain module `catalogue::packaging` (`UnitCode`, `Conversion` with checked `to_base`/`from_base`, `DiscreteQuantity`, `UnitRules`, `Barcode` with GS1 check digits and a 14-digit lookup key). 2a's `base_unit` check now reuses `UnitCode`. 10 unit tests on the KB fixtures plus an exhaustive round-trip check; 7 mutations each fail a test. | fmt and clippy clean, **221 tests passed**. No migration or OpenAPI change. |
| 2026-11-20 | Braison (`notbraison`) | review (duration not tracked) | 2b.1 review | Four findings fixed, each confirmed with a probe first. (1) `DiscreteQuantity::parse` used `rust_decimal` directly, which accepts `1_000`, `+5` and `1e3`, and reported `two` as a precision error; it now uses 2a's `PositiveAmount` grammar and returns `Malformed`. (2) `to_base` could return more than `i64::MAX`, which a Postgres `bigint` cannot hold; it now returns a bounded `BaseQuantity`, which also keeps base counts apart from entered counts. (3) The barcode key was split by symbology, so `036000291452` could be active as a GTIN on one SKU and as an internal code on another, and a scan could not tell them apart; `barcode_key` now depends on the text only. (4) The discrete-base rule had no check; added `InventoryUnit::require_base`. Also removed API codes from `QuantityError` (the application maps them in 2b.3). 14 unit tests; 4 new mutations each fail a test (one survived at first and got a test). | fmt and clippy clean, **225 tests passed**. No migration or OpenAPI change. |

## Increment 2: catalogue and migration staging (in progress)

**Owner:** Braison, branch `braison`. **Plan and step tracker:** [braison/increment_2_plan.md](braison/increment_2_plan.md). Built as four slices, each its own PR, in order:

| Slice | Plan | Status |
| --- | --- | --- |
| 2a. Catalogue core: ingredients, manufacturers, brands, formulations, products, SKUs; draft → in_review → approved → inactive with a second approver | [2a](braison/increment_2a_catalogue_core.md) | done on `braison` (gate met, `check.sh` green); PR to `main` |
| 2b. Packaging: base unit, exact versioned conversions, barcodes, aliases | [2b](braison/increment_2b_packaging.md) | planned |
| 2c. Search: exact barcode/code/brand first, labelled fuzzy suggestions, p95 baseline | [2c](braison/increment_2c_search.md) | planned |
| 2d. Import staging: legacy `.xls` staged with hash and raw rows, review queue, legacy mappings; nothing posted | [2d](braison/increment_2d_import_staging.md) | planned |

**Workflow:** a catalogue steward drafts a medicine identity and its pack, a second person reviews and approves it, and only then can staff find it by code, brand, alias or barcode. Legacy Pharmacore rows are staged and reviewed against it.

**Migrations planned (append-only, one per slice):** `catalogue_core`, `catalogue_packaging`, `catalogue_search` (needs `pg_trgm`), `import_staging`.

**Invariants to enforce:**
- Identity is never inferred: no auto-merge on description, no invented strength, manufacturer, pack factor or unit. Possible duplicates are flagged for a person.
- Approver ≠ submitter, enforced in the application and by a database check.
- Approved identity fields and the base unit are frozen; changes create a new version or SKU.
- Conversions are exact integer ratios; nothing is rounded. No floats.
- Operational users see approved records only. Every record is organization-scoped with composite foreign keys.
- Every command is one transaction with its audit event and idempotency record.
- Imports are idempotent by file hash and never post stock.

**Gate (PRD §12):** approved synthetic products are found by code, brand, alias and barcode. Ambiguous products and units remain in review. Identical descriptions do not auto-merge. Reimport does not create duplicates. No opening balances are posted. Test coverage matches increment 1's categories (see the plan's test standard).

**2a delivered:** six catalogue record kinds with maker-checker review (ADR 0009), duplicate flags that block approval until a second person answers, labels from parent names, and the API under `/api/v1/catalogue`. Migrations `20261118000001_catalogue_core`, `…02_catalogue_guards`, `…03_catalogue_store`, `20261119000001_duplicate_flag_answers` (the plan's "one per slice" became four: review fixes were added as new migrations, never edits). Tests: 22 API (`catalogue.rs`), 12 store (`catalogue_store.rs`), 14 schema (`catalogue_schema.rs`), plus domain, application and API unit tests; every category of the plan's test standard is covered, and mutation checks are recorded per step in the [2a plan](braison/increment_2a_catalogue_core.md).

**Decided:** 2a design questions Q1–Q5, accepted 2026-11-18 ([ADR 0009](adr/0009-catalogue-identity-and-approval.md)); 2b design questions Q1–Q4, accepted 2026-11-20 ([ADR 0010](adr/0010-packaging-units-and-conversions.md)). **In progress:** 2b packaging (2b.1 domain done). **Open before 2d:** the legacy workbook (not in the repo) and a new `imports.stage` permission.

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
- `jobs::heartbeat_extends_lease_and_detects_takeover` is timing-based (a 250 ms hijack racing a 600 ms job) and can fail under full-suite load; seen on Windows on 2026-11-18 (three times) and 2026-11-19 (twice), always passing on rerun. It should wait on an event instead of sleeping.
- Catalogue (2a): `UNVERIFIED_SKU` is not raised yet; stock and sales will. Pack factors, barcodes and aliases come in 2b, so a SKU's "pack of 100" is not yet expressible. Editing a draft's identity away and back drops a `duplicate` answer and raises a fresh open flag (accepted 2026-11-19; the earlier answer stays in the audit trail). The duplicate-flag list is not paginated (a record has at most a bounded number of candidates).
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
- ADR 0009 (accepted 2026-11-18): catalogue identity and approval (one lifecycle for all catalogue records, approver ≠ submitter, frozen approved identity, product kinds, duplicates flagged not merged).
- ADR 0010 (accepted 2026-11-20): packaging units and conversions (each packaging item reviewed on its own, org unit table, integer factor to base with no rounding, barcodes unique among active ones and reusable after deactivation).
- Increment 3 must keep daily available-stock history; increment 5 must record lost demand. Both are needed by planning.

## Next increment and dependencies

Increment 2 (catalogue and migration staging), now in progress (see the section above). It needs the legacy stock report file for the 2d rehearsal; BD-02 must be decided before a live catalogue, but not for development.
