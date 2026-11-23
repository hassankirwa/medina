# 2d. Import staging: legacy rows reviewed, never posted

Tracker: [increment_2_plan.md](increment_2_plan.md). Depends on [2a](increment_2a_catalogue_core.md) and [2b](increment_2b_packaging.md). Sources: PRD §11 (migration routes), §14; Agent Instructions §2 (example codes), §14, §17.

## Workflow delivered
A steward uploads the legacy Pharmacore stock report (`.xls`). The system stores the file hash and every raw row, classifies rows (header, product, total, footer), parses candidate fields conservatively, and queues anything uncertain for review. The steward maps each legacy code to an approved SKU (or creates a draft SKU from it) and approves the **source balance unit** per code. Validation produces a dry-run reconciliation report. **Nothing is posted**: committing opening stock is increment 3.

## Import run states
`uploaded → parsed → review_required → validated → approved` (`failed` from any step). `committed` is reserved for increment 3. Approval covers an immutable file hash and mapping version; changing a mapping after approval invalidates the approval.

## Rules
- Use a real BIFF `.xls` reader (calamine, compatibility checked first). No macros, no formula evaluation; cached values kept with provenance.
- Same file hash for the same organization and report kind → the existing run is returned, no duplicate rows.
- The stock sheet and the profit-analysis sheet are separate datasets, joined only by verified code mappings, never by row position.
- Every parsed field records its parser rule and a confidence/review status.
- Review reasons: missing concentration, unknown manufacturer, possible duplicate (e.g. F0065 / F0152), suspicious strength unit, unknown balance unit (e.g. A0119 "156" — packs or capsules?), missing batch/expiry/location.
- Zero and missing stay different. Mixed units are never summed.
- No batch or expiry is ever invented.

## Step 2d.1: decisions
- New permission `imports.stage` (upload, parse, map) for `catalogue_steward`. Needs a migration row + `Permission` enum + `access_model.md` regeneration. `imports.approve` already exists; `imports.commit` stays for increment 3.
- Confirm calamine reads the real file's BIFF version.

## Step 2d.2: migration `import_staging`
| Table | Key columns and constraints |
| --- | --- |
| `import_runs` | org, kind (`legacy_stock`, `legacy_profit_analysis`), file name, `sha256`, size, source system, extract date, status, version; unique (org, kind, sha256) |
| `import_rows` | run, sheet, row number, `row_kind`, `raw_cells jsonb`, source code, original description |
| `import_row_fields` | row, field, value, parser rule, confidence, review status |
| `import_review_items` | row, reason code, status, resolved_by, comment |
| `legacy_item_mappings` | org, source system, source code (unique per org+system), sku, approved `source_balance_unit`, decision, reviewer, provenance |

## Step 2d.3: parser (`crates/infrastructure/src/imports/`)
Row classification and field extraction as pure functions, unit-tested with the seven example rows from Agent Instructions §2 (A0119, A0556, A0558, P9662, F0065/F0152, P0030/P0405, S0189) written as synthetic in-memory rows, not the real file.

## Step 2d.4–2d.5: lifecycle, CLI and API
- CLI: `medina import stage --org MEDINA --kind legacy_stock <file>` (bounded size, safe filename handling).
- API: `POST /imports` (multipart, bounded), `GET /imports/{id}`, `GET /imports/{id}/rows`, `POST /imports/{id}/mappings`, `POST /imports/{id}/validate`, `POST /imports/{id}/approve`, `GET /imports/{id}/review-export`.
- Heavy parsing runs as a durable job (ADR 0003); upload returns 202 with the run ID.
- Tests (`tests/e2e/tests/imports.rs`): same file twice → one run; header/total rows not products; A0119 blocked until its unit is approved; F0065/F0152 flagged, not merged; approval invalidated by a mapping change; approver ≠ stager; cross-org 404; plus the standard set.

## Step 2d.6: rehearsal (manual, outside CI)
Run against the real workbook (not committed to git). Reconcile 1,368 distinct codes against the staged count and record the result in the status file. **Blocker:** the workbook is not in the repo; ask the lead dev for it.

