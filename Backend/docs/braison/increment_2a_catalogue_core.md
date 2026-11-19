# 2a. Catalogue core: medicine identity and approval

Tracker: [increment_2_plan.md](increment_2_plan.md). Sources: PRD §7 "Catalogue hierarchy", §10 (SKU lifecycle); Agent Instructions §4, §8 "Catalogue onboarding", §11 (catalogue routes).

## Workflow delivered

A catalogue steward records ingredients, manufacturers and brands, then drafts a formulation (ingredients with exact strengths, dosage form, route, release type), a product (formulation + manufacturer + optional brand) and a SKU (product + stock code + base inventory unit + presentation). They submit it for review. **A different person** with `catalogue.approve` approves or rejects it with a comment. Only approved SKUs are visible to operational users (telesales, warehouse). An approved SKU can be deactivated, never deleted or rewritten.

Hierarchy: `Ingredient → Formulation (+ formulation_ingredients) → Product (+ manufacturer, brand) → SKU`. Batches and balances come in increment 3.

## Design decisions (step 2a.1)

**Decided 2026-11-18** by Braison: all five proposals accepted as written. Recorded in [ADR 0009](../adr/0009-catalogue-identity-and-approval.md).

| #  | Question                                                                                               | Decision                                                                                                                                                                                                                               |
| -- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Q1 | Do ingredients, manufacturers and brands need draft/approve too, or only formulation, product and SKU? | Same lifecycle for all six. One generic state machine, so the cost is small and nothing unreviewed reaches a SKU                                                                                                                       |
| Q2 | Lifecycle states                                                                                       | `draft → in_review → approved → inactive`; `in_review → draft` on reject (comment required). PRD calls `in_review` "reviewed"                                                                                                |
| Q3 | Self-approval                                                                                          | Hard rule now: approver ≠ submitter, checked in the application **and** a DB CHECK. Moves onto ADR 0007 approval rules later. `catalogue_steward` holds both draft and approve today, so this rule is what enforces four-eyes |
| Q4 | Changing an approved record                                                                            | Identity fields (strength, form, manufacturer, base unit) are frozen after approval; a change means a new SKU or a new version. Non-identity fields (display label, notes) edit with `expected_version`                              |
| Q5 | Devices and non-medicines                                                                              | `product_kind`: `medicine` (formulation required), `device` (formulation forbidden; attributes such as capacity, gauge, sterile), `other`. No invented ingredients                                                             |

## Step 2a.2: exact amounts (done 2026-11-18)

Built as `medina_domain::shared::amount::PositiveAmount`: parsed from plain text only (no sign, exponent, separators or bare point), stored normalized (`500.0` = `500`), at most 6 decimals and 12 integer digits (`numeric(18, 6)`), refused rather than rounded, JSON string in and out (a JSON number is rejected). `AmountError` maps to a field error via `From<AmountError> for AppError`.

- Add `rust_decimal` (serde as string) to the workspace; record the choice in ADR 0001.
- Domain type for a positive, scale-bounded amount used by strengths. Serializes as a string. No floats anywhere.

## Step 2a.3: domain (`crates/domain/src/catalogue/`) (done 2026-11-18)

Built as five modules, 30 unit tests:

- `lifecycle`: `CatalogueStatus::apply` (the only transition table), `review()` (approver not among the makers; reject and deactivate need a reason; comments ≤ 2000 chars), `allows_edit(FieldKind)` (identity frozen at approval).
- `strength`: `MeasurementUnit` (mcg, mg, g, ml, iu, mmol, percent), `Strength` with optional mass/volume denominator; equivalent concentrations (50 mg/mL vs 250 mg/5 mL) are **not** merged.
- `classification`: `DosageForm`, `Route`, `ReleaseType` (incl. `not_applicable`), `ProductKind`.
- `naming`: trimmed `catalogue_text`, `normalize_name` (comparison only), verbatim `OriginalLabel`, `StockCode` (`SKU-000123`, one spelling, fits bigint).
- `identity`: `FormulationIdentity` (1–20 distinct ingredients, sorted), `ProductShape` (medicine/device/other rules), `DeviceAttributes`, `Contents`, duplicate keys built from IDs, display labels.
- Typed IDs added: `IngredientId`, `ManufacturerId`, `BrandId`, `FormulationId`, `ProductId`, `SkuId`.

