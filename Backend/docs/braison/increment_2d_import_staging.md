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
| 2d.R3 | Parser (pure functions): generic names, strength and unit spellings, dosage-form mapping (reviewed table), device rows; synthetic test rows only. Pack count from the name is not read (see 2d.R3 notes) | done |
| 2d.R4a | Legacy manufacturer list (decided 2026-11-24): import kind `manufacturer_list`, parser, manufacturer drafts with their legacy codes (`import_row_records`), linking codes and names already known | done |
| 2d.R4b | Product drafts from product-list candidates: ingredients and formulations found or drafted, products with unverified manufacturer and their source wording; devices and other goods | done |
| 2d.R4c | Batch submit and batch approval by a second steward, per run, in dependency order; records with open duplicate flags left out and listed | done |
| 2d.R5 | API for runs, rows, mappings, parsing, drafting and batch approval; tests. No CLI (decided 2026-11-24) | done |
| 2d.R6 | Rehearsal on the real file (outside CI), through the API against a throwaway local database with test stewards: counts of drafts and review reasons recorded here (no product data) | done |
| 2d.R7 | Drafting and batch review run in the background: a request queues the step (`202`), the worker runs it as the steward who asked, the client polls the step | done |

**Gate (prototype):** importing the same file twice creates nothing new; combinations, rows with an unmapped dosage form and devices without a name stay in review; clean rows become drafts that a second steward approves in batches; nothing is invented (no manufacturer, route, strength or pack size that the source or an approved mapping does not give).

**2d.R1 built (2026-11-23).** Migration `20261123000001_unverified_manufacturer`: `products.manufacturer_id` optional, `products_unverified_keeps_source` (no manufacturer needs `original_label`), and three 2a guards rewritten for NULL (brand on product, owner given to a brand, approval parents). The approval guard was found by the new API test: it read a missing manufacturer as "not approved", so no unverified product could be approved. Domain `Maker` (manufacturer or unverified source wording) feeds `product_key`. Input requires `original_label` without a manufacturer; the store refuses a brand with a known owner on an unverified product; `ProductDto.manufacturer_verified`. Tests: one domain and one input unit test, one schema test (`catalogue_schema.rs`), one API test (`catalogue.rs`). Mutations: nine, eight fail a test; the store's brand-owner check passes alone because the database guard answers the same `brand_id` field error.

The client is retrieving a manufacturers list (2026-11-23). When it arrives, the import (2d.R4) can match manufacturers by name, so fewer products start unverified; products already approved as unverified need the later "verify manufacturer" action (ADR 0011, decision 3).

**2d.R2 built (2026-11-23).** Migration `20261123000002_import_staging`: `import_runs` (one per organization, kind and SHA-256; file columns fixed, status forward only, never deleted) and `import_rows` (raw cells, row number and file line; append-only); permission `imports.stage` for `catalogue_steward`. Application `imports::read_csv` reads UTF-8 CSV (byte-order mark dropped, quoted commas and line breaks, ragged rows, blank lines skipped) within 20 MiB, 50,000 rows and 200 columns, refuses a repeated column name, and hashes the bytes as given; use cases `stage_catalogue_list`, `get_run`, `list_runs`, `list_rows` need `imports.stage`. The Postgres store stages run, rows and audit event `imports.run.staged` in one transaction; the same file again returns the first run and writes nothing, also under concurrent uploads. Line numbers are counted from record offsets, because the CSV reader's own count misses skipped blank lines and CRLF breaks. No API or CLI yet (2d.R5). Tests: nine application unit tests, eight Postgres tests (`tests/e2e/tests/imports.rs`), synthetic files only. Mutations: 23 mutations, 22 fail a test; the survivor (dropping the byte-order mark) was redundant, since the CSV reader skips the mark itself, and was removed.