## Gate for 2d
Reimport creates no duplicates. Ambiguous products and units stay in review. A0119 stays blocked without an approved unit. The real-file rehearsal reconciles 1,368 codes (or the gap is recorded). No opening balance is posted.

## Reduced 2d for the 5 Dec prototype (decided 2026-11-23)
The source changed: the client sent a product list (`KB/pharmacy_catalog_normalized.csv`, CSV, confidential, never committed) instead of the legacy stock workbook. Decisions in [ADR 0011](../adr/0011-catalogue-list-import-and-unverified-manufacturers.md). The legacy stock workbook steps above (2d.2 onwards for `legacy_stock`) wait until after the prototype.

| Step | Work | Status |
| --- | --- | --- |
| 2d.R1 | Unverified manufacturer on products: migration, domain key, input, store, API (`manufacturer_verified`) | done |
| 2d.R2 | Staging: `import_runs` (kind `catalogue_list`, sha256, unique per org), `import_rows` (raw cells, row number, file line); permission `imports.stage`. Parsed candidate and review reason move to 2d.R3, which writes them | done |
| 2d.R3 | Parser (pure functions): generic names, strength and unit spellings, dosage-form mapping (reviewed table), pack count from the name, device rows; synthetic test rows only | todo |
| 2d.R4 | Draft creation through the catalogue store for clean rows; review list with reasons; batch approval by a second steward | todo |
| 2d.R5 | CLI `medina import catalogue <file>`; API for runs, rows and batch approval; tests | todo |
| 2d.R6 | Rehearsal on the real file (outside CI): counts of drafts and review reasons recorded here (no product data) | todo |

**Gate (prototype):** importing the same file twice creates nothing new; combinations, rows with an unmapped dosage form and devices without a name stay in review; clean rows become drafts that a second steward approves in batches; nothing is invented (no manufacturer, route, strength or pack size that the source or an approved mapping does not give).

**2d.R1 built (2026-11-23).** Migration `20261123000001_unverified_manufacturer`: `products.manufacturer_id` optional, `products_unverified_keeps_source` (no manufacturer needs `original_label`), and three 2a guards rewritten for NULL (brand on product, owner given to a brand, approval parents). The approval guard was found by the new API test: it read a missing manufacturer as "not approved", so no unverified product could be approved. Domain `Maker` (manufacturer or unverified source wording) feeds `product_key`. Input requires `original_label` without a manufacturer; the store refuses a brand with a known owner on an unverified product; `ProductDto.manufacturer_verified`. Tests: one domain and one input unit test, one schema test (`catalogue_schema.rs`), one API test (`catalogue.rs`). Mutations: nine, eight fail a test; the store's brand-owner check passes alone because the database guard answers the same `brand_id` field error.

The client is retrieving a manufacturers list (2026-11-23). When it arrives, the import (2d.R4) can match manufacturers by name, so fewer products start unverified; products already approved as unverified need the later "verify manufacturer" action (ADR 0011, decision 3).

**2d.R2 built (2026-11-23).** Migration `20261123000002_import_staging`: `import_runs` (one per organization, kind and SHA-256; file columns fixed, status forward only, never deleted) and `import_rows` (raw cells, row number and file line; append-only); permission `imports.stage` for `catalogue_steward`. Application `imports::read_csv` reads UTF-8 CSV (byte-order mark dropped, quoted commas and line breaks, ragged rows, blank lines skipped) within 20 MiB, 50,000 rows and 200 columns, refuses a repeated column name, and hashes the bytes as given; use cases `stage_catalogue_list`, `get_run`, `list_runs`, `list_rows` need `imports.stage`. The Postgres store stages run, rows and audit event `imports.run.staged` in one transaction; the same file again returns the first run and writes nothing, also under concurrent uploads. Line numbers are counted from record offsets, because the CSV reader's own count misses skipped blank lines and CRLF breaks. No API or CLI yet (2d.R5). Tests: nine application unit tests, eight Postgres tests (`tests/e2e/tests/imports.rs`), synthetic files only. Mutations: 23 mutations, 22 fail a test; the survivor (dropping the byte-order mark) was redundant, since the CSV reader skips the mark itself, and was removed.