Original plan for this step:

- `CatalogueStatus` + `transition(from, action) -> Result<to>`. All allowed moves in one table, everything else is `INVALID_STATE`.
- `Strength { amount, unit, per_amount?, per_unit? }`, e.g. 500 mg, 250 mg / 5 mL. `MeasurementUnit` (mg, g, mcg, mL, IU, %) is a **different type** from inventory units (2b), so they can't be mixed.
- Enums: `DosageForm`, `Route`, `ReleaseType`, `ProductKind`.
- `StockCode`: generated, independent of the name (e.g. `SKU-000123`); never reused.
- `identity_key()`: normalized formulation + manufacturer + brand + presentation, used only to **flag** possible duplicates for a person to check.
- Display name generated from approved fields; the original label is kept verbatim.
- Unit tests: every legal and illegal transition; strength validation (zero, negative, excess scale, missing denominator unit); combination products keep one row per ingredient; identity key separates different strengths/forms/release types.

## Step 2a.4: migration `catalogue_core` (done 2026-11-18)
Built as `migrations/20261118000001_catalogue_core.sql`, documented in the [data dictionary](../data_dictionary.md). Beyond the plan below it adds database guards so the rules hold for any writer: identity frozen after draft (triggers, including ingredient rows), approval only with approved parents (on update **and** insert), status/review-column CHECKs, `exact_amount` domain (refuses excess precision instead of rounding), append-only `catalogue_reviews`. `skus.stock_code` comes from a sequence. Postgres enums mirror the domain vocabularies. 11 tests in `tests/e2e/tests/catalogue_schema.rs`, each refusal checked to be a constraint error (SQLSTATE 23xxx/42501), not a typo. Also added `build.rs` to `infrastructure` and `tests/e2e` so new migration files trigger a rebuild.

Original plan for this step:

Every table has `organization_id`, `id` (UUIDv7), `version`, `created_at/by`, `updated_at/by`, and composite FKs `(organization_id, id)` like increment 1.