**2d.R3 built (2026-11-23).** Migration `20261123000003_import_parsing`: `import_form_mappings` (one steward proposes what a dosage-form wording means, a second approves; meaning fixed, one live mapping per wording), `import_row_results` (candidate or review reasons per row, replaced by each parse until drafted) and `import_runs.parse_summary`. Domain `catalogue::list_import`: finds the columns by header name, reads generic names (split on `+`, `/`, `,`, `and`, `&`), strength values and unit spellings (MG, MCG, G/GM, ML, IU, MMOL, %; concentrations such as MG/5ML; one unit per ingredient such as MG / IU / MG), devices (size from the strength cells as written) and other goods, and gives review reasons for anything else. Application: mapping input and review (`imports.stage` proposes, `imports.approve` approves, never your own), `decide_parse`, `parse_rows` with a summary listing the unmapped wordings, most rows first, so stewards know what to map next. Store: `propose_form_mapping` (idempotent), `review_form_mapping`, `list_form_mappings`, `parse_run` (one transaction, audit `imports.run.parsed`), and `list_rows` now returns each row's result and filters by reason. Tests: 11 domain and 7 more application unit tests, 8 Postgres tests (`tests/e2e/tests/import_parsing.rs`), synthetic rows only. Mutations: 37 mutations, 36 fail a test; the survivor is the store's approved-only SQL filter, which the application's own filter repeats. Earlier survivors removed two redundant parser checks, strengthened three tests, and replaced a hash-ordered tie-break with a stable sort.

2d.R3 notes:
- **Combinations are parsed when the row gives one strength per ingredient** ("500 / 125" with "MG" for "A + B"), which about 300 rows of the real list do (counted from value shapes only). A single strength for several ingredients stays in review (`strength_count_mismatch`), as ADR 0011 decision 5 says. "5 / 1" with "MG / ML" could be mg/mL each or mg and mL apart, so it stays in review (`unit_ambiguous`).
- **Release type is never changed from the name.** A name with SR, XR, MR, CR, XL, LA, CD, EC, retard, sustained… under an immediate-release mapping goes to review (`release_type_in_name`), rather than being made "modified release" as ADR 0011 first suggested; wordings such as "TABLET (SUSTAINED RELEASE)" get their own mapping.
- **Pack counts are not read from names.** About 40 names carry one ("30 tabs"), and pack factors are reviewed SKU units (2b, BD-03); the parser does not guess them. SKUs come in 2d.R4 or later.
- **Devices** need a size to be told apart (ADR 0009 §4); the strength cells as written ("10 ML", "18 GAUGE") serve as the size. Devices without one go to review; a steward may map such wordings to `other` instead.
- ATC code and pharmacological class stay in the raw cells only: the catalogue has no field for them yet.
- The real list has 216 distinct dosage-form wordings (ignoring case); mapping them is steward work before 2d.R6.

**Client files received 2026-11-24** (`KB/manufactureres.xls`, `KB/packages.xls`, confidential, git-ignored). The manufacturer list has 128 rows: legacy code, name, a free-text country on 4 rows. `packages.xls` is not pack sizes: it is 16 product groups (antimalarials, painkillers…, and DDA, the controlled drugs, see BD-34). Neither file says which product a manufacturer or group belongs to; that needs the legacy items export with item code, manufacturer code and package code per item (asked of the client). Both are `.xls`; until a BIFF reader is added, a steward saves them as "CSV UTF-8" before staging.

**2d.R4a built (2026-11-24).** Migration `20261124000001_import_drafts`: kind `manufacturer_list`, `import_runs.draft_summary`, `import_row_records` (append-only; one drafted record per legacy code, ignoring case). Domain `catalogue::manufacturer_import` reads code and name; rows sharing a code or name all go to review. Application: `stage_manufacturer_list`, `parse_rows` by kind, `decide_draft` (parsed runs only, once; manufacturer lists only until 2d.R4b), `draft_from_run` (`imports.stage` and `catalogue.draft`). Store `draft_run`, in one transaction: per candidate, the record known by its code from an earlier import, else the manufacturer with the same name, else a new draft through the catalogue store's own insert (extracted as `insert_draft`, also used by the API's create, so duplicate flags and audit are the same). Tests: 4 domain, 4 more application, 4 Postgres (`tests/e2e/tests/import_drafting.rs`), synthetic rows only. Mutations: 17 mutations, all fail a test (one survivor first showed a test row that matched by name as well as by code; the test was tightened).

**2d.R4b built (2026-11-24).** Migration `20261124000002_import_product_drafts`: `import_row_records.position`, so a combination row records each ingredient. Drafting now takes product lists: per candidate row, in one transaction, each ingredient is found by name or drafted, then the formulation by identity, then the product by identity (shape plus the label as unverified maker), each else drafted through the catalogue store's `insert_draft`. Found formulations and products must not be inactive; approved ones are preferred. `draft_summary.created` counts new drafts by kind. Application: `ingredient_draft`, `formulation_draft`, `product_draft` (pure, unit-tested) build the drafts; `decide_draft` no longer refuses product lists. The parser now sends to review what the catalogue would refuse: ingredient names with no letter or digit or more than 20 ingredients (`ingredient_unreadable`), and device or other labels over 200 characters (`name_too_long`). Tests: 1 more domain test, 2 application, 3 Postgres (`import_drafting.rs`), synthetic rows only. Mutations: 17 mutations, all fail a test.

