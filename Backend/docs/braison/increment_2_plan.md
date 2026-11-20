# Increment 2: catalogue and migration staging (tracker)

Owner: Braison (`notbraison`), branch `braison`. Started 2026-11-18.
Sources: PRD §7, §10, §12 (increment 2), §14; Agent Instructions §4, §5, §8 (catalogue onboarding), §10, §14; [SCOPE.md](../../SCOPE.md); [AGENTS.md](../../AGENTS.md).

## Goal
Staff can find an exact, approved medicine and pack by code, brand, alias or barcode. Nothing reaches "approved" without a second person reviewing it. Legacy Pharmacore rows are staged and reviewed, never posted. **No stock is posted in this increment** (that is increment 3).

**PRD gate:** approved synthetic products can be found by code, brand, alias and barcode. Ambiguous products and units stay in review. Identical descriptions do not auto-merge. Reimport creates no duplicates. No opening balances are posted.

## Slices
Each slice is its own PR into `main`, built in order. A slice is done when its gate passes and `./scripts/check.sh` is green.

| Slice | Plan | Depends on | Status |
| --- | --- | --- | --- |
| 2a. Catalogue core | [increment_2a_catalogue_core.md](increment_2a_catalogue_core.md) | increment 1 | merged to `main` (PR #2) |
| 2b. Packaging | [increment_2b_packaging.md](increment_2b_packaging.md) | 2a | done on `braison` (gate met); PR to `main` |
| 2c. Search | [increment_2c_search.md](increment_2c_search.md) | 2a, 2b | planned |
| 2d. Import staging | [increment_2d_import_staging.md](increment_2d_import_staging.md) | 2a, 2b; legacy workbook (live run only) | planned |

## Step tracker
Status: `todo` → `doing` → `done`. Update this table in the same commit as the work.

| Step | What | Status |
| --- | --- | --- |
| 2a.0 | Plan, status entry and AGENTS rule | done |
| 2a.1 | Decide open questions Q1–Q5 ([ADR 0009](../adr/0009-catalogue-identity-and-approval.md)); planning design §15 | done |
| 2a.2 | Add `rust_decimal`; shared exact-amount type in domain (`shared::amount::PositiveAmount`) | done |
| 2a.3 | Domain: catalogue types, strength, lifecycle state machine (unit tests) | done |
| 2a.4 | Migration `catalogue_core` with DB guards and schema tests; review fixes in `catalogue_guards` | done |
| 2a.5 | Application: `CatalogueStore` port and use cases | done |
| 2a.6 | Infrastructure: Postgres store (audit + idempotency in one transaction). Makers for `review()` = `created_by`, `submitted_by` and every actor of the record's create/edit audit events: `updated_by` keeps only the last editor (2a.4 review). The store must call `catalogue::decide_review` and `catalogue::ensure_draft` under the row lock, compute labels from parent names (refreshed at approval), and raise duplicate flags on matching identity keys (on the new or edited record only). From the 2a.5 review: a migration adds an ingredient `position` so labels keep the entered order (`NewFormulation.label_order`); a product's brand must belong to the product's manufacturer (store check plus trigger); flag resolution calls `catalogue::decide_resolution` with the flagged record's makers | done |
| 2a.7 | API routes, DTOs, error codes, OpenAPI. Routes under `/api/v1/catalogue/{collection}`; edits are `PUT` (whole draft + `expected_version`); added a duplicate-flags list route; `UNVERIFIED_SKU` waits for stock/sales | done |
| 2a.8 | e2e tests (see test standard below). 17 API tests in `tests/e2e/tests/catalogue.rs`; four mutation checks | done |
| 2a.9 | Data dictionary, status, `check.sh`, PR. Test-standard gaps closed (403 matrix, cross-org flag, concurrent review key, approve/reject race, name race) | done (PR from the desktop app) |
| 2b.0 | Design decisions Q1–Q4 accepted ([ADR 0010](../adr/0010-packaging-units-and-conversions.md)): each item reviewed, org unit table, factor to base, barcode reuse after deactivation | done |
| 2b.1 | Domain: inventory units, exact conversions, quantum rules | done |
| 2b.2 | Migration `catalogue_packaging` | done |
| 2b.3 | Application, infrastructure and API for UOMs, barcodes and aliases. Three more record kinds on 2a's routes (`uoms`, `barcodes`, `aliases`, `?parent_id=`); new versions supersede on approval; `GET /catalogue/conversions`; codes `INVALID_UOM`, `QUANTITY_PRECISION` (422), `DUPLICATE_BARCODE`, `BASE_UNIT_LOCKED`, `UNIT_IN_USE` (409). Review: parent-guard races answer 409 not 500, a barcode waiting on a superseded unit uses the new version, barcodes need an approved SKU | done |
| 2b.4 | Tests, docs, PR. Eight API tests complete the test standard for units, barcodes and aliases (permissions, other organization, idempotency, racing creates, stale versions, audit, paging); gate met. Review: concurrent same-key approval of a new unit version | done |
| 2c.1 | Migration `catalogue_search` (pg_trgm, normalized columns, indexes) | todo |
| 2c.2 | Normalizer (domain) and ranked search query | todo |
| 2c.3 | `GET /catalog/search` and tests | todo |
| 2c.4 | Performance baseline (10k SKUs), docs, PR | todo |
| 2d.1 | Decide `imports.stage` permission and reader crate (calamine) | todo |
| 2d.2 | Migration `import_staging` and `legacy_item_mappings` | todo |
| 2d.3 | Parser: row classification and conservative field extraction | todo |
| 2d.4 | Import run lifecycle: upload, parse, review, validate, approve | todo |
| 2d.5 | CLI and API, tests, docs, PR | todo |
| 2d.6 | Rehearsal against the real workbook (manual, not in CI) | todo |

## Test standard (match increment 1)
Increment 1 shipped 91 tests: unit tests next to the rules, and real-Postgres e2e tests through the HTTP router with signed test tokens. Every slice must cover the same categories before its PR:

| Category | Increment 1 example | What each slice adds |
| --- | --- | --- |
| Domain unit tests | permission scope checks, codes | state transitions, strength/conversion arithmetic, normalizers |
| Application unit tests | input validation | field errors for every bad input |
| Permission gates | `system_admin_cannot_post_stock_or_price` | each endpoint: 403 without the permission, 200 with it |
| Organization isolation | admin endpoints return 404 for another org's IDs | every `{id}` route returns 404 for another org's record; DB composite FKs refuse cross-org links |
| Idempotency | replay, changed payload, 8 concurrent identical requests create one | same three tests for each create/action |
| Versioning | `access_changes_are_versioned_and_audited` | stale `expected_version` returns 409 |
| Audit | every change audited; audit append-only | every command writes exactly one audit event in its transaction |
| Separation of duties | `recorders_never_hold_the_matching_approval` | drafter cannot approve their own record, even holding `catalogue.approve` |
| Concurrency | racing admin demotions | racing approve/reject, racing duplicate codes/barcodes |
| Pagination | `users_list_is_paginated` | every list endpoint |
| Migration | empty DB and upgrade from previous version | same |

Test files: `tests/e2e/tests/catalogue.rs` (2a), `packaging.rs` (2b), `search.rs` (2c), `imports.rs` (2d). Shared fixtures go in `tests/e2e/src/lib.rs`. All fixture medicines are synthetic and marked as such.

## Conventions for this increment
- Migrations: `YYYYMMDDHHMMSS_<name>.sql`, append-only, one per slice.
- Code comments: short, explain *why* (the rule or invariant), not *what*. Each module starts with a `//!` line stating what it owns.
- Commits reference step IDs, for example `2a.4: catalogue_core migration`.
- After each work session, add a row to the work log in [IMPLEMENTATION_STATUS.md](../IMPLEMENTATION_STATUS.md).

## Business decisions touched
- BD-02 (verified product identity): blocks a **live** catalogue only. Development uses synthetic data.
- BD-03 (break-pack): break-pack stays disabled in 2b.
- BD-01 (legacy quantity units): 2d keeps every source-balance unit unresolved until approved.
- BD-28 (legacy sales period): 2d stages the profit-analysis sheet separately and never treats it as stock.