| Table                         | Key columns and constraints                                                                                                                                                              |
| ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ingredients`               | `name`, `normalized_name` unique per org, status                                                                                                                                     |
| `manufacturers`             | `name`, `normalized_name` unique per org, country (optional), status                                                                                                                 |
| `brands`                    | `name`, optional `manufacturer_id`, status                                                                                                                                           |
| `formulations`              | `dosage_form`, `route`, `release_type`, `display_label`, status                                                                                                                  |
| `formulation_ingredients`   | `formulation_id`, `ingredient_id`, `amount numeric`, `unit`, `per_amount`, `per_unit`; unique (formulation, ingredient)                                                      |
| `products`                  | `product_kind`, `formulation_id` (required iff medicine, CHECK), `manufacturer_id`, `brand_id` (nullable), `original_label`, `attributes jsonb` (device fields only), status |
| `skus`                      | `product_id`, `stock_code` unique per org, `base_unit` (text until 2b adds the unit table), `presentation`, `contents_amount/unit` (e.g. 60 mL, information only), status      |
| `catalogue_reviews`         | entity type + id, action (submit/approve/reject/deactivate), actor, comment, at. Append-only trigger like `audit_events`                                                               |
| `catalogue_duplicate_flags` | entity + candidate, reason, resolution (`open`, `not_duplicate`, `duplicate`), resolved_by                                                                                         |

DB-level guards: `approved_by <> submitted_by` CHECK; an approved SKU cannot reference an unapproved product (checked in the transaction, tested); status changes only through the use cases (no generic PATCH of status).

## Step 2a.5: application (`crates/application/src/catalogue/`)

- Port `CatalogueStore`: one method per command, each one transaction (state + review row + audit + idempotency).
- Commands: `create_*` (draft), `update_draft` (`expected_version`), `submit`, `approve`, `reject` (comment required), `deactivate`.
- Queries: list (paginated, stable sort) and get. Operational users see `approved` only; `catalogue.draft` holders see drafts too.
- `approve` re-checks inside the transaction: complete fields, parents approved, no open duplicate flags, approver ≠ submitter.
- Permissions: `catalogue.read`, `catalogue.draft`, `catalogue.approve` already exist. **No new permission planned.**

**Built** (`crates/application/src/catalogue/`, `ports/catalogue.rs`):

- One generic port instead of six per-entity sets: `create_draft`, `update_draft` (drafts only, `expected_version`), `review` (submit/approve/reject/deactivate), `get`, `list` (by status, cursor page), `list_duplicate_flags`, `resolve_duplicate_flag`. Records and drafts are enums over the six kinds.
- Rules stay out of infrastructure: the store locks the row, loads a `ReviewContext` (status, makers, unapproved parents, blocking flags, missing parts) and calls `decide_review`, which runs the domain `review()` and then the approval preconditions.
- Input validation names the exact field, including nested ones (`ingredients[1].strength.per_unit`, `device_attributes.capacity.unit`).
- New `AppError` variants mapped now so the API match stays exhaustive: `SelfApproval` (403 `SELF_APPROVAL`) and `Precondition { code }` (409 `INCOMPLETE_RECORD`, `DUPLICATE_UNRESOLVED`).
- Added beyond the plan: resolving duplicate flags (`catalogue.approve`), else a flagged record could never be approved. A flag resolved as `duplicate` keeps blocking approval. Domain gained `CatalogueEntity`, `DuplicateResolution`, `DuplicateFlagId` and `sku_label`.
- Visibility: `catalogue.read` alone sees approved only; drafters and approvers see every status. Hidden records are 404; a hidden status filter returns an empty page.
- 2a.5 review:
  - Makers of a record cannot resolve its flag as `not_duplicate` (`decide_resolution`, `SELF_APPROVAL`); otherwise a steward could draft a copy and silence the flag.
  - Only flags raised *on* a record block it, not flags where it is the candidate; otherwise marking B a copy of A would block A forever.
  - Formulation drafts carry the entered ingredient order for the label, since the identity sorts by ID.
  - Brand and manufacturer must agree, a contract for 2a.6.
  - The duplicate-flag permission is checked explicitly.
  - Use-case tests run against a fake store.

## Step 2a.6: infrastructure

`crates/infrastructure/src/postgres/catalogue.rs`, following `organization.rs`: runtime SQL (ADR 0002), `SELECT … FOR UPDATE` on the record being transitioned, unique violations mapped to `DUPLICATE_CODE`.

**Built:**

- Every command is one transaction: row lock, rules from `medina_application::catalogue` (`ensure_draft`, `decide_review`, `decide_resolution`), state, review row, audit event and idempotency record.
- Makers come from `created_by`, `submitted_by` and the record's created/updated/submitted audit events.
- Labels are built from parent names on every write and rebuilt at approval.
- Duplicate flags (`same_identity`) are raised on the new or edited record; stale ones are dropped when a draft is edited.
- Catalogue commands need a signed-in user: an operator CLI actor is refused, since history names a person.
- Migration `20261118000003_catalogue_store.sql`:
  - `formulation_ingredients.position` (entered order; defaults to last);
  - `products.name` for devices and other goods;
  - a brand/manufacturer agreement trigger on products and brands.
- Tests: 11 store tests in `tests/e2e/tests/catalogue_store.rs` against real Postgres. Mutation checks confirmed that dropping the audit-event makers, or counting flags on both sides, fails a test.
- 2a.6 review:
  - Concurrent creates of the same identity could both miss each other (READ COMMITTED), leaving twins unflagged. Writers now take a transaction lock per identity key before searching; a deterministic race test fails without it.
  - Device keys include the device name, so different devices with the same attributes are not flagged.
  - Error wording fixed ("an ingredient").
  - The status filter compares enums, so the status index can be used.

## Step 2a.7: API (`/api/v1`)

| Route                                                                                                   | Permission                          |
| ------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| `GET/POST /ingredients`, `/manufacturers`, `/brands`, `/formulations`, `/products`, `/skus` | read / draft                        |
| `GET/PATCH /{collection}/{id}`                                                                        | read / draft (`expected_version`) |
| `POST /{collection}/{id}/submit`                                                                      | draft                               |
| `POST /{collection}/{id}/approve`, `/reject`                                                        | approve                             |
| `POST /{collection}/{id}/deactivate`                                                                  | approve                             |
| `POST /duplicate-flags/{id}/resolve`                                                                  | approve                             |

New error codes: `UNVERIFIED_SKU` (used later by stock and sales), `SELF_APPROVAL`, `INCOMPLETE_RECORD`, `DUPLICATE_UNRESOLVED`. Run `./scripts/openapi.sh`.

**Built** (`crates/api/src/routes/catalogue.rs`, `crates/api/src/dto/catalogue.rs`):

- Deviations from the table above:
  - Every route sits under `/api/v1/catalogue/`. This keeps generic `{collection}` routes clear of the top-level routes, and a static segment (`duplicate-flags`) still wins over `{collection}`.
  - Edits use `PUT` with the whole draft plus `expected_version`, not `PATCH`: a draft is validated as a complete record, so a partial patch would need a merge rule for nested ingredients.
  - Added `GET /catalogue/{collection}/{id}/duplicate-flags` (draft or approve) so a checker can see what blocks approval.
  - `UNVERIFIED_SKU` is not added yet; stock and sales will raise it.
- `{collection}` and `{step}` are enums; an unknown value returns 404. The body is parsed in the collection's shape, and unknown fields are refused with `VALIDATION_FAILED` naming the field.
- Creates and review steps require `Idempotency-Key`. The hash covers the collection, record ID and body, so one key cannot be replayed on another record.
- Responses carry `entity`, the record fields, `display_label` and the review state (status, version, who and when).
- OpenAPI: request bodies as `anyOf` of the six shapes (see review below); vocabularies listed as enums. A unit test fails if any `$ref` names an unregistered schema; path-only enums were missing at first.
- Tests: `tests/e2e/tests/catalogue.rs` starts with two API tests: ingredient to approved SKU (self-approval refused, readers see approved records only, unknown fields and versions checked), and a duplicate product blocked until a second user answers the flag. Mapping `approve` to `submit` in the route fails both. 2a.8 adds the full set.
- 2a.7 review:
  - The spec described create bodies as `oneOf`; a bare `{"name": …}` matches the ingredient, manufacturer and brand shapes, so a validating client rejected it. Replace bodies were `allOf` with shapes that refuse extra fields, so no body with `expected_version` could validate. Both schemas are now written by hand as `anyOf`, with `expected_version` inside every replace branch; unit tests guard both.
  - Bodies parsed from JSON values lost the field path on type errors (`gauge: "wide"` reported field `body`). Parsing now goes through `serde_path_to_error`, as `ApiJson` does: `device_attributes.gauge`, `ingredients[0].strength`.
  - The create idempotency hash covered the raw JSON, so a retry adding `"country_code": null` got `IDEMPOTENCY_CONFLICT`. It now hashes the parsed draft.
  - Left as is: review steps need a JSON body (`{}`), as increment 1 status actions do; flag resolution uses `expected_version` rather than `Idempotency-Key`, so a retried resolve answers `VERSION_CONFLICT`.

## Step 2a.8: tests (`tests/e2e/tests/catalogue.rs`)

- Full lifecycle: draft → submit → approve by a second steward; SKU visible to telesales only after approval.
- Drafter cannot approve own record (403 `SELF_APPROVAL`), even with `catalogue.approve`.
- Reject requires a comment and returns the record to draft; review history kept and append-only.
- Medicine without formulation and device with ingredients are both refused.
- Same name, different strength / release type / pack: separate records, not merged (Agent Instructions §17).
- Identical descriptions get a duplicate flag; approval blocked until resolved.
- Approving a SKU whose product is unapproved fails.
- Approved identity fields cannot be edited; stale version returns 409.
- Plus the standard set from the tracker: permission gates, cross-org 404, idempotency (replay, conflict, 8 concurrent), audit per command, two approvers racing, pagination.

**Built:** 17 API tests in `tests/e2e/tests/catalogue.rs`, covering every item above:

- Gate: a SKU is invisible to telesales as a draft and in review, visible once approved; telesales gets 403 on create, replace, review steps and duplicate flags. A user without catalogue permissions gets 403. A steward in another organization gets 404 on read, flags, review, replace, and on creating a product that points at our manufacturer.
- Review: reject and deactivate need a comment; reject returns the record to draft for the maker to fix; inactive records drop out of reader lists. History (`catalogue_reviews`) and audit events are checked in order.
- Rules: unapproved parents block a product's and a SKU's approval (`INCOMPLETE_RECORD`) until approved; records in review or approved cannot be edited; a stale version conflicts; medicine/device fields are checked by kind.
- Identity: different strength, release type or pack gives separate records with no flags; a true twin is flagged (control).
- Idempotency: create and review-step replays return the stored result; a reused key with another body or record conflicts; 8 concurrent creates with one key make one record. Two checkers approving at once: one wins, the other gets `INVALID_STATE`, one approval row.
- Audit: create, edit, submit, approve, reject, deactivate and flag resolution each leave one event naming the actor.
- Paging: oldest first, cursor until exhausted; bad `limit` or `status` is refused.
- Mutation checks, each failing its test: readers seeing every status; ignoring parent approval; loads ignoring the organization; the review-step key ignoring the record.
- 2a.8 review:
  - The racing-approvers test passed with the row lock removed: two requests joined in one task ran one after the other. The lifecycle trigger does not catch approved → approved, so both would have succeeded. Now eight approvals run on spawned tasks; without `FOR UPDATE` it fails 5 of 5 runs.
  - An answered duplicate flag could be answered again, so `duplicate` could be flipped to `not_duplicate` and unblock a confirmed copy. `decide_resolution` now refuses a flag that is not `open` (`INVALID_STATE`), and migration `20261119000001_duplicate_flag_answers.sql` adds a trigger refusing updates to answered flags. A wrong `duplicate` is undone by drafting the record again.
  - Added tests: a late replay of a review step returns the stored result after the record has moved on; another user's reuse of a key conflicts (increment 1 convention); a stale flag version conflicts; a confirmed duplicate stays blocked and can be rejected.
  - Accepted, not changed (decided 2026-11-19): editing a draft's identity away and back deletes a flag answered `duplicate` and raises a fresh `open` one. A checker other than the maker must still clear it, but the new flag does not show the earlier verdict; it remains in the audit trail (`catalogue.duplicate_flag.resolved`).

## Gate for 2a

A fully specified synthetic SKU (for example "Synthetic Amoxicillin 500 mg capsule, pack of 100") goes draft → approved through the API by two different users. Telesales can read it, cannot edit it, and can't see it before approval. Another organization gets 404. `check.sh` green.

**Met (2026-11-19):**
- Draft → approved by two users, invisible to telesales before approval, readable after, every write refused: `telesales_sees_a_sku_only_once_approved_and_cannot_change_it` (SKU of "Synthetic Amoxicillin 500 mg capsule"). The "pack of 100" factor arrives with packaging in 2b.
- Another organization gets 404 on every `{id}` route, including flag resolution: `another_organization_finds_nothing`.
- 403 on every route without its permission: `every_route_checks_its_permission`.
- `check.sh` green (see the work log).