2d.R4b notes:
- **Two rows with the same label and formulation are one product**, linked, not drafted twice; the same label with another strength is another formulation and product. Two labels for one formulation are two unverified products, as ADR 0011 decision 1 says.
- **Speed:** each drafted record costs about eight queries (insert, flags, load, audit), all in one transaction. 2d.R6 records how long the real list takes.
- **Concurrency:** two runs drafting the same new formulation at once may both draft it; the duplicate flag catches that. Two runs drafting the same new ingredient name: the second fails on the unique name and can be retried.

**2d.R4c built (2026-11-24).** No migration. Store `review_run` (one transaction, run locked, replayed per idempotency key) takes the step on each record the run drafted, parents first, through the catalogue's review, now extracted as `apply_review` and shared with the API's review. Each record gets a savepoint: a refusal about that record alone (`left_out_code`: duplicate flag, parent not approved, self-approval, wrong status) undoes it and lists it; anything else undoes the batch. Records already past the step are counted, so a batch can be run again after a steward settles what was left out. Application: `decide_batch` (drafted runs only), `submit_run` (`imports.stage` + `catalogue.draft`), `approve_run` (`imports.approve` + `catalogue.approve`). Tests: 3 more application, 3 Postgres (`import_drafting.rs`), synthetic rows only. Mutations: 12 mutations, all fail a test.

2d.R4c notes:
- **Left-out records wait, they are not lost:** settling them (approving a parent, answering a duplicate flag) and running the batch again finishes the run.
- **Rejecting in batch** is not built: a steward rejects one record at a time through the catalogue API.

**2d.R5 API built (2026-11-24).** Routes in `crates/api/src/routes/imports.rs`, DTOs in `crates/api/src/dto/imports.rs`, OpenAPI tag `imports`:

| Method and path | Does | Permission |
| --- | --- | --- |
| `POST /api/v1/imports?kind=…&file_name=…` | Stage a CSV file (body `text/csv`, up to 20 MiB); `201`, or `200` with the first run for a file staged before | `imports.stage` |
| `GET /api/v1/imports`, `GET /api/v1/imports/{run_id}` | Runs, newest first; one run with its parse and draft summaries | `imports.stage` |
| `GET /api/v1/imports/{run_id}/rows?reason=…` | Rows in file order with their latest parse: the review list | `imports.stage` |
| `GET`/`POST /api/v1/imports/form-mappings` | List mappings (`?status=`); propose one (`Idempotency-Key`) | `imports.stage` |
| `POST /api/v1/imports/form-mappings/{id}/approve` or `/retire` | Second steward's review of a mapping (`expected_version`) | `imports.approve` |
| `POST /api/v1/imports/{run_id}/parse` | Parse with the approved mappings (`expected_version`) | `imports.stage` |
| `POST /api/v1/imports/{run_id}/draft` | Draft catalogue records (`expected_version`) | `imports.stage`, `catalogue.draft` |
| `POST /api/v1/imports/{run_id}/submit` or `/approve` | Batch review (`Idempotency-Key`) | submit: `imports.stage`, `catalogue.draft`; approve: `imports.approve`, `catalogue.approve` |

The upload route has its own body limit (20 MiB, the file limit) instead of the 256 KiB JSON limit, and answers `PAYLOAD_TOO_LARGE` in the usual error envelope. Tests: 3 API tests (`tests/e2e/tests/imports_api.rs`), synthetic files only; the test client gained `Call::csv`. Mutations: 7 mutations, all fail a test.

2d.R5 notes:
- **No import CLI (decided by Braison, 2026-11-24).** Staging, drafting and approving need a person (`created_by`, the four-eyes rule), and the CLI acts as `operator_cli`, which is no person. Letting the CLI act as a named steward would make the audit trail name that steward instead of the operator. Imports go through the API only; the rehearsal (2d.R6) uses it too, against a local database with development logins. The legacy-stock CLI in step 2d.4 above, for after the prototype, has the same question.

