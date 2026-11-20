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