**2d.R6 rehearsal (2026-11-24).** `tests/e2e/tests/rehearsal.rs` is an ignored test: run by hand with `MEDINA_REHEARSAL_FILE` and `MEDINA_REHEARSAL_MAPPINGS` set to files outside the repository, it drives the import API end to end on the throwaway database `sqlx::test` creates, with two test stewards, and prints counts and timings only. The test router gained `app_with_timeout` so the rehearsal runs under the production request timeout (30 s) instead of the tests' 10 s. The mapping proposals were drafted by Claude from the file's wordings and approved by the second test steward without a person checking them: they are proposals for a steward, kept outside git, not decisions. Release build, local Postgres 17 in Docker:

| Step | Result | Time |
| --- | --- | --- |
| Mappings | 214 wordings proposed and approved: 83 medicine, 51 device, 17 other, 63 review | 2.7 s |
| Stage | 4,996 rows | 0.2 s |
| Parse | 1,928 candidates, 3,068 rows in review, no unmapped wording | 0.4 s |
| Draft | 1,870 rows drafted, 58 linked to a record drafted earlier in the run; new drafts: 1,870 products, 1,064 formulations, 567 ingredients | 18.9 s |
| Submit | all 3,501 drafts submitted, none left out | 20.0 s |
| Approve (second steward) | all 3,501 approved, none left out | 21.8 s |

Review reasons (a row may have several): form needs review 1,179; strength missing 890; device attributes missing 499; strength count mismatch 422; release type in name 54; unit unknown 22; strength unreadable 21; ingredient unreadable 3; unit ambiguous 1.

2d.R6 findings:
- **The prototype gate holds on the real file.** Combinations without one strength per ingredient, vague dosage-form wordings and devices without a written size stay in review; clean rows become drafts, approved in two batches.
- **61% of rows stay in review.** The largest groups are the 63 wordings proposed as review (1,179 rows: combined wordings such as "tablet / capsule", injections with no route, "other") and rows with no strength (890). Mapping injections by route, and the client filling in strengths, would move the most rows.
- **Drafting and batch review are slow for a request.** Each takes about 20 s for 5,000 rows, against a production request timeout of 30 s; under the tests' 10 s timeout the draft step failed with `408`. A list near the 50,000-row limit would time out. Done in 2d.R7: these steps now run in the background.

**2d.R7 built (2026-11-24): drafting and batch review in the background.** Asked for by Braison after the 2d.R6 rehearsal. A request to draft, submit or approve now checks what it can at once (permissions, run status, version, one step at a time), keeps the step in `import_steps` and enqueues job `imports.run_step` in the same transaction, and answers `202` with the step. The worker runs the step as the steward who asked (same person, session and request ID, so the drafts, reviews and audit events are theirs) in one transaction with its outcome. A step refused when it runs (for example the run was parsed again meanwhile: `VERSION_CONFLICT`) is kept `failed` with the error, its work undone; an internal failure is retried, and once the job's last attempt fails the step is failed with `INTERNAL`, freeing the run. Details in `docs/data_dictionary.md` ("Import steps").

| Method and path | Does | Permission |
| --- | --- | --- |
| `POST /api/v1/imports/{run_id}/draft` | Ask for drafts (`expected_version`); `202` with the queued step | `imports.stage`, `catalogue.draft` |
| `POST /api/v1/imports/{run_id}/submit` or `/approve` | Ask for a batch review (`Idempotency-Key`; the same key returns the same step as it is now); `202` with the queued step | submit: `imports.stage`, `catalogue.draft`; approve: `imports.approve`, `catalogue.approve` |
| `GET /api/v1/imports/{run_id}/steps` | The run's steps, newest first (to find a step again) | `imports.stage` |
| `GET /api/v1/imports/{run_id}/steps/{step_id}` | One step: poll until `done` (with `draft_summary` or `batch`) or `failed` (with `error`) | `imports.stage` |

The rehearsal on the real file again: same counts as 2d.R6; the requests answer in 11 to 25 ms, and the worker takes 19.8 s (draft), 22.1 s (submit) and 23.3 s (approve), well inside its lease, which a heartbeat extends while the step runs. Tests: 2 new store tests and 5 new application tests (replacing 2), the API and drafting tests moved to the queued steps (`World::run_jobs` runs the worker in tests). Mutations: 14 mutations, all fail a test.

2d.R7 notes:
- **API change for the frontend.** `POST …/draft`, `…/submit` and `…/approve` answer `202` with a step instead of `200` with the result; poll `GET /api/v1/imports/{run_id}/steps/{step_id}` until `done` or `failed`.
- **Permissions are checked when the step is asked for,** not again when the worker runs it seconds later. A steward suspended in between still has their step run.
- **The worker must run** for drafting and batch review to happen (`medina-worker`).
