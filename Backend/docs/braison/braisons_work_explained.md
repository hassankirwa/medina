# Braison's work on Medina: an explanation

This document explains, in plain language, everything Braison (`notbraison`) has built on the Medina backend, slice by slice. It is updated after every significant piece of work, so the newest part is at the end.

Every section follows the same pattern. First, what was built and why. Then two notes:
- **Where in the code:** the files, functions and migrations that hold it.
- **How it was tested:** the tests that prove it works, and what they check.

The backend code lives in the `Backend/` folder of the repository and the screens of Part 8 in `Frontend/`; all of it is on `main`. Plans are in `Backend/docs/braison/`, decisions in `Backend/docs/adr/`, and every work session is logged in `Backend/docs/IMPLEMENTATION_STATUS.md`. One script, `./scripts/check.sh`, checks formatting, runs the Clippy linter, applies the database migrations, runs every test and confirms the API documentation is up to date. The latest run (14 December, the whole repository including Hassan's modules) had **800 tests passing**, none failing.

## Contents
1. [Slice 2a: the catalogue core](#part-1-slice-2a-the-catalogue-core) (merged)
2. [Slice 2b: packaging](#part-2-slice-2b-packaging) (in review)
3. [A change of plan: inventory first](#part-3-a-change-of-plan-inventory-first)
4. [Slice 2d, reduced: importing the client's lists](#part-4-slice-2d-reduced-importing-the-clients-lists) (done)
5. [Slice 2c, reduced: finding a product](#part-5-slice-2c-reduced-finding-a-product) (done)
6. [Increment 3, core: the stock ledger](#part-6-increment-3-core-the-stock-ledger) (done)
7. [Increment 7, core: suppliers, buying and receiving](#part-7-increment-7-core-suppliers-buying-and-receiving) (done)
8. [The procurement screens](#part-8-the-procurement-screens) (merged)
9. [One command for all demo data](#part-9-one-command-for-all-demo-data) (done)
10. [Key concepts](#key-concepts)
11. [Where things stand](#where-things-stand)

# Part 1: Slice 2a: the catalogue core

## The big picture

Medina is a pharmacy system. Before it can sell or count medicines, it needs a trusted list of exactly which medicines exist: the **catalogue**. Slice 2a built that list.

One rule shapes everything: **a mistake in the catalogue is dangerous.** If "Amoxicillin 500 mg" is accidentally saved as "250 mg", or the same medicine is entered twice, stock counts and sales go wrong. So the system never trusts one person's entry on its own.

> **Where in the code:** all of this lives in the `Backend/` folder of the repository, on the `braison` branch. The step-by-step plan is in `docs/braison/increment_2a_catalogue_core.md`, and every work session is logged in `docs/IMPLEMENTATION_STATUS.md`.
> **How it was tested:** everything is checked by one script, `./scripts/check.sh`. It checks formatting, runs the linter (Clippy, which flags suspicious code), applies the database migrations, runs every test, and confirms the API documentation is up to date. At the end of 2a it finished with **211 tests passing**.

## What the catalogue holds

Six kinds of records, built like Lego bricks:

| Record | Example | Built from |
|---|---|---|
| Ingredient | Amoxicillin | nothing |
| Manufacturer | Cosmos Ltd | nothing |
| Brand | Amoxil | a manufacturer |
| Formulation | Amoxicillin 500 mg capsule, oral | ingredients and strengths |
| Product | Amoxil 500 mg capsule by Cosmos | a formulation, manufacturer and brand |
| SKU (the thing on the shelf) | that product in a box, code `SKU-000123` | a product |

> **Where in the code:** each record kind has a database table, created in `migrations/20261118000001_catalogue_core.sql`, and a Rust type, defined in `crates/application/src/ports/catalogue.rs`. Labels such as "Amoxil (Amoxicillin 500 mg capsule)" are built from the parent records' names in `crates/domain/src/catalogue/identity.rs`.
> **How it was tested:** the API test `medicine_from_ingredient_to_sku` in `tests/e2e/tests/catalogue.rs` builds the whole chain, from ingredient to approved SKU, through real web requests. It then checks the labels and that the SKU received a `SKU-…` stock code.

## The "maker-checker" rule

Every record goes through a lifecycle, like a document that needs a signature:

```
draft → in_review → approved → inactive
          ↓ (rejected, with a reason)
        draft
```

- The **maker** writes a draft and submits it.
- A **checker**, who must be a *different person*, approves or rejects it.
- Anyone who wrote, edited or submitted a record cannot approve it. This is the "four-eyes" rule.
- Only **approved** records are visible to ordinary staff such as telesales.
- Once a record is approved, its important fields (strength, ingredients) are **frozen**.

> **Where in the code:** which status changes are allowed is defined in `crates/domain/src/catalogue/lifecycle.rs`. The "who may approve" decision is `decide_review` in `crates/application/src/catalogue/mod.rs`. The database enforces the same rules again with triggers in `migrations/20261118000002_catalogue_guards.sql`, so even buggy code cannot skip a step or rewrite an approved record.
> **How it was tested:**
> - **Unit tests** in `lifecycle.rs` try every status change. Unit tests are small checks that run in milliseconds with no database.
> - **Schema tests** in `tests/e2e/tests/catalogue_schema.rs` send raw SQL straight to the database to prove it refuses illegal changes on its own. Examples are `approved_identity_is_frozen` and `approver_cannot_be_the_submitter`.
> - **The API test `telesales_sees_a_sku_only_once_approved_and_cannot_change_it`** signs in as a telesales user. It checks that a draft SKU is invisible to them, appears once approved, and that every attempt they make to change it returns 403 Forbidden.

**Duplicate flags:** when someone drafts a product that looks identical to an existing one, the system does not merge them automatically. It raises a **flag**, and a person must answer "not a duplicate" or "yes, a duplicate" before approval is possible.

> **Where in the code:**
> - **Raising flags:** done by `refresh_flags` in `crates/infrastructure/src/postgres/catalogue.rs`. It compares each record's "identity key", a normalized fingerprint of what the record is.
> - **Answering flags:** checked by `decide_resolution` in the application layer. An answer is final; a later database trigger in `migrations/20261119000001_duplicate_flag_answers.sql` blocks anyone from changing it.
>
> **How it was tested:**
> - **`duplicate_flag_blocks_approval_until_answered`:** creates twin products and shows that approval returns `409 DUPLICATE_UNRESOLVED`. The maker cannot clear their own flag, and a second person can.
> - **`a_confirmed_duplicate_stays_blocked_and_flags_are_versioned`:** proves an answered flag cannot be flipped.
> - **`same_name_with_a_different_identity_stays_separate`:** checks the opposite case. 500 mg and 250 mg versions of the same medicine are *not* flagged.

## How the code is organized (layers)

Think of a restaurant:

1. **Domain (`crates/domain`):** the recipes. Pure rules with no database or internet, such as "a strength must be an exact positive number".
2. **Application (`crates/application`):** the head chef. It checks *who* may do *what* and applies the rules.
3. **Infrastructure (`crates/infrastructure`):** the kitchen and pantry. It saves to and reads from the PostgreSQL database.
4. **API (`crates/api`):** the waiter. It takes web requests such as `POST /api/v1/catalogue/ingredients`, passes them inward, and returns JSON.

Each layer only talks to the one beneath it, so the rules stay separate from the database code.

> **How it was tested:** each layer has its own kind of test.
> - **Domain:** unit tests in the same file as the rule.
> - **Application:** unit tests that use a *fake* in-memory store instead of a database.
> - **Infrastructure:** store tests in `tests/e2e/tests/catalogue_store.rs` against a real database.
> - **API:** end-to-end tests in `tests/e2e/tests/catalogue.rs`, which send real HTTP requests with signed test login tokens.
>
> The database tests use `#[sqlx::test]`, which creates a brand-new empty database for each test, applies all migrations, and deletes it afterwards. That keeps tests from interfering with each other.

## What each step did

**2a.1: Design decisions written down.** The lifecycle, the four-eyes rule, and "flag duplicates, never merge" were agreed. No code was written.
> **Where in the code:** `docs/adr/0009-catalogue-identity-and-approval.md`. An ADR is an "Architecture Decision Record", a short document explaining a decision and why it was made.
> **How it was tested:** nothing to test; this step was documentation only.

**2a.2: Exact numbers.** In normal computer maths, `0.1 + 0.2` is not exactly `0.3`, which is unacceptable for doses. A type that stores exact decimals was added.
> **Where in the code:** `PositiveAmount` in `crates/domain/src/shared/amount.rs`, built on the `rust_decimal` library. Amounts travel as text such as `"500"` in JSON, so they are never converted to inexact numbers.
> **How it was tested:** 8 unit tests feed it tricky inputs (zero, negatives, too many decimal places, `1.000…`) and check each is accepted or rejected correctly. The schema test `amounts_are_exact_and_never_rounded` checks the database stores them exactly too.

**2a.3: The domain rules.** The lifecycle, strengths, names and labels were written.
> **Where in the code:** `crates/domain/src/catalogue/`, which contains `lifecycle.rs`, `strength.rs`, `classification.rs`, `naming.rs` and `identity.rs`.
> **How it was tested:** about 30 unit tests, for example checking that "Amoxicillin 250 mg per 5 ml" is formatted correctly and that a medicine sent with device fields is rejected.

**2a.4: The database tables.** These were created by a "migration", a numbered SQL file run in order. Database-level guards were added as well.
> **Where in the code:** `migrations/20261118000001_catalogue_core.sql` (tables) and `20261118000002_catalogue_guards.sql` (safety triggers). Migrations are append-only, so a committed migration is never edited; fixes go in new files.
> **How it was tested:** the 14 schema tests in `catalogue_schema.rs`. One of them is a **race test**: two database connections try conflicting changes at the same moment, and the test proves the lock lets only one through.

**2a.5: The application layer.** Permissions, input checking, and the four-eyes decision were added.
> **Where in the code:** `crates/application/src/catalogue/mod.rs` (use cases and rules) and `input.rs` (checks every field and names the exact bad one, such as `ingredients[1].strength.per_unit`). New error types are in `crates/application/src/error.rs`.
> **How it was tested:** unit tests against a fake store, for example `makers_cannot_clear_their_own_duplicate_flag` and checks that a reader without permission gets "forbidden".

**2a.6: The database code.** This is the code that actually saves, loads and reviews records.
> **Where in the code:** `crates/infrastructure/src/postgres/catalogue.rs`, plus `migrations/20261118000003_catalogue_store.sql` (ingredient order, product names, and a check that a brand and manufacturer match).
> **How it was tested:** 12 store tests in `catalogue_store.rs` against real Postgres. One, `concurrent_twins_are_still_flagged`, holds one "twin" record uncommitted while a second is created, to prove the second still sees it.

**2a.7: The web API** and its documentation (OpenAPI), so a frontend can use it.
> **Where in the code:**
> - **Routes:** `crates/api/src/routes/catalogue.rs`, wired up in `crates/api/src/bootstrap.rs`.
> - **Request and response shapes:** `crates/api/src/dto/catalogue.rs`.
> - **Error codes:** mapped to HTTP status codes in `crates/api/src/errors.rs`.
> - **Documentation:** `docs/api/openapi.json`, regenerated with `./scripts/openapi.sh`.
>
> **How it was tested:** the unit test `schema_refs_resolve` checks the API documentation never points to a missing definition. Two DTO tests check the documented request bodies are actually valid. API tests such as `malformed_bodies_name_the_field` check the error messages.

**2a.8: A large set of automated tests** that call the API the way a real user would.
> **Where in the code:** `tests/e2e/tests/catalogue.rs`, which grew to 22 tests. Shared helpers such as "create a user with these roles" live in `tests/e2e/src/lib.rs`.
> **How it was tested:** this step *is* the tests. They were then checked with **mutation testing**: the real code was broken on purpose, for example by removing the organization filter, and the right test was confirmed to fail.

**2a.9: The remaining gaps** in the test checklist were filled, the docs were updated, and **Pull Request #2** was opened to merge everything into `main`.
> **Where in the code:** new tests in `catalogue.rs`, plus updates to `docs/IMPLEMENTATION_STATUS.md` and the plan files. The PR is [hassankirwa/medina#2](https://github.com/hassankirwa/medina/pull/2).
> **How it was tested:** the full `check.sh` run (211 tests), plus GitHub's CI. CI ("continuous integration") re-runs the checks on GitHub's servers, and both of its checks passed.

After almost every step a **review** was done, and those reviews found real bugs:
- **Duplicates slipping through:** two people creating the same product at the exact same moment could both miss each other.
- **Unclearable flags:** syringes and gloves were flagged as duplicates of each other, which would have blocked approving either.
- **Flags that could be undone:** a duplicate flag answered "duplicate" could later be flipped to "not duplicate".

> **How the fixes were tested:** each fix came with a test that **failed before the fix and passed after it**, which proves the test really detects the bug.

# Part 2: Slice 2b: packaging

## The big picture

Slice 2a gave Medina a trusted list of medicines, down to the SKU: the exact item on the shelf, such as "Amoxicillin 500 mg capsules". Slice 2b answers the next question: **how is that item counted, bought and scanned?**

A pharmacy buys amoxicillin by the carton, keeps it in packs, and may sell single capsules. Every one of those has to turn into the same number: how many capsules are in stock. Slice 2b built four things:

| Thing | Example | Purpose |
|---|---|---|
| Inventory unit | capsule, pack, carton, bottle | The words stock is counted and traded in |
| SKU unit (conversion) | 1 pack = 100 capsules; 1 carton = 2,000 capsules | Turning any unit into the base unit, exactly |
| Barcode | `036000291452` printed on the pack | Scanning a box finds the right SKU and unit |
| Alias | "Amoxil" as another name for amoxicillin | Staff can find an item by the name they know |

One rule shapes everything: **stock counts must never be rounded.** If "2.5 packs" were quietly rounded to 2 or 3, fifty capsules would appear or vanish. Medina refuses such a quantity instead.

> **Where in the code:** all of this is in the `Backend/` folder on the `braison` branch. The plan is `docs/braison/increment_2b_packaging.md`, the decisions are in `docs/adr/0010-packaging-units-and-conversions.md`, and every work session is logged in `docs/IMPLEMENTATION_STATUS.md`.
> **How it was tested:** `./scripts/check.sh` (formatting, the Clippy linter, database migrations, every test, and an up-to-date check of the API documentation) finished with **273 tests passing** at the end of 2b.

## The base unit and exact conversions

Every SKU has one **base unit**: the smallest thing it is counted in. For amoxicillin capsules it is `capsule`. Every other unit is stored as a whole-number factor to that base unit:

```
pack   = 100 capsules
carton = 2,000 capsules   (described to staff as "20 packs of 100", but stored as 2,000)
```

Storing every unit directly against the base unit, rather than "a carton is 20 packs", means a change to the pack can never silently change the carton. The arithmetic is then plain multiplication of whole numbers:

- 10 packs → 1,000 capsules
- 12 cartons → 24,000 capsules
- 975 capsules → not a whole number of packs, so asking for "975 capsules in packs" is refused, not rounded down to 9

A 60 mL bottle of syrup has base unit `bottle`. The 60 mL is information printed on the SKU; it is **not** 60 stock units. Selling syrup by the millilitre needs extra configuration that does not exist yet, so for now every base unit must be something counted in whole pieces (a "discrete" unit).

> **Where in the code:** `Conversion`, `DiscreteQuantity` and `BaseQuantity` in `crates/domain/src/catalogue/packaging.rs`. `Conversion::to_base` multiplies with overflow checks and refuses any remainder. `BaseQuantity` is a separate type, so pack counts cannot be added to capsule counts by mistake, and it is capped so it always fits the database's 64-bit integer column.
> **How it was tested:** unit tests in the same file use the knowledge base's own examples (`packs_and_cartons_convert_exactly`, `a_bottle_is_one_unit_whatever_it_holds`, `fractional_counts_are_refused_not_rounded`). `round_trips_and_sums_are_exact` tries ten pack sizes from 1 to 2,000 with every quantity from 1 to 500 and checks that converting there and back always returns the starting number. Text such as `1_000`, `+5` or `1e3` is refused as a quantity (`quantities_use_the_plain_amount_grammar`).

## Who decides: every packaging item is reviewed

A wrong pack size is as dangerous as a wrong strength, so 2b reuses 2a's maker-checker rule. Each **unit version**, **barcode** and **alias** is its own record with the same lifecycle:

```
draft → in_review → approved → inactive
```

The person who drafted, edited or submitted an item can never approve it. Adding a carton to an already-approved SKU later still needs a second person, but does not reopen the SKU.

Once a SKU leaves draft, its base unit is **locked**: changing it would change the meaning of every count. Attempting it returns `409 BASE_UNIT_LOCKED`.

> **Where in the code:** units, barcodes and aliases became three more record kinds (`CatalogueEntity::SkuUom`, `Barcode`, `Alias` in `crates/domain/src/catalogue/lifecycle.rs`), so create, edit, submit, approve, reject, deactivate, idempotency and audit all run through 2a's existing code. The packaging-specific rules are in `crates/application/src/catalogue/packaging.rs`, for example `decide_base_unit_change` and `check_unit_factor`. The database repeats the rules with triggers in `migrations/20261120000001_catalogue_packaging.sql`.
> **How it was tested:**
> - **Schema tests** in `tests/e2e/tests/packaging_schema.rs` write raw SQL to prove the database refuses on its own, for example `packaging_records_follow_the_review_rules` (no self-approval, nothing changes after submission).
> - **API tests** in `tests/e2e/tests/packaging.rs`, for example `the_base_unit_locks_when_the_sku_leaves_draft`.
> - **The gate test** `amoxicillin_is_counted_in_capsules_packs_and_cartons` builds the full synthetic example: capsule base unit, pack of 100, carton of 2,000, a GTIN on the pack and an approved alias, each approved by the second steward. It then converts 10 packs to 1,000 capsules and 12 cartons to 24,000, and checks that 2.5 packs is refused with `QUANTITY_PRECISION`.

## Versions: changing a pack size without rewriting history

Suppliers change pack sizes. If a pack goes from 100 to 50 capsules, old stock records must still mean 100. So a unit's factor is never edited once approved. Instead a **new version** is created, reviewed, and approved; approving it retires the old version in the same step. The old version stays readable, so later stock documents can record exactly which version they used.

> **Where in the code:** the store numbers new versions (last version + 1) in `write_sku_uom`, and `retire_superseded_unit` retires the old version when the new one is approved, with its own review row ("superseded by version 2") and audit event. Both are in `crates/infrastructure/src/postgres/catalogue.rs`. In the database, unique indexes allow at most one approved and one pending version per SKU and unit.
> **How it was tested:** `a_new_factor_is_a_new_version_and_the_old_one_stays_readable` (API) and `one_version_in_use_and_one_being_prepared` (schema). `concurrent_approvals_of_a_new_version_with_one_key_supersede_once` sends eight identical approvals at once and checks that the old version is retired exactly once.

## Selling and buying rules (break-pack stays off)

Each unit says whether it may be sold (`can_sell`), bought (`can_purchase`), and in what multiple (`order_multiple`). Opening a pack to sell single capsules ("break-pack") is a business decision that has not been made, so it stays disabled unless a unit explicitly allows it.

A conversion endpoint, `GET /api/v1/catalogue/conversions`, answers "how many base units is this quantity, in this unit, for this use?" before any stock is moved. That is where `QUANTITY_PRECISION` and `INVALID_UOM` (the unit is not allowed for that use, or the quantity is off the multiple) show up.

> **Where in the code:** `UnitRules::check` in the domain module, and `convert` and `convert_quantity` in `crates/application/src/catalogue/packaging.rs`.
> **How it was tested:** `break_pack_and_order_multiples_are_enforced` (unit test) and `units_need_an_approved_sku_a_listed_code_and_a_base_of_one` (API).

## Barcodes

A barcode is stored **as text, exactly as printed**, so `00123` stays `00123` instead of becoming the number 123. Standard retail barcodes (GTIN-8, 12, 13 and 14) end in a check digit, a small checksum that catches mistyped digits; Medina rejects a GTIN whose check digit does not match.

The same pack can be read as a 12-digit UPC-A or a 13-digit EAN-13 (`036000291452` and `0036000291452`). A scanner reports only the digits, so Medina compares barcodes by a **lookup key**: a valid GTIN is padded to 14 digits, anything else is kept as printed. Both readings above get the same key.

A barcode can be active on only one SKU per organization, so a scan never finds two items. Suppliers do reuse codes, so once a barcode is deactivated its number may go on another SKU.

> **Where in the code:** `Barcode::parse` and `barcode_key` in `crates/domain/src/catalogue/packaging.rs`. The database computes the same key itself, as a generated column built from an SQL `barcode_key` function, and a unique index on approved barcodes enforces "one active SKU per code". Creating a barcode takes a short lock on that code (an advisory lock), so two stewards adding it at the same moment cannot both succeed; the loser gets `409 DUPLICATE_BARCODE`.
> **How it was tested:**
> - `barcodes_are_checked_and_keyed_like_the_domain` (schema) feeds the same codes to the Rust and SQL key functions and checks they agree.
> - `an_active_barcode_finds_one_sku_and_is_reusable_once_retired` (schema) and `a_barcode_belongs_to_one_active_unit_in_the_organization` (API) cover the UPC-A/EAN-13 clash and reuse after deactivation.
> - `stewards_racing_on_one_barcode_unit_or_alias_leave_one` (API) sends eight creates at once, half typing the code as UPC-A and half as EAN-13, and checks exactly one succeeds.

A barcode is printed on a particular unit (the pack, not the carton), so it also needs an approved version of that unit. A unit that still carries approved barcodes cannot lose its last approved version; trying returns `409 UNIT_IN_USE`.

> **Where in the code:** migration `20261120000002_packaging_unit_barcodes.sql`. It holds a lock on the unit while a barcode is approved, and a check that runs when the transaction commits (a deferred constraint trigger), so replacing a version in one step still works.
> **How it was tested:** `a_barcoded_unit_keeps_an_approved_version` (schema) and `a_unit_retired_while_a_barcode_is_approved_waits_and_is_refused`, which runs two database transactions against each other and fails if the lock is removed.

## Aliases

An alias is another name for an ingredient, brand, product or SKU, for example a nickname used by staff or wording from a supplier's price list. Each alias records its **source** (`staff`, `legacy_import` or `supplier`) so imported wording is never confused with names staff chose. The same alias may belong to different owners, because "Amoxil" might be both a brand and a nickname; search (slice 2c) will show both rather than guess. Ordinary staff see an alias only once it is approved.

> **Where in the code:** the `aliases` table in `migrations/20261120000001_catalogue_packaging.sql` has one column per kind of owner, with a check that exactly one is filled, so every alias points at a real record.
> **How it was tested:** `an_alias_has_one_approved_owner` and `every_alias_owner_must_be_approved_first` (schema), and `an_alias_is_searchable_by_operational_users_only_once_approved` (API), which signs in as telesales and checks a draft alias is invisible.

## What each step did

**2b.0: Design decisions.** Four questions were settled: each packaging item is reviewed on its own; units come from an organization list; every conversion is a whole-number factor to the base unit; a barcode can be reused once deactivated.
> **Where in the code:** `docs/adr/0010-packaging-units-and-conversions.md`, and a decisions table at the top of the 2b plan.
> **How it was tested:** documentation only.

**2b.1: Domain types.** The exact arithmetic and validation, with no database: unit codes, conversions, quantities, selling rules and barcodes.
> **Where in the code:** `crates/domain/src/catalogue/packaging.rs`. 2a's check for a valid base unit now reuses `UnitCode`, so the rule exists in one place.
> **How it was tested:** 14 unit tests. The **review** found four bugs, each shown with a probe before fixing: quantity text accepted `1_000`, `+5` and `1e3`; a converted quantity could exceed the database column; the barcode key depended on the type the user chose, so one printed code could be active on two SKUs; and the "base unit must be discrete" rule had no check.

**2b.2: Database tables.** The unit list (seeded with unit names for every organization, including new ones), SKU units, barcodes and aliases, with their guards. `skus.base_unit` became a link to the unit list.
> **Where in the code:** `migrations/20261120000001_catalogue_packaging.sql`, documented in `docs/data_dictionary.md`. The existing `base_unit` column already used the same codes, so it gained a foreign key instead of needing a new column.
> **How it was tested:** schema tests in `packaging_schema.rs` (13 after the review). The **review** found that a barcode could be left on a unit with no approved version, either by retiring the unit or by a race, and that the alias rule had only been tested for ingredients. Both were fixed in migration `…02` with new tests.

**2b.3: Application, database code and API.** The three record kinds were plugged into 2a's machinery, under the existing catalogue routes: `/api/v1/catalogue/uoms`, `/barcodes` and `/aliases`, with `?parent_id=` to list one SKU's units or barcodes. The conversion endpoint and new error codes (`INVALID_UOM`, `QUANTITY_PRECISION`, `DUPLICATE_BARCODE`, `BASE_UNIT_LOCKED`, `UNIT_IN_USE`) were added.
> **Where in the code:** rules in `crates/application/src/catalogue/packaging.rs`; saving, versioning and locking in `crates/infrastructure/src/postgres/catalogue.rs`; routes in `crates/api/src/routes/catalogue.rs`; migration `20261120000003_packaging_review_entities.sql` lets review history name the new kinds. The API documentation (`docs/api/openapi.json`) was regenerated.
> **How it was tested:** 13 application unit tests, 2 store unit tests and the first API tests in `packaging.rs`. The **review** found three problems: an approval that lost a race returned a 500 error instead of `409`; a barcode approval waiting on a unit that was being replaced failed instead of using the new version; and a barcode could be approved on a deactivated SKU. They were fixed in migration `20261120000004_packaging_parent_guards.sql`, each with a test.

**2b.4: Completing the test checklist.** Eight API tests cover, for units, barcodes and aliases alike: permissions on every route, another organization seeing nothing, retries with the same key, eight simultaneous requests, stale versions, one audit event per action, and paging. The gate test passes.
> **Where in the code:** `tests/e2e/tests/packaging.rs`, plus the plan, tracker and status file.
> **How it was tested:** this step *is* the tests. Mutation checks broke the code on purpose (removing the barcode lock, the organization filter on conversions, and others) and confirmed a test failed each time. The review added one more race test: eight identical approvals of a new unit version.

# Part 3: A change of plan: inventory first

On 23 November 2026 the delivery order changed, after a call with Hassan. Instead of building sales first, Medina closes the **inventory side** first: importing the catalogue, search, the stock ledger, then suppliers, purchasing and goods receiving. Customers, pricing and sales come after.

A first **prototype is due on 5 December 2026**. By then, staff should be able to search a product and see its stock status. Dummy suppliers (marked synthetic), purchase orders approved by a second person, and goods receiving with batch and expiry dates should put stock into the ledger. Sales orders, offline branches, stock valuation, transfers and planning are not in the prototype.

The client also sent its real **product list**: about 5,000 products, with about 3,000 more to follow. The file is confidential, so it is never committed to the repository; only counts and shapes are recorded. The current system's database structure was also mapped onto Medina's plan, and the gaps it showed (prescriptions, accounting, controlled drugs, sales reps, receiving against a delivery note or an invoice) were recorded as open business decisions.

> **Where in the code:** no code. The decisions are BD-22 (delivery order) and BD-31 (prototype scope) in `docs/BUSINESS_DECISIONS.md`. The mapping of the current system is `docs/legacy_system_scope.md`, and the confidential files are listed in `.gitignore`.
> **How it was tested:** documentation only.

# Part 4: Slice 2d, reduced: importing the client's lists

## The big picture

The original 2d plan expected the old system's stock workbook. What arrived instead was a product list that is missing much of what 2a requires. Each row gives a product name, generic name, one strength, a dosage form and a drug class. It has **no manufacturer, no route** (oral, topical…), **no release type**, and for combination medicines (about 46% of rows) only one strength for several ingredients.

Medina must never invent facts, so it cannot guess the manufacturer or split a strength by guesswork. The reduced 2d therefore works like a careful clerk:
1. **Keep** every raw row exactly as received.
2. **Read** what each row clearly says, using rules a second steward has approved.
3. **Draft** catalogue records only from rows that are clean.
4. **List** every other row for a person, with the reason it needs one.

Nothing an import creates is approved automatically; drafts go through the same four-eyes review as anything typed by hand.

> **Where in the code:** the decisions are in `docs/adr/0011-catalogue-list-import-and-unverified-manufacturers.md`; the plan is the "Reduced 2d" section of `docs/braison/increment_2d_import_staging.md`.
> **How it was tested:** each step below has its own tests, all with synthetic rows. The real file is never used in tests.

## What each step did

**2d.R1: Products with an unverified manufacturer.** Since 2a required a manufacturer on every product, no product from the list could ever be approved. A product may now have **no manufacturer yet**, as long as it keeps the client's original wording (`original_label`). That wording stands in for the manufacturer in the duplicate check: two unverified products with the same shape and the same wording are flagged for a person; different wording is not. Every response says `manufacturer_verified: false`, so screens can show it.
> **Where in the code:** migration `20261123000001_unverified_manufacturer.sql` makes `products.manufacturer_id` optional and requires the source wording when it is missing. The domain type `Maker` in `crates/domain/src/catalogue/identity.rs` is either a manufacturer or the source wording, and feeds the product's duplicate key. The API field is `ProductDto.manufacturer_verified`.
> **How it was tested:** the domain test `an_unverified_maker_is_keyed_by_its_source_wording`, the schema test `an_unverified_product_keeps_its_source_and_any_brand_owner`, and the API test `an_unverified_product_is_known_by_its_source_wording`. That API test found a real bug in 2a's approval guard, which read a missing manufacturer as "not approved", so no unverified product could be approved; it was fixed in the same migration. Nine mutations were tried, and eight failed a test; the ninth was backed by a database guard that gives the same answer.

**2d.R2: Staging a file.** Uploading a file creates an **import run**: the file's name, its SHA-256 fingerprint (a hash that changes if a single byte changes), and every raw row with its row number and line in the file. The same file uploaded again returns the first run and writes nothing, so re-importing can never create duplicates. Rows are append-only; nobody can edit what was received.
> **Where in the code:** migration `20261123000002_import_staging.sql` (tables `import_runs` and `import_rows`, and the permission `imports.stage` for catalogue stewards). `read_csv` and `stage_catalogue_list` in `crates/application/src/imports.rs` read the CSV within size limits and hash it. The Postgres store, `stage` in `crates/infrastructure/src/postgres/imports.rs`, saves the run, its rows and the audit event in one transaction.
> **How it was tested:** nine application unit tests (quoted commas, line breaks inside cells, blank lines, oversized files, repeated column names) and eight database tests in `tests/e2e/tests/imports.rs`, for example `the_same_file_again_returns_the_first_run_and_writes_nothing`, `concurrent_stages_of_one_file_make_one_run` and `staged_rows_and_files_cannot_be_changed`. Of 23 mutations, 22 failed a test; the survivor showed a line of code was redundant, and it was removed.

**2d.R3: Reading the rows.** A parser reads each row: generic names (split on `+`, `/`, `and`…), strengths and unit spellings (`MG`, `MCG`, `ML`, `IU`, concentrations such as `MG/5ML`), devices, and other goods. The route and release type come from a small **mapping table**: "tablet" means tablet, oral, immediate release. A steward proposes each mapping and a second steward approves it, once, instead of anyone deciding row by row. Rows the parser cannot read with certainty get a **review reason** instead of a guess, for example:
- `strength_count_mismatch`: one strength given for a combination of two ingredients;
- `unit_ambiguous`: "5 / 1 MG / ML" could mean two different things;
- `release_type_in_name`: the name says "SR" (slow release) but the approved mapping says immediate release.

Pack counts written in names ("30 tabs") are deliberately not read: pack sizes are reviewed SKU units from 2b. A summary lists the unmapped dosage-form wordings, most common first, so stewards know what to map next.
> **Where in the code:** migration `20261123000003_import_parsing.sql` (tables `import_form_mappings` and `import_row_results`). The parser is `parse_row` in `crates/domain/src/catalogue/list_import.rs`, pure functions with no database. `decide_parse` and `parse_rows` in `crates/application/src/imports.rs` apply the approved mappings. The store's `parse_run` saves the results in one transaction.
> **How it was tested:** 11 domain and 7 application unit tests, and 8 database tests in `tests/e2e/tests/import_parsing.rs`, for example `a_second_steward_approves_a_mapping`, `parsing_reads_rows_with_approved_mappings_only` and `parsing_again_after_more_approvals_replaces_the_results`. Of 37 mutations, 36 failed a test. Earlier survivors led to removing two redundant parser checks, strengthening three tests, and replacing an ordering that depended on hashing with a stable sort.

**2d.R4a: Importing the manufacturer list.** The client then sent its old system's manufacturer list: a code and a name for each manufacturer. Each row becomes a **manufacturer draft** that keeps its legacy code, reviewed like any other draft. When a code was already imported, or a manufacturer with the same name exists, the import links to that record instead of creating a second one. The list does not say which manufacturer makes which product, so products stay unverified until the client's item export arrives; names inside product labels are not used to guess.
> **Where in the code:** migration `20261124000001_import_drafts.sql` (import kind `manufacturer_list`, table `import_row_records` linking each legacy code to one record). The parser is `crates/domain/src/catalogue/manufacturer_import.rs`; `decide_draft` and `draft_from_run` are in `crates/application/src/imports.rs`; the store's `draft_run` does the linking. New drafts go through `insert_draft` in `crates/infrastructure/src/postgres/catalogue.rs`, the same function the API's create uses, so duplicate flags and audit events are identical to hand-made drafts.
> **How it was tested:** 4 domain, 4 application and 4 database tests in `tests/e2e/tests/import_drafting.rs`, for example `a_manufacturer_list_becomes_drafts_with_their_legacy_codes` and `a_later_file_links_codes_it_already_knows`. All 17 mutations failed a test; the one that survived at first exposed a test row that matched by name as well as by code, and the test was tightened.

**2d.R4b: Turning product rows into drafts.** Each clean row of the product list now becomes catalogue drafts. For a medicine, the import looks up each ingredient by name and drafts only the ones the catalogue does not have yet. It then does the same for the formulation (the ingredients with their strengths, the dosage form, route and release type), and finally for the product itself. Every product is drafted **without a manufacturer** ("unverified"), keeping the row's label as its source wording, because the list does not say who makes what. Devices and other goods become products named by their label; a device also keeps its size as written. A record the catalogue already has is linked, not drafted again: the same row in a later file creates nothing new. A withdrawn (inactive) formulation or product is never reused, and an approved one is preferred over a draft twin. The parser was also tightened so it never hands over a row the catalogue would refuse, such as more than 20 ingredients or a device name over 200 characters; those rows go to review instead.
> **Where in the code:** migration `20261124000002_import_product_drafts.sql` adds a `position` to `import_row_records`, so a combination row can record each of its ingredients. The pure builders `ingredient_draft`, `formulation_draft` and `product_draft` are in `crates/application/src/imports.rs`. The lookups and drafting are in the `Drafter` helper of `crates/infrastructure/src/postgres/imports.rs`, which again creates drafts through the catalogue's own `insert_draft`. The tightened parser checks are in `crates/domain/src/catalogue/list_import.rs`. The run's summary now also counts new drafts by kind (`created`).
> **How it was tested:** 1 more domain test (`candidates_fit_the_catalogue_limits`), 2 application tests (`a_medicine_row_gives_its_ingredients_and_formulation`, `products_are_drafted_unverified_with_their_source_wording`) and 3 database tests in `tests/e2e/tests/import_drafting.rs`: `a_product_list_becomes_unverified_product_drafts`, `an_approved_record_is_linked_and_an_inactive_one_is_not` and `a_later_product_list_drafts_only_what_is_new`. All 17 mutations failed a test.

**2d.R4c: Approving a whole import at once.** Thousands of drafts cannot be approved one click at a time, so a run's drafts can now be handled in two batch steps. The steward who drafted them **submits** them all; a **second steward approves** them all. Each record still goes through exactly the same review as a single one, so the four-eyes rule holds record by record: whoever drafted a record cannot approve it, even in a batch. Records are taken parents first (ingredients before formulations, formulations before products), so one batch can approve a whole chain. A record that cannot be approved yet is not an error for the whole batch: it is left as it was and listed with a reason, for example an open duplicate flag, or a parent (such as an ingredient made by hand) that is not approved yet. Its product then waits too. Once a person settles that, running the batch again finishes the job; records already approved are simply counted and left alone.
> **Where in the code:** `review_run` in `crates/infrastructure/src/postgres/imports.rs` walks the run's drafted records inside one database transaction, giving each record its own savepoint (a mini-transaction that can be undone on its own). It calls `apply_review` in `crates/infrastructure/src/postgres/catalogue.rs`, the review step extracted so the API's single review and the batch share it. The rules `decide_batch` and `left_out_code` and the use cases `submit_run` and `approve_run` are in `crates/application/src/imports.rs`.
> **How it was tested:** 3 application tests (`batch_steps_follow_drafting`, `only_refusals_about_one_record_leave_it_out`, `the_maker_submits_and_a_second_steward_approves_a_run`) and 3 database tests in `tests/e2e/tests/import_drafting.rs`: `a_second_steward_approves_a_run_parents_first`, `a_record_with_an_open_duplicate_flag_is_left_out` and `only_a_drafted_run_in_the_organization_is_reviewed_once_per_key`. Mutations: 12 mutations, all fail a test.

**2d.R5: Imports over the web API.** Everything above can now be done through web requests, so the frontend can offer it. A steward uploads the CSV file itself as the request body, then follows the steps: map the dosage-form wordings (a second steward approves each mapping), parse, look through the rows that need review, draft, submit, and finally a second steward approves the batch. Each step is a separate request, checked against the run's version or an idempotency key so a double click does nothing twice. The upload has its own size limit (20 MiB, the file limit) instead of the small limit other requests have. There is no command-line tool for imports, by decision: every step must be taken by a named person (for the four-eyes rule), and the command-line tool acts as an anonymous "operator". Letting it pretend to be a steward would make the audit trail name the wrong person, so imports, including the rehearsal on the real file, go through the API.
> **Where in the code:** the routes are in `crates/api/src/routes/imports.rs` and the response shapes in `crates/api/src/dto/imports.rs`; they are registered in `crates/api/src/bootstrap.rs` and documented in `docs/api/openapi.json` under the `imports` tag.
> **How it was tested:** 3 API tests in `tests/e2e/tests/imports_api.rs`: `a_product_list_goes_from_upload_to_approved_drafts` (the whole path, ending with three approved products marked "manufacturer unverified"), `imports_are_for_stewards_of_the_organization` (who may call what, version and order checks) and `uploads_are_csv_up_to_the_file_limit` (non-UTF-8 text refused, a 300 KiB file accepted, a file over 20 MiB refused). Mutations: 7 mutations, all fail a test.

**2d.R6: A rehearsal on the real file.** The whole import was run on the client's real product list, through the web API, on a throwaway database, with two test stewards. Only counts were recorded; the file itself never enters the repository. The list has 4,996 rows. 1,928 rows became candidates and 3,068 stayed in review, mostly because their dosage-form wording is too vague (for example "tablet / capsule", or "injection" with no route) or because no strength is given. Drafting created 1,870 products, 1,064 formulations and 567 ingredients, and a second steward approved all of them in one batch, with nothing left out. The finding to act on is speed: drafting, submitting and approving each take about 20 seconds, close to the 30-second limit a web request has, so a much bigger list would need these steps to run in the background. The dosage-form mappings used were Claude's proposals and still need a real steward to check them.
> **Where in the code:** the rehearsal is `tests/e2e/tests/rehearsal.rs`, a test that only runs when asked for and when given the file's location.
> **How it was tested:** it is itself the check: it passed in 64 seconds, and its counts are recorded in the 2d plan.

**2d.R7: The slow steps run in the background.** Acting on what the rehearsal found, drafting, submitting and approving no longer happen inside the web request. When a steward asks for one of them, the system checks straight away whether it is allowed (the right permissions, the run in the right state, no other step of the same import still running), writes the request down as a "step" and puts a job in the queue, then answers at once (in about 20 milliseconds). The background worker picks the job up and does the work as the steward who asked, so the drafts and the audit trail still name that person. The frontend checks the step until it says "done" (with the counts) or "failed" (with the reason, for example that the import was changed in the meantime). If the worker hits an unexpected error it tries again a few times, and if it still fails the step is marked failed so the import is not stuck. On the real file, the worker took about 20 to 23 seconds per step, and nobody waits on a web request for it any more. This changes the API for Hassan's frontend: these three requests now return a step to follow instead of the result.
> **Where in the code:** the table is in `migrations/20261124000003_import_steps.sql`; asking for and running steps is in `crates/infrastructure/src/postgres/imports.rs` (`request_step`, `run_step`), the worker's job handler is `ImportStepHandler` in `crates/application/src/imports.rs`, registered in `crates/worker/src/main.rs`; the new API routes are in `crates/api/src/routes/imports.rs`.
> **How it was tested:** new tests in `tests/e2e/tests/import_drafting.rs` (`a_step_is_queued_as_a_job_and_runs_as_the_steward_who_asked`, `a_step_refused_when_it_runs_is_kept_failed_and_frees_the_run`) and in `crates/application/src/imports.rs` (permissions, error codes, and the handler's retries); the API test now follows each step through the worker. The rehearsal on the real file was run again with the same counts. Mutations: 14 mutations, all fail a test.

The prototype gate: importing the same file twice creates nothing new; combinations, unmapped dosage forms and unnamed devices stay in review; clean rows become drafts approved in batches; and nothing is invented.

# Part 5: Slice 2c, reduced: finding a product

## The big picture

For the 5 December prototype, a telesales agent on the phone must type what the caller says and find the product. The reduced search does that for **approved products** only: drafts never appear. It looks at four things a caller might say: the product's name, the client's original wording, the brand, and the generic (active ingredient) name, plus the WHO **ATC code**, an international code that groups medicines by what they treat (`J01` is "antibacterials for systemic use", `J01CA04` is amoxicillin).

Every result says **how well** it matched and **on what**, best first:
1. **ATC code:** the query is a code, and the product's code falls in it (`J01` finds every `J01…` product).
2. **Exact:** a name equals what was typed, ignoring capitals, spaces and punctuation ("co-trimoxazole" equals "Co Trimoxazole").
3. **Prefix:** a name starts with what was typed ("amox" finds "Amoxicillin…").
4. **All words:** every word typed starts a word in the product's names, in any order ("500 amoxicillin").

There is no "close enough" matching: a typo finds nothing rather than the wrong medicine. Numbers are never cut, so typing "500" never finds a 5000 mg product. Each result also lists the product's approved stock items (SKUs); products imported from the list have none yet, because pack sizes are not in the list and are decided with purchase orders. Stock levels are not shown yet: stock is tracked from increment 3, and the response leaves them out rather than showing a misleading zero.

The import was also taught to keep a product's ATC code: when the list's ATC cell holds exactly one valid code, the medicine keeps it. A cell with several codes or extra words is left empty rather than guessed; the row is still imported.

> **Where in the code:** migration `migrations/20261125000001_catalogue_search.sql` adds `products.atc_code`, the function `catalogue_search_text` that puts text in "search form" (lower case, punctuation as spaces), the function `catalogue_search_prefix` that refuses to cut a number, and search-form columns that the database keeps up to date itself. The ATC code type is `AtcCode` in `crates/domain/src/catalogue/atc.rs`. The search contract is `crates/application/src/ports/search.rs`, the permission and input checks are `crates/application/src/catalogue/search.rs`, and the single SQL query that ranks results is in `crates/infrastructure/src/postgres/search.rs`. The web route is `GET /api/v1/catalogue/search` in `crates/api/src/routes/search.rs`, with response shapes in `crates/api/src/dto/search.rs`.
> **How it was tested:** `tests/e2e/tests/search.rs` builds a small synthetic catalogue (made-up names such as "Synthamox" and "Moxitest") and checks each tier, the order of results, that drafts and draft SKUs never appear, that "500" does not find "5000", that a partial code like "J0" finds nothing, that a full page says more matched, and that bad queries and users without catalogue access are refused. The import test checks a row's ATC code is kept, and domain tests check which ATC cells are read. Mutations: 17 mutations, 16 fail a test; the one survivor only changes which label ("name" or "brand") is reported when both match exactly.

# Part 6: Increment 3, core: the stock ledger

## The big picture

The stock ledger is where Medina keeps track of how much of each product is where. It works like a bank account: nobody types in a balance. Every change of stock is written down as a **posting** (like a bank transaction): goods received, goods issued, stock moved from quarantine to sellable, a correction. Each posting has lines (**entries**) saying "plus 100 capsules of batch AB123 in the main store, sellable" or "minus 3". The balance is simply the sum of those lines, and the database keeps it up to date itself, in the same step as the posting.

The rules that make stock trustworthy are enforced by the database itself, so no part of the program, no script and no future feature can break them:
- **Nothing posted is ever changed or deleted.** A mistake is corrected by a new posting (a reversal or an adjustment, with a reason), so the history always shows what happened.
- **Stock can never go below zero.** If two people try to sell the last 3 units at the same moment, one waits for the other, and the second is told there is not enough stock.
- **All or nothing.** If one line of a posting fails, none of it happens.
- **Stock is kept in separate "buckets"**: sellable (available), quarantine (waiting for a quality check), damaged and expired. A unit is in exactly one of them.
- **Expired stock is never sold or made sellable**, even before anyone moves it to the expired bucket. A batch counts as expired from its expiry date, in the branch's own time zone. When a pack shows only a month ("03/2027"), the system treats it as expiring at the start of that month, the safe reading, until Medina decides its rule (BD-09).
- **Each site keeps its own stock.** A posting belongs to one branch (or the main warehouse), and every line must be in a location of that branch. Each site numbers its postings 1, 2, 3… with no gaps, which is what the planned offline branch computers need to sync later (ADR 0006).
- **A document is posted once.** The same goods receipt can never be posted twice, whatever happens with retries.

**Step 3.1 (done)** built these tables and rules in the database. **Step 3.2 (done)** added the program code that creates postings. **Step 3.3 (done)** added the web API. **Step 3.4 (done)** shows stock in product search, which completes the core of the ledger.

> **Where in the code:** the decisions are in `docs/adr/0012-stock-ledger-core.md` and the plan in `docs/braison/increment_3_stock_ledger.md`. Everything for step 3.1 is in one migration, `migrations/20261126000001_stock_ledger.sql`: the tables `batches`, `inventory_postings`, `inventory_entries` and `stock_balances`; the trigger that updates balances from each entry; the triggers that refuse edits; the check that runs when a posting is saved; and the function `stock_ledger_differences`, which lists any balance that does not match its history (it should always be empty).
> **How it was tested:** 9 tests in `tests/e2e/tests/ledger_schema.rs` write straight to the database, going around the program on purpose, to prove the database itself holds the rules. For example, `concurrent_issues_never_take_more_than_there_is` sends 12 simultaneous one-unit sales against 5 units and checks that exactly 5 succeed. `posted_history_is_fixed_and_balances_change_only_through_postings` tries to edit, delete and wipe history and balances, and is refused every time. The migration was broken on purpose in 27 different ways, and every one was caught by a test.

## Step 3.2: the posting service

Every stock change now goes through one piece of code, the **posting service**. Goods receiving, sales, quality checks, corrections and reversals will all call it, so none of them can skip a rule. When it is asked to post, it does everything in one database transaction (all or nothing):

1. **Checks who is asking.** Each kind of posting needs its own permission at that branch. For example, a receiving clerk may receive stock, a sales clerk may issue it, a quality officer may release it from quarantine, and only a branch manager may correct stock or reverse a posting.
2. **Checks every line.** The location must belong to that branch, be active, and not be a "transit" location (stock reaches those only through transfers, later). Stock can only be added for an approved product. The unit must make sense: goods are received in the units they are bought in (a box of 100) and sold in the units they are sold in (a strip of 10), because breaking packs is off (BD-03).
3. **Finds or records the batch.** Staff type the lot number and expiry as printed. The first time a lot arrives, it is recorded. After that, the same lot (even typed in different capitals) is the same batch. The same lot with a different expiry is refused, because one of the two must be a typing mistake.
4. **Refuses expired stock.** It will not sell an expired batch or make one sellable. Expired goods can still be received into quarantine and moved to "expired".
5. **Checks there is enough.** If a sale asks for more than is there, the answer says which line is short and how much is on hand.
6. **Writes the posting**, numbered for its branch, with an audit record of who did it.

**Retries are safe.** If a goods receipt is sent twice (a dropped connection, a double click), the second time gets back the posting already made, and nothing is added twice. If the same document comes back with different lines, it is refused (`SOURCE_ALREADY_POSTED`).

**Reversals:** a branch manager can undo a posting once, with a reason. The reversal is a new posting with every line negated, so the history keeps both. A reversal cannot undo stock that has already been sold on: reversing a receipt after part of it was sold is refused.

> **Where in the code:** the rules that need no database are in `crates/domain/src/inventory/mod.rs` (buckets, lot numbers, expiry, posting rules) and `crates/application/src/inventory.rs` (permissions, line checks, unit conversion, error messages). The transaction itself is `crates/infrastructure/src/postgres/inventory.rs`. ADR 0012 has the implementation notes.
> **How it was tested:** 6 tests in `tests/e2e/tests/inventory_posting.rs` run against a real Postgres database. They cover receiving by the box and selling by the strip, lots and expiry, permissions by branch, retries and idempotency keys, reversals, and the audit trail. `concurrent_sales_never_take_more_than_there_is` sends 12 sales of 50 capsules at once against 500 capsules and checks that exactly 10 go through. Every test ends by checking that the balances still match the ledger. The posting code was also broken on purpose in 24 ways: 20 were caught by a test, and the 4 that were not are explained in the status file (each is either impossible to tell apart from the real code or still blocked by the database).

## Step 3.3: the stock API

The screens can now read and correct stock over the web API. Each address is per branch, because each branch keeps its own stock:

- **Balances:** how much of each product is in each location, per batch and bucket. Each row says whether the batch has **expired** (by the branch's own date) and whether it is **usable**, which means sellable now: in the available bucket and not expired. The list can be filtered by product, location or bucket, and comes in pages.
- **Postings:** the branch's history, newest first, each with its number (1, 2, 3…), kind, reason and who posted it. Opening one shows its lines, and the reversal that undid it, if any.
- **Reconciliation:** checks that every balance still equals the sum of its history. It should always say `balanced: true`; if it ever does not, something wrote around the ledger, and it lists exactly which balances.
- **Adjustments:** a branch manager corrects stock with a reason, for example moving two damaged strips out of sellable stock. A lot found in the back room can be added with its lot number and expiry.
- **Reversals:** a branch manager undoes a posting once, with a reason.

**Who sees what:** anyone with stock access at a branch sees its balances and history. Lot numbers and expiry dates need batch access too: a sales clerk sees what can be sold, not the lot. A branch outside your own branches answers "not found", so its existence is not revealed. Sending the same adjustment twice (a double click) makes one posting, because each request carries a key.

> **Where in the code:** the routes are in `crates/api/src/routes/stock.rs` and the request and response shapes in `crates/api/src/dto/inventory.rs`. The permission checks are in `crates/application/src/inventory.rs` (`list_balances`, `list_postings`, `reconcile`, `post_adjustment`), and the database queries in `crates/infrastructure/src/postgres/inventory.rs`. ADR 0012 lists the routes.
> **How it was tested:** 3 tests in `tests/e2e/tests/stock_api.rs` call the real web API with a real database. They check balances for a manager and a sales clerk, the filters and pages, and that other branches and companies get "not found". They also adjust and reverse stock, including repeats, refusals and the audit trail. A third test changes a balance behind the ledger's back on purpose and checks that reconciliation reports it. The API code was broken on purpose in 22 ways. 20 were caught at first, and the 2 misses showed two missing tests (stock of another branch, and an expired batch counted as sellable). Those tests were added, and now all 22 are caught.

## Step 3.4: stock in product search

Telesales staff search for a product while a customer is on the phone. Now the search can also say how much is in stock at their branch. When the screen sends the branch, each pack size (SKU) in the results shows two numbers:

- **Available:** what can be sold right now. It counts only sellable stock, and only batches that have not expired by the branch's own date. A batch drops out the day it expires, even before anyone moves it to the expired shelf.
- **On hand:** everything physically there, including quarantine, damaged and expired stock.

Each product also shows its total available. A product with no stock at the branch shows 0. If the screen does not say which branch, no stock is shown at all, rather than a misleading 0. Only people with stock access at that branch can ask, and a branch outside their own answers "not found".

> **Where in the code:** the search route `crates/api/src/routes/search.rs` asks `site_stock` in `crates/application/src/inventory.rs` for the stock of the SKUs it found, and one database query (`sku_stock` in `crates/infrastructure/src/postgres/inventory.rs`) adds them up. The response shape is in `crates/api/src/dto/search.rs`.
> **How it was tested:** `search_shows_sellable_stock_at_the_branch_asked_for` in `tests/e2e/tests/stock_api.rs` receives three batches. It then moves the branch's clock a day ahead (by changing its time zone), so that one batch expires, and checks that this batch stays on hand but stops being sellable. It also checks quarantine stock, an empty branch (0), a branch outside the user's own (not found) and a user without stock access (refused). Mutations: 10 mutations, all fail a test.

# Part 7: Increment 7, core: suppliers, buying and receiving

## The big picture

This increment covers how stock arrives. Medina buys from **suppliers** with a **purchase order** (an order sent to a supplier). A second person must approve the order before it is sent, so no one can order goods alone. When the goods come, a receiving clerk records a **goods receipt**: what arrived, with each batch's lot number and expiry. Received goods go into **quarantine** first, and a quality officer (never the person who received them) releases them for sale or holds them. Nothing can be received beyond what was ordered. Free goods (**bonus**) are recorded separately. For the prototype, all suppliers are made up and marked as such (`synthetic`).

The steps: **7.1 suppliers (done)**, **7.2 purchase orders (done)**, **7.3 goods receipts (done)**, **7.4 quality release (done)**, **7.5 a walkthrough from supplier to stock in search, with demo data (done)**.

> **Where in the code:** the decisions are in `docs/adr/0013-suppliers-purchasing-receiving.md`, the plan in `docs/braison/increment_7_purchasing_receiving.md`, and the open business questions (how much over-receipt to allow, what bonus stock costs) are BD-37 in `docs/BUSINESS_DECISIONS.md`.

## Step 7.1: suppliers

A **supplier** has a code (kept in capitals, unique in the company), a name, payment terms (0 to 365 days) and up to 20 contacts (name, role, phone, email). Contacts are always replaced as a whole list, so the screen sends what it shows. A supplier can be **blocked**, and then must have a reason, which is recorded in the audit trail. A blocked or inactive supplier cannot be ordered from (used in 7.2). Nothing is ever deleted: a supplier that stops trading is made inactive.

A **supplier item** says "this supplier sells this product, in this pack": for example, a box of 100 capsules. The product must be approved, and the pack must be one the product is bought in, not only sold in. The supplier's own code for it (as on their invoices) is optional but unique for that supplier. One supplier per product can be marked **preferred**, the one to order from first. If the pack later stops being a buying unit, an inactive item cannot be switched back on.

**Who can do what:** buyers (`procurement.supplier.manage`) add and change suppliers and items; people who can read purchase orders can see them. Another company's suppliers answer "not found". Changes need the version the screen last saw, so two people cannot overwrite each other, and a repeated request (a double click) changes nothing twice.

> **Where in the code:** the database tables and rules are in `migrations/20261127000001_suppliers.sql`; the checks that need no database in `crates/domain/src/procurement/mod.rs`; the permission checks and use cases in `crates/application/src/procurement.rs`; the database code in `crates/infrastructure/src/postgres/procurement.rs`; the routes in `crates/api/src/routes/suppliers.rs`.
> **How it was tested:** 2 tests in `tests/e2e/tests/suppliers.rs` call the real web API with a real database. `suppliers_are_kept_with_contacts_and_blocked_with_a_reason` covers contacts, blocking, paging, retries, stale versions, another company and permissions. `a_supplier_sells_approved_skus_in_purchase_units` covers unapproved products, sale-only packs, duplicates, the one preferred supplier, and the database refusing direct edits. 4 unit tests check contacts, terms and block reasons. The code was broken on purpose in 16 ways; at first one was missed (nothing tested that a person without supplier rights cannot create one), so tests were added, and now all 16 are caught.

## Step 7.2: purchase orders

A **purchase order** asks one supplier for goods to be delivered to one site (usually the main warehouse). Each order gets the next number in the company (1, 2, 3… with no gaps). Each line names a product, the pack it is bought in (for example a box of 100), how many boxes, and optionally the agreed price per box in KES. The order shows each line's total and the order's total when every line has a price. A line is only accepted if the product is approved, the pack is one it is bought in, and the supplier is known to sell it in that pack (a supplier item from 7.1).

**The life of an order:**
1. **Draft.** A procurement officer writes it and can change it as often as needed.
2. **Submitted.** Sent for approval; from now on it cannot be changed. On submission the system checks again that the supplier is not blocked and that nothing on the lines has changed since they were written (for example a new pack size). If something has, the lines must be saved again, so the approver always sees what will actually be received.
3. **Approved** by the director, **who must be someone else**: nobody who drafted, edited or submitted the order may approve it. The director can instead **return** it to draft with a comment.
4. **Issued:** procurement records that the order was sent to the supplier, and how (email, phone, in person, portal). Medina sends nothing itself.
5. **Received** in parts by goods receipts (next step, 7.3): it becomes "partially received", then "received".

An order can be **cancelled** with a reason until something has been received. After that, what is still missing is **closed** with a reason instead, so received goods are never undone.

**Safety:** a double click never creates two orders or takes a step twice. If two directors approve at the same moment, one approves and the other is told it is already approved. The database itself refuses skipped steps, an approver who drafted or submitted the order, edits after submission, and received quantities above what was ordered or going down.

> **Where in the code:** the tables and database rules are in `migrations/20261127000002_purchase_orders.sql`; the lifecycle in `crates/domain/src/procurement/order.rs`; permissions, checks and the "second person" rule (`decide_step`) in `crates/application/src/purchase_orders.rs`; the database code in `crates/infrastructure/src/postgres/purchase_orders.rs`; the routes in `crates/api/src/routes/purchase_orders.rs`.
> **How it was tested:** 3 tests in `tests/e2e/tests/purchase_orders.rs` use the real web API and database. `an_order_is_approved_by_a_second_person_and_issued` walks two orders through every step, including self-approval refused for the drafter, an editor and the submitter, and checks permissions, another company, lists and the audit trail. `submission_rechecks_the_supplier_and_the_lines` blocks the supplier, changes the pack size and stops an item, and sends eight approvals at once. `the_database_keeps_the_order_lifecycle` tries to break the rules directly in the database. The code was broken on purpose in 43 ways. 41 are caught. The first run showed three gaps (editing and listing without permission, and an approval race that never really overlapped), which were fixed. The remaining 2 are the two locks that stop a double approval: each covers for the other, and removing both is caught.

## Step 7.3: goods receipts

A **goods receipt** records a delivery against an issued purchase order. The receiving clerk gives the supplier's invoice or delivery note number, the day the goods arrived, where they were put (a store or warehouse location at the order's site), and one line per batch: which order line it is for, how many packs, how many free packs (**bonus**), and the lot number and expiry as printed (a month like `2028-06` is fine when the pack shows no day).

**Two stages.** First the receipt is a **draft**: it changes nothing in stock and can be corrected. Then the clerk **posts** it. Posting does everything at once, or nothing: the goods go into the stock ledger in **quarantine** (not sellable until checked in 7.4), the order's received and bonus quantities go up, and the order becomes "partially received" or "received". The receipt then never changes.

**The rules:**
- Only an issued (or partially received) order takes deliveries. A closed or cancelled order takes none.
- **Never more than ordered.** If 10 boxes were ordered and 4 have come, a receipt for 7 is refused. Free goods do not count against the order, and are kept apart so their cost can be decided later.
- The same invoice number cannot be entered twice for one order (even typed in small letters).
- The date cannot be in the future, and the location must be active, at the right site, and not a "goods in transit" place.
- If the pack size was changed after the order was placed (a box now holds 50 instead of 100), posting is refused, so stock is never counted with a size nobody approved for this order.
- Every check is made again when posting, because things may have changed since the draft.

**Safety:** two clerks posting the last boxes of an order at the same moment cannot both succeed: one posts and the other is told it would be too many. Posting the same receipt twice (or eight times at once) posts it once. A double click never makes two receipts.

**Who can do what:** a receiving clerk at the order's site records and posts receipts; a clerk at another branch cannot. People who can read purchase orders can read receipts. Another company sees "not found".

To make this possible, the stock posting code from step 3.2 was split so that it can run inside another document's transaction: the receipt, the stock and the order now change together or not at all.

> **Where in the code:** the tables and database rules are in `migrations/20261127000003_goods_receipts.sql`; the "never more than ordered" rule in `crates/domain/src/procurement/receipt.rs`; checks and permissions in `crates/application/src/receiving.rs`; the database code, including posting, in `crates/infrastructure/src/postgres/receiving.rs` (it calls `post_in` in `crates/infrastructure/src/postgres/inventory.rs`); the routes in `crates/api/src/routes/goods_receipts.rs`.
> **How it was tested:** 6 tests in `tests/e2e/tests/goods_receipts.rs` use the real web API and database. `receipts_post_into_quarantine_and_move_the_order` receives an order in two deliveries (two lots and a bonus), checks the stock is in quarantine and not sellable, and checks retries, edits, duplicate invoices, lists and the audit trail. `receipts_are_checked_against_the_order` tries every wrong input and closes an order part-way. `receiving_is_for_the_sites_clerks` checks permissions and another company. `only_one_receipt_takes_the_last_units` posts eight receipts at once, then one receipt eight times at once. `a_unit_changed_since_ordering_is_not_received` changes the box size. `the_database_keeps_receipts_fixed` tries to break the rules directly in the database. The code was broken on purpose in 41 ways and every one is caught; writing those checks first showed four gaps (edits were not tested against the order, the location, the date and duplicate invoices, and nothing posted the same receipt twice at once), which were tested before the run.

## Step 7.4: quality release

Received goods wait in **quarantine** until someone checks them. A **receiving verifier** looks at each receipt line and decides, for some or all of it:
- **Release:** the goods are fine. They move to **available** stock and can be sold at once (they now show in product search).
- **Hold:** the goods are damaged, or have expired. They move to **damaged** or **expired** stock, and the verifier must say why ("Crushed carton").

A verifier can decide in boxes, or in single capsules for part of a box (for example: release 6 boxes, hold 30 capsules from a crushed one). Each line shows how much it received, how much was released and held, and how much is still waiting. A list of receipts still waiting (`awaiting_release=true`) is the verifier's to-do list.

**The rules:**
- **Never the same person:** whoever posted the receipt cannot release or hold it. Someone else must check. A person who can do both jobs can check receipts that others posted.
- **Never more than arrived:** released plus held can never exceed what the line put into quarantine.
- **Expired goods are never released:** they can only be held as expired. And goods that have not expired cannot be marked expired.
- Every decision is recorded for good: who, when, how much, why. A mistake is fixed with a stock adjustment, not by changing history.

**Safety:** if eight releases of the same goods arrive at the same moment, only what is really there is released, and the rest are told it is too many. A double click releases once.

> **Where in the code:** the table and its database rules are in `migrations/20261127000004_quality_decisions.sql`; the rules that need no database in `crates/domain/src/procurement/quality.rs`; permissions and checks (`decide_quality`) in `crates/application/src/receiving.rs`; the database code in `crates/infrastructure/src/postgres/receiving.rs`; the routes in `crates/api/src/routes/goods_receipts.rs`.
> **How it was tested:** 5 more tests in `tests/e2e/tests/goods_receipts.rs`. `a_verifier_releases_or_holds_what_was_received` releases in boxes, holds capsules, refuses too much and wrong inputs, and checks the stock, product search, the to-do list and the audit trail. `the_verifier_is_never_the_receiver` checks the "never the same person" rule and every other kind of user. `an_expired_batch_is_held_not_released` receives an expired lot. `simultaneous_releases_never_exceed_the_line` sends eight releases at once. `the_database_keeps_quality_decisions` tries to break the rules directly in the database and checks which rule refused it. The code was broken on purpose in 28 ways and every one is caught; the first run missed one (a database rule that another rule also covered), so the database test now checks which rule refused each attempt.

## Step 7.5: the walkthrough

This step shows the whole story working end to end, for the prototype demo on 5 December. It added no new tables or web addresses. It has two parts.

**A test that tells the story.** One test follows a new medicine from the catalogue to a telesales agent's screen, through the web API, each step done by the person whose job it is:
1. Two catalogue stewards add the medicine: one drafts, the other approves. It is bought by the box of 100 capsules and sold by the strip of 10.
2. A buyer adds a made-up supplier and orders 12 boxes. The buyer cannot approve their own order; the director does. The buyer then sends it (by phone).
3. The receiving clerk records the delivery and posts it. The agent's search now shows 1,200 capsules on hand, but none sellable: they are in quarantine.
4. The clerk cannot release what they received. A verifier releases 11 boxes and holds one as damaged.
5. The agent's search now shows 1,100 capsules to sell, with 1,200 on hand.
6. An auditor sees who did what: the person who posted the receipt is not the one who released it.

**Demo data in one command.** `medina dev seed` (only on a development machine) now also fills the database with a small made-up world, so the demo has something to show:
- four products (Synthamox, Paratestamol, Ibusynth and a syringe) and two made-up suppliers;
- stock to sell at the main warehouse and at Branch A, with one box held as damaged;
- orders in every state: received, partly received and waiting for the verifier, sent and waiting for goods, waiting for the director, and still a draft.

The seed does each step as a named dev user (a steward, a second steward, a buyer, the director, a receiving clerk, a verifier), so the rules and the audit trail work just as they would for real people. Five dev users were added for this (`steward@`, `steward2@`, `buyer@`, `receiving@`, `verifier@medina.test`). The two steward users were removed later (PR #17): buyers, warehouse staff and heads of branch now draft catalogue records, and heads of branch approve them. Running the seed twice changes nothing: each step has a fixed "do this once" key, so the second run just gets the first run's answers back. None of it comes from the client's files.

To act as those users without signing in, the command-line tool uses a new helper that gives a person exactly the permissions of their roles at their branches. Only the command-line tool uses it; the web API still checks every sign-in.

> **Where in the code:** the test is `tests/e2e/tests/walkthrough.rs`; the demo data is `crates/cli/src/prototype.rs`, run from `crates/cli/src/seed.rs`; the helper is `act_as_member` in `crates/application/src/identity/mod.rs`; the new dev users are in `deploy/keycloak/medina-realm.json`, and `docs/runbooks/local-development.md` explains how to load them.
> **How it was tested:** `from_a_new_supplier_to_stock_in_search` is the story above. Two tests in `crates/cli/src/prototype.rs` run the seed on an empty database: `the_seed_stocks_what_search_shows_and_runs_again` runs it twice and checks the stock search shows at each branch, that each order state appears once, and that every step was done by a person; it also checks the helper gives no more than a person's own permissions and branches, and refuses a disabled user or a suspended membership. `nobody_is_acted_as_in_an_inactive_organization` checks a switched-off organization. The helper was broken on purpose in 5 ways and every one is caught; the first run missed one (an inactive organization), so that test was added. The seed was also run twice on the development database.

## Step 7.6: names instead of codes on procurement screens

Hassan is now building the buying and receiving screens. Until this step, an order or a delivery only gave *codes* for what it pointed at: a long ID for the supplier, the product, the place in the store, and each person who drafted, approved or received it. A screen would have needed one extra question per row to turn each code into a name. For people, most staff could not even ask: only administrators, directors and auditors may look up other users. So a buyer would have seen a string of letters where "Approved by Dana Director" should be, which hides the very thing the demo shows (a second person approved it).

Now every answer carries the names next to the codes:
- **Orders:** the supplier's code and name; each line's stock code (`SKU-000004`) and product label; the name of whoever drafted, edited, submitted, approved, sent, cancelled or closed it.
- **Deliveries (goods receipts):** the order's number, the order's supplier, the code and name of the place the goods went, each line's stock code and label, and who recorded, edited and posted it.
- **Release and hold decisions:** who decided.
- **A supplier's products:** each one's stock code and label.

The codes are all still there, so Hassan's screens keep working; the names are extra.

**Safety:** names are looked up only for records the person was already allowed to read, so this never shows anything new about a record they cannot reach. Each lookup stays inside the person's own company, and a person is named only if they belong to it. If a name is ever missing, which should be impossible because the database never points at something that isn't there, the request fails loudly instead of showing a blank.

> **Where in the code:** the lookup is in `crates/application/src/names.rs` (what to look up for each kind of record, and the "nothing missing" check) and `crates/application/src/ports/names.rs` (its contract); the database side is `crates/infrastructure/src/postgres/names.rs`, a few batched queries per answer, not one per row; the new fields are in `crates/api/src/dto/purchase_orders.rs`, `receiving.rs` and `procurement.rs`, filled in by the routes in `crates/api/src/routes/`.
> **How it was tested:** the walkthrough test now gives each person a different name and checks every name on every answer along the story, also as the buyer, who is refused when reading users directly. It also checks names never cross into another company and that someone who is only in another company is not named. Six small tests check that each kind of record asks for exactly the right names (with a different person in every field), that nothing is asked when there is nothing to name, and that a missing name is an error. The code was broken on purpose in 34 ways (a person, SKU, supplier, place or order left out of a lookup; another company's records let through; a missing name allowed; a name shown in the wrong field) and every one is caught. The first draft of the tests would have missed some: in the story one buyer drafts, submits and sends the order, so forgetting to look up the submitter still showed the right name. The small tests with a different person in every field were added for that.

## Step 7.7: search as you type on suppliers and orders

Hassan's product pickers already narrow the list as you type. Now the supplier list and the order list do the same, so the screens can offer one search box everywhere:
- **Suppliers:** typing finds suppliers whose code or name has a word starting with what you typed. "alp" finds "Alpha Pharma Ltd", "supplies" finds "Beta Medical Supplies", and "syn-gam" finds the code `SYN-GAMMA`. Capitals and punctuation don't matter. "lab" does *not* find "Gammalab", because only the start of a word counts, which stops a short search from matching half the list.
- **Orders:** typing a number finds that order (order 12), and typing words finds the orders of a matching supplier, newest first.

It works together with the other filters (for example, only submitted orders of one supplier) and page by page. The rules for what you may type are the same as for the product pickers: at most 100 characters and at least one letter or digit, and a blank box means no filter.

> **Where in the code:** the text check is reused from the catalogue (`list_text` in `crates/application/src/catalogue/mod.rs`) by `list_suppliers` in `crates/application/src/procurement.rs` and `list_orders` in `crates/application/src/purchase_orders.rs`; the matching is in the two list queries in `crates/infrastructure/src/postgres/procurement.rs` and `purchase_orders.rs`, using the same database clean-up function as product search; the new `q` parameters are in `crates/api/src/routes/suppliers.rs` and `purchase_orders.rs`.
> **How it was tested:** `typed_text_finds_suppliers_by_a_word_of_their_code_or_name` (in `tests/e2e/tests/suppliers.rs`) tries each kind of match and non-match, paging, refused text, a user with no access, and another company's supplier that must never be found. `typed_text_finds_orders_by_number_or_supplier` (in `tests/e2e/tests/purchase_orders.rs`) finds orders by number, by supplier, and combined with the status and supplier filters. The code was broken on purpose in 13 ways (the search ignored, matching mid-word, searching only the code or only the name, skipping the text check, the number or supplier match left out, the search not combined with the other filters) and every one is caught.

## Step 7.8: demo data on the client's real medicines

For the 5 December demo, search and stock should show the client's real medicines instead of four invented test products. The client's product list gives names, strengths and forms, but no pack sizes, prices, suppliers or stock. The project rules forbid inventing those, and on 30 November Braison and Hassan decided not to ask the client for an export yet, because it is too early to get clean data (BD-39). Instead, the demo uses values that are clearly labelled as demo values, and the client is told so up front. Later, Excel templates (item code, name, pack size, cost or price, usual supplier, stock per branch with batch and expiry) will let the client supply the real figures for user testing.

One command, `medina dev demo-data`, builds the whole demo. It refuses to run unless the database is a development one, and it runs the ordinary dev seed first, because it needs the dev users and branches.
- **The real list, the real way.** The command reads the client's list from a file on the developer's machine (it is confidential and never committed). It takes the list through the same import the screens use: staged, then read with dosage-form meanings that one steward proposes and a second approves ("Tablet" is an oral tablet, "Syrup" an oral syrup, and so on), then turned into draft catalogue records, submitted by one steward and approved by the other. Wordings that could mean two things, such as "Tablet / Capsule" or "Injection", are left for a person, so those rows stay in review. On the real file, 4,996 rows gave about 1,450 products. The other 3,500 rows wait for a person, mostly because their form is unclear or their strength is missing.
- **Which medicines get packs.** The command looks for commonly sold medicines by their public WHO ATC group: painkillers, antimalarials, antibiotics, blood pressure, diabetes, antacids, antihistamines, dewormers and a few more. Psychotropics are left out while the rules for controlled drugs are open. It uses the normal product search. When a group has more products than one search returns, it searches the next ATC level down, so nothing is missed. It takes up to 300 medicines, one per name.
- **Demo packs and prices.** Each chosen medicine gets a stock unit whose name ends in "(demo)": tablets and capsules come in a box of 100 and sell by the strip of 10; syrups and suspensions come in a carton of 24 and sell by the bottle. Every unit says "DEMO pack factor" in its description, and every order says its prices are demo prices. A price is worked out from the medicine's name, so it is the same every time.
- **Stock only through buying and receiving.** No stock is simply typed in. Three made-up suppliers each get orders: the buyer drafts them and the director approves. The receiving clerk then receives the goods with demo batch numbers and expiry dates (a few short-dated), and the verifier releases them, holds a few boxes as damaged, or leaves some in quarantine. The result is a realistic mix. At the main warehouse, 200 medicines can be sold (50 of them low), 50 are waiting in quarantine and 50 have none but are on order. At Branch A, the split is 150, 50 and 100. There are also orders waiting for the director and orders still in draft, so the procurement screens have something in every state.
- **Safe to run again.** Every step has a fixed key, so a second run finds everything already done and changes nothing; it was checked down to the audit trail. If the choice of medicines changes later (for example after more products are approved), going on would put stock in twice, so the command stops and says to start from a fresh dev database.

> **Where in the code:** `crates/cli/src/demo.rs` (`run`, `import`, `map_forms`, `pick`, `narrower`, `demo_sku`, `stock`, `receive`, `plan`, `Pack`, `supplier_of`); the `DemoData` command in `crates/cli/src/main.rs`; the shared helpers in `crates/cli/src/prototype.rs` (`Seed`, now with a key prefix so its own keys did not change). The decision is BD-39 in `docs/BUSINESS_DECISIONS.md`; the plan step is 7.8 in `docs/braison/increment_7_purchasing_receiving.md`.
> **How it was tested:** `demo_data_imports_packs_and_stocks_through_receiving_once` runs the seed and the command twice on a made-up 17-row list. It checks that the second run changes no row, that the right rows are approved or left in review, and that every demo unit and order carries its DEMO label. It checks the exact stock of every medicine at both branches against the plan, the damaged holds, the four order states, that stock came only from receipts and releases, and that every step was taken by a person, never by the operator. Unit tests check the stock mix, the packs and prices, the dosage-form meanings and the ATC narrowing. The code was broken on purpose in 7 ways (a hold skipped, approval by the drafter, low stock not released, a form left unmapped, quarantine released, one key for two units, a wrong pack size) and every one is caught. The full command was also run twice on the real list in a throwaway database.

# Part 8: The procurement screens

## The big picture

By 30 November the backend could buy, receive and release stock, but only through the API. For the 5 December demo, the people who do that work need screens. On 1 December the four screens the demo story needs were built in the web app (the `Frontend/` folder, branch `BraisonFrontend`), on top of the API from Part 7. No backend change was needed: steps 7.6 and 7.7 had already added the names and the search the screens use.

They sit in one **Procurement** module with tabs: Purchase orders, Goods receipts, Suppliers and Quarantine. Two more tabs, Planning and Requests, are shown greyed out with a "Soon" label, because they wait on later backend work (increment 8). The same goes for three buttons: sending an order by email or WhatsApp, downloading it as a PDF, and adding photos at receiving. They are visible so the client can see where the product is going, but they cannot be clicked. The workspace tiles lead straight in: Procurement opens the orders, Suppliers the supplier list, Warehouse the goods receipts and Quality the quarantine queue.

> **Where in the code:** `Frontend/src/features/procurement/` (`ProcurementShell.tsx` for the tabs and "Soon" labels, `access.ts`, `api.ts`, `labels.ts`), the routes in `Frontend/src/router.tsx`, and `moduleLink` in `Frontend/src/features/workspace/modules.ts`. The task list is F6.4 to F6.7 in `Frontend/docs/TASKS.md`; the plan step is 7.9.
> **How it was tested:** `procurement.test.tsx` renders the whole app against a mock API and checks that Planning is shown but is not a link, and that a branch head with no procurement role sees "No access to Procurement" (`keeps procurement from people without it`).

## Suppliers

The supplier list can be searched by name or code and filtered to suppliers that can take orders, blocked ones, or inactive ones. A supplier manager adds a supplier in a dialog: code, name, payment terms and any number of contacts. A tick box marks it as a dummy supplier, as the prototype's suppliers are (BD-31). The supplier's page shows its terms and contacts, can block it with a reason (no new order can then be drafted for it) and unblock it, and lists the items bought from it. To add an item, the manager searches for a stock item by name and chooses one of its approved units that can be bought. An order can only list items set up here, so this list is what keeps orders tied to real packs.

> **Where in the code:** `SuppliersPage.tsx` (`SuppliersPage`, `SupplierDetailPage`, `NewSupplierDialog`, `BlockDialog`, `AddItemDialog`) and `SkuPicker.tsx` (`SkuSearch`, `UnitSelect`).
> **How it was tested:** `creates a supplier and opens its page` and `filters to blocked suppliers and shows why`.

## Purchase orders

A buyer drafts an order by choosing a supplier (blocked and inactive ones are left out), the branch it is delivered to, and items from that supplier's list, each with a quantity and a price per unit. The order then moves through the same steps as in the backend, each a button on the order's page: **submit** for approval; **approve**, or **return for changes** with a comment, by a second person; **record as sent**, saying how it was sent (email, phone, in person, portal) because Medina does not send orders yet; and **cancel** or **close** with a reason. The page shows only the buttons the person's role allows. For the person who drafted, edited or submitted the order, Approve is greyed out with a note saying another approver must do it, which is the four-eyes rule from step 7.2. Once goods start arriving, each line shows how much was received and how much is still to come, and the receipts against the order are listed below.

> **Where in the code:** `OrdersPage.tsx` (`OrdersPage`, `OrderForm`, `OrderPage`, `OrderActions`, `ReasonDialog`, `IssueDialog`).
> **How it was tested:** `drafts an order from the supplier's items and submits it for approval` (a blocked supplier is not offered, the total is worked out, the buyer gets no Approve button), `lets the director approve, then record the order as sent`, and `asks for a reason to return an order` (the button stays disabled until a reason is typed).

## Receiving on a phone

Receiving happens at the loading bay, often on a phone, so it is a three-step **stepper**: Items, Review, Post, with the buttons pinned to the bottom of the screen. The Goods receipts tab first lists the orders expected at the person's working branch, each with a Receive button. In the Items step the clerk enters the supplier's delivery note number, the date and where the goods are put away. Then, for each item still to come, they enter one or more batches: how many arrived, any free bonus goods, the lot number and the expiry, picked from Month and Year lists (and a Day list if the pack shows the day). The screen catches the common mistakes before anything is sent, such as more received than is still to come, or a missing lot or expiry. The Review step shows everything in one table. Continuing saves the receipt as a draft, so nothing is lost if the clerk stops there, and the Post step explains that the stock goes **into quarantine** and cannot be sold until a verifier releases it. A saved draft can be reopened and changed until it is posted.

> **Where in the code:** `ReceivingPage.tsx` (`ReceiptsPage`, `ReceiveStepper`, `BatchFields`, `ReceiptPage`); `awaiting` in `quantities.ts`.
> **How it was tested:** `receives an order in three steps and posts it to quarantine`: an over-receipt is refused on screen, then the corrected receipt is reviewed, saved, posted, and its page shows "Posted" with 1,200 base units in quarantine. The phone layout was checked by hand in the browser at 375 pixels wide.

## Quality release

The Quarantine tab lists posted receipts at the working branch that still have stock waiting for a decision. For each batch a verifier can **release all** of it into sellable stock, **release part** of it, or **hold** some as damaged or expired with a reason. A quantity is shown in the receipt's own unit (for example "4 pack") when it divides evenly, and in base units otherwise. Whoever posted a receipt cannot decide on it (step 7.4), so they see a note instead of the buttons. The receipt's page lists every decision with who made it and why.

> **Where in the code:** `QuarantinePage.tsx` (`QuarantinePage`, `QuarantineLine`, `DecisionDialog`); `lineFactor` and `waitingIn` in `quantities.ts`.
> **How it was tested:** `lets a verifier release a quarantined batch` (the queue is empty afterwards) and `asks for a reason to hold stock` (Hold stays disabled until a reason is given; one pack held leaves three waiting).

## The walkthrough on the real API

Tests against a mock only prove the screens agree with the mock. So on 1 December one order was taken all the way through on the local stack (the real API, sign-in and database, loaded with the demo data), signing in as four different people. The buyer drafted PO-00023 for paracetamol boxes, changed the quantity, and submitted it; the director approved it; the buyer recorded it as sent by email. The receiving clerk, on a phone-sized screen, received 6 boxes plus 1 free with a lot number and an expiry month, saved and posted it into quarantine. The clerk could see the quarantine queue but not act on it. The verifier then held 1 box as damaged, with a reason, and released the rest, and the order showed as part received.

Five things were fixed on the way. The expiry field used the browser's month picker, which could not be typed into and does not exist at all in Firefox or desktop Safari, so it became Month and Year lists with an optional Day. The Post step said it would add **0 base units**: the real API only works out base units when the receipt is posted, which the mock had not copied, so the screen now works them out itself from the order's pack sizes (7 boxes of 100 = 700), and the mock now behaves like the API. Month expiries showed as "2028-09" next to "25 Sept 2028" for day expiries; both now read the same way. Searching for "PO-00023" found nothing, because the API matches the bare number, so the screen now strips the "PO-" and zeros. And on phones the back link at the top stayed on screen while the page scrolled underneath it; this was in the shared page frame, so Products had it too, and the link now scrolls away with the page.

> **Where in the code:** `ExpiryField` in `ReceivingPage.tsx`; `baseUnits` in `quantities.ts`; `expiry` in `labels.ts`; `orderSearch` in `api.ts`; the back link in `Frontend/src/layout/AppShell.tsx`.
> **How it was tested:** by hand in the browser against the local stack, as above. The tests now check the Post step's base units (`receives an order in three steps and posts it to quarantine` expects 1,200 for 12 packs of 100) and the search (`finds an order by the number as shown`).

## The mock API and the tests

The web app's tests do not use the real backend. They run against a **mock API**, a small stand-in written in the app that answers the same requests. For procurement it holds two synthetic suppliers (one blocked), one item, four orders in different states and one posted receipt waiting for release, and it applies the same rules as the backend: permissions, version checks on edits, the four-eyes rule on approval and release, reasons where they are required, and no receiving beyond what was ordered. Two invented people were added to the mock sign-in, a buyer (Brian Kiptoo) and a receiving verifier (Ruth Njeri). The same mock runs the app in the browser for design work (`npm run dev:mock`).

Building this also showed that the existing tests had become slow enough to fail now and then when every test file ran in parallel. Each test renders the whole app, and the test library waited only one second for a screen to appear. That wait is now three seconds, and the full set of 72 web tests passed three runs in a row.

> **Where in the code:** `Frontend/src/mocks/procurement.ts` (`procurementHandlers`, `resetProcurement`), the `buyer` and `verifier` personas in `Frontend/src/mocks/personas.ts`, and `configure({ asyncUtilTimeout: 3000 })` in `Frontend/src/test/setup.ts`. A browser test at three screen sizes, `Frontend/e2e/procurement.spec.ts`, is written but has not run yet, because the test browsers are not installed on this machine.
> **How it was tested:** `npm run check`'s steps (API types match the backend, type checking, linting, formatting and the build) pass, as do 11 procurement tests among 73 web tests. The screens were also clicked through by hand in mock mode at phone and desktop width. They were then walked through against the real API with the demo data (next section).

# Part 9: One command for all demo data

## The big picture

By 14 December `main` held far more than the procurement story: Hassan's customers, sales orders, picking and packing, delivery runs and the finance module were all merged. The two demo commands had not kept up. `medina dev seed` loaded users, settings and four made-up products; `medina dev demo-data` added the client's product list with demo stock. Neither loaded a single sales order, invoice or payment.

A check of the web app against the API on 14 December showed what that meant. Every list screen answered, but on a freshly loaded database the sales, warehouse and finance screens were all empty, and none of their detail screens (an order, a pick list, a delivery run, an invoice, a payment, a supplier bill) could be opened, because there was nothing to open. Filling them by hand means signing in as six different people and repeating dozens of steps, again after every database reset.

So a third command was added, `medina dev demo-seed` (plan step 7.10). It runs the two older commands first and then adds sales and finance demo data, so one command on an empty database gives every screen something to show. The two older commands were left exactly as they were: `dev seed` is still the quick top-up after a pull, and other documents and habits that name them keep working.

Like the older two, it refuses to run unless the database is a development one, and everything it adds is plainly made up. Customers and people end in "(demo)", order references start with "DEMO", and price lists say DEMO in their reason.

> **Where in the code:** the `DemoSeed` command in `crates/cli/src/main.rs`, which calls `seed::run`, then `demo::run`, then `demo_seed::run`. The sales half is `crates/cli/src/demo_seed.rs` and the finance half `crates/cli/src/demo_finance.rs`. The plan step is 7.10 in `docs/braison/increment_7_purchasing_receiving.md`.
> **How it was tested:** three tests in `crates/cli/src/demo_seed_tests.rs` run the command on an empty database (described below). The full command was also run twice on a throwaway database with the client's real list, and twice more through Docker on a development database that the older `dev demo-data` had loaded. Each time the second run reported the same counts. After that, the lists each dev user reads were read back through the API. The screens were not walked through in a browser.

## What it loads: sales and the warehouse

- **Selling prices.** Without a selling price an order cannot be confirmed, and neither older command set one. Up to ten products get a wholesale and a retail price: the four made-up products, and up to six of the client's that have plenty of stock at the main warehouse. The price is the product's cost plus 30% (wholesale) or 50% (retail). Finance proposes the price list and the director approves it, as on the screen.
- **Customers.** Five new customers with approved credit limits: three pharmacies and a clinic in Nairobi, and a clinic that buys from Branch A. Finance asks for each limit and the director approves it.
- **22 sales orders, one or more at every stage.** Each order is taken only as far as its stage and left there:

  | Stage | Orders | How it got there |
  | --- | --- | --- |
  | Draft | 2 | written, not confirmed |
  | Awaiting approval | 2 | one sold under the list price, one over the customer's credit limit |
  | Confirmed | 3 | waiting to be picked; one waits for stock that is still in quarantine |
  | Picking | 3 | on an open pick list, picked and waiting for the packing check, or sent back by the head at the check |
  | Packed | 2 | one waiting for a delivery run, one on a run that is planned |
  | Dispatched | 2 | on a run that has left the warehouse |
  | Delivered | 7 | six by delivery run, one collected at the counter |
  | Cancelled | 1 | confirmed, then cancelled with a reason |

- **Four delivery runs** from the main warehouse: two completed, with every stop signed for and a scan kept as proof of delivery, one on the road and one planned.
- **A phone call and a callback** at Branch A: the call that took one of the orders, and a callback due the day after the data is loaded.

Each step is taken by the dev user whose job it is, through the same code the screens call, so the rules and the audit trail are real. The supervisor sells at the main warehouse and an agent at Branch A. The warehouse operator picks and the head of the main warehouse packs, because the person who picked an order may not pack it.

> **Where in the code:** `demo_seed.rs`: the lists `CUSTOMERS`, `ORDERS` and `RUNS` say what is made; `pool` chooses the products, `prices` sets the selling prices, `customers` adds customers and limits, `order` takes one order to its `Stage`, `delivery_run` takes one run to its `RunStage`, and `calls` adds the call and the callback. `World` holds the dev users.
> **How it was tested:** `demo_seed_leaves_every_sales_and_finance_stage_and_runs_again` counts the orders in each status and the runs in each state, checks that there is one call and one callback, that products from the list (not only the four made-up ones) were priced and sold, and that no step was taken by the command-line operator instead of a person.

## What it loads: finance

- **Invoices.** Finance drafts invoices for the first deliveries and issues five of them. One stays a draft, and one later delivery is left waiting to be invoiced, so each invoicing screen has a row.
- **Payments.** Four, one of each kind: a bank transfer that pays an invoice in full, an M-Pesa payment for half of another, a cheque, and cash taken at the counter for the collected order.
- **Credit notes.** One for a short delivery, raised by finance and approved by the director, which posts it. One for damage, raised by the sales supervisor and left waiting for the director.
- **Old debt.** A fifth customer, Ngong Road Pharmacy (demo), takes no orders. It owes three old invoices, brought in the way a real opening balance is: finance uploads a file, the director approves it, finance applies it. The oldest is 70 days overdue. On top of that sit a collector, a promise to pay, a collector's note, a statement run and a request to write off the oldest invoice with a letter attached. The credit rules then put the customer on hold, as they would in real use.
- **Supplier bills.** Three bills for goods the earlier seed received. One has a small price difference that finance accepts, so the director must approve it; it is then posted and paid through a payment run. One is posted and unpaid. One has a price difference and waits for the director.
- **An M-Pesa statement** of three lines: one that matches the M-Pesa payment exactly, one from a known customer's phone, and one from an unknown phone.
- **A manual adjustment** for M-Pesa charges, waiting for the director.

> **Where in the code:** `demo_finance.rs`: `receivables` (invoices, payments through `pay`, credit notes through `credit_note`), then `rest`, which calls `old_debt`, `payables` (with `bill` and `payment_run`), `statement` and `adjustment`, and runs the credit rules last.
> **How it was tested:** the same test counts invoices, payments by method, credit notes, bills, the payment run, the opening-invoice file, the write-off request, the adjustment and the statement lines by status, and checks that exactly one delivered order has no invoice.

## Running it twice: read first, then act

The older seeds are safe to run again because every step carries a fixed "do this once" key: the second run gets the first run's answer back and nothing is written. That was not enough here, for three reasons that showed up while building it:

- **The stored answer is old.** The answer kept under a key is the record as it was when the step first ran. An order created in the first run has since been confirmed, picked and packed, but its "create" answer still says draft. Acting on that answer would try to confirm an order that is already delivered.
- **Some steps check before they look up the key.** A price list is refused if it repeats a price already in force, and that check runs before the key is looked up. The first version of the command failed its own second run exactly there. The same is true of a bill for a receipt that is already billed, and a payment whose reference is already used.
- **Some steps have no key at all:** importing a statement, keeping a delivery scan, attaching evidence.

So every step first reads where its record stands and only takes the steps still missing. A price level that already has a price is left out of the price list, so a price someone set by hand is kept. An order is looked up by its reference before it is created and read before each stage, and a payment is recorded only if no payment carries its reference. This also means a run that was interrupted half-way can simply be started again, and it finishes the job.

One thing does change on a later run, on purpose: an order waiting for approval holds its stock for four hours. If that hold has run out, the command confirms the order again, which holds the stock afresh. If that is refused (the customer was put on hold in the meantime, say) the order is left as it is and the run goes on.

**Reviewed before the pull request.** A second reading of the code looked only for ways a database that people have used could stop a later run. It led to these changes: prices are checked per level, not per product, so a product someone priced at one level still gets the other; an order is found by its reference, because creating one checks the customer before it looks up the key; the order is read again after confirming; holding stock again is no longer allowed to stop the run; and the collector is assigned only the first time, so a later run does not undo a reassignment. The made-up payer names on the M-Pesa statement were also replaced by "DEMO PAYER A" to "C". One finding was tested and did not happen (a rejected order was said to stop later runs); the new test keeps that case covered.

> **Where in the code:** the checks at the top of each step, for example the price lookup in `prices`, the status checks in `order` and `delivery_run` in `demo_seed.rs`, and `pay`, `bill`, `statement` and `adjustment` in `demo_finance.rs`.
> **How it was tested:** `demo_seed_leaves_every_sales_and_finance_stage_and_runs_again` runs the whole command (the seed, the product list, then the sales and finance data), counts the rows of every table in the database, runs the whole command again and checks that no table gained or lost a row and that every stage is unchanged. `demo_seed_runs_again_after_a_rejection_and_an_expired_hold` covers a database someone has used in between: the head rejects one waiting order and the other's hold is made to run out; the next run still finishes, leaves the rejected order a draft, and holds stock again for the other.

## What it leaves out, and why

- **New customers instead of the earlier seed's.** The four credit customers of `dev seed` carry an uploaded opening balance dated the day they were seeded. Finance does not invoice a delivery made on or before such a date, so orders for them would never reach an invoice. The demo sells to new customers that have no such balance, and uses the older ones only where that does not matter (one order over its limit at Branch A, and the cash walk-in customer).
- **Branch A stops before picking.** No dev user is a warehouse operator at Branch A, so its three orders stay at draft, awaiting approval and confirmed. Picking, packing and delivery are shown at the main warehouse.
- **No month is closed.** A closed month refuses new postings, so closing one would make the next run fail. The old invoices are dated up to 100 days back, so on a database where one of those months was closed by hand before the first run, the command stops at that step.
- **Not loaded:** a bounced cheque and VAT relief on bad debts.
- **Without the client's file.** The product list is confidential and exists on few machines. With `--no-catalogue` the command skips it and sells only the four made-up products, so anyone can load the sales and finance data.

> **Where in the code:** the notes above `CUSTOMERS` and `ORDERS` in `demo_seed.rs`, the module note of `demo_finance.rs`, and the `no_catalogue` flag of `DemoSeed` in `main.rs`.
> **How it was tested:** `demo_seed_works_without_the_product_list` runs the command with no product list on an empty database and checks the same stages.

# Part 10: Fixes from a second walkthrough

## The big picture

On 16 December Braison walked through the app again as each dev user and reported what went wrong. Two of the points (heads of branch checking the packing, and the empty transfers page) were already fixed on `main`. The other three were fixed together.

- **Payment runs would not open.** Clicking a run showed "date value is not finite". The API sent the run's times as a list of numbers instead of the usual date text, and the browser could not read them. Supplier bills and journal entries had the same fault, so all three were corrected.
- **Note boxes stayed small.** A long note scrolled inside a small box. Every note box now grows with its text until it fills 60% of the screen height, and only then scrolls. One rule covers every screen.
- **Branches were called Main, A and B.** The development branches are now Nairobi, Kisumu and Mombasa, still marked "(dev)". Their codes did not change, because the demo data and tests refer to them. Running the seed again renames a branch only if it still has its old seeded name, so a name an administrator chose is kept. Store locations created by an earlier seed keep their old names.

> **Where in the code:** the time fields in `crates/api/src/dto/payment_runs.rs`, `supplier_bills.rs` and `finance.rs`; the `textarea` rules in `Frontend/src/styles.css` and the fallback `Frontend/src/lib/growingNotes.ts`; `BRANCHES` and `run` in `crates/cli/src/seed.rs`.
> **How it was tested:** `a_payment_run_is_approved_by_a_second_person_and_pays_each_supplier_once` checks that the times of a run, a bill and an entry are standard date text; `seed_renames_only_branches_with_their_old_seeded_name` covers the renaming; `growingNotes.test.ts` covers the fallback.

# Part 11: The real branches

## The big picture

Until now the system had three made-up branches. On 17 December Braison brought the real list of eleven. All of them are now in the project. Garissa is listed under a different name, Medina Pharmacy Ltd; Hassan confirmed that this is only the name of the branch, so it works like the others: Nairobi buys from suppliers and sends it stock by transfer.

- **A file and a command.** The eleven branches are in a small file. One command reads it and creates each branch with a place to hold its stock. The whole file is checked first, so a mistake in it stops the import before anything is saved.
- **Safe to run again.** A branch that already exists is left alone, even if an administrator has renamed it. If a run stopped halfway, the next one adds only what is missing.
- **The demo data shows eleven branches.** They have the real town names, marked "(dev)". Branch A is now Kakamega instead of Kisumu, which is not on the list. Only Nairobi, Kakamega and Mombasa have stock and staff.

> **Where in the code:** `crates/cli/src/branch_import.rs`; the file `deploy/branches/medina.csv`; `BRANCHES` in `crates/cli/src/seed.rs`. Decisions BD-18 and BD-20 in `docs/BUSINESS_DECISIONS.md`.
> **How it was tested:** `branches_are_created_once_and_edited_names_are_kept` imports the file twice; `a_file_that_disagrees_with_the_system_writes_nothing` and `a_file_is_refused_with_the_row_that_is_wrong` cover the checks; `seed_renames_only_branches_with_their_old_seeded_name` covers the new demo names.

# Part 12: Product search on purchase orders

## The big picture

A buyer used to find a medicine on a new purchase order by scrolling through one long list. Now each item is a search box.

- **Type any part.** Part of the name, the stock code or the supplier's own code all work, and the words can be in any order. Names that start with the typed text come first.
- **Only what this supplier sells.** An order can only contain items set up for its supplier, so the search covers just those.
- **Nothing is missing.** The old list stopped at a supplier's first 200 items. The form now loads all of them, then searches without asking the server again for each letter.
- **Zeros don't matter.** `sku-23` and `sku-00023` both find SKU-000023.
- **It says who does sell it.** If this supplier doesn't have the medicine, the list names the suppliers that do, with a **Switch supplier** button. Blocked and inactive suppliers are never offered. An order goes to one supplier, so switching removes the other items, and the form asks first. A saved order cannot change supplier, so there the form only gives the name.
- **Works without a mouse.** The arrow keys move through the list, Enter picks and Escape closes it, keeping the item chosen before.

> **Where in the code:** `SupplierItemPicker.tsx` and `supplierItems.ts` in `Frontend/src/features/procurement/`; `useAllSupplierItems` and `useSupplierOffers` in `api.ts`; used by `OrderForm` in `OrdersPage.tsx`. The search across suppliers is `GET /api/v1/supplier-items`: `search_offers` in `crates/application/src/procurement.rs` and `crates/infrastructure/src/postgres/procurement.rs`.
> **How it was tested:** `supplierItemPicker.test.tsx` covers the matching, the keyboard and reading every page; the browser test `an order item is found by typing` drafts an order at phone, tablet and desktop sizes. `a_search_says_which_suppliers_sell_an_item` checks the search across suppliers, and `switches a new order to the supplier that sells the item, asking first` checks the button.

# Part 13: Small fixes from the Saturday walkthrough

## The big picture

On Saturday 19 December Braison walked through the system again and wrote down what was wrong or confusing. Five small items were fixed first.

- **The stock request button says what it does.** On a product's page and its stock page, "Transfer to branch" is now "Request stock from main".
- **Fewer fields on a sales order.** "Received by" and "Entered by" are gone from the order form, the order page and the order list, for old orders too. The salesperson is whoever is signed in: the form shows the name and nobody can pick another. An order edited by someone else keeps its first salesperson.
- **Sales staff see their own branch's stock only.** The table of every branch's stock is gone from the new order page. The medicine search and the chosen medicine show only what the order's source warehouse has; the search has no branch filter any more.
- **Demo users are named after their towns.** "Dev Head of Branch A" is now "Dev Head of Kakamega", and the same for the Nairobi and Mombasa users. Loading the demo data again renames them; a name an administrator changed is kept.
- **Long medicine names fit on a purchase order.** In the PDF a long name now goes onto a second line instead of being cut off.

> **Where in the code:** `ProductStockPage.tsx` and `ProductDetailPage.tsx`; `OrderFormPage.tsx`, `OrderPage.tsx`, `OrdersPage.tsx` and `FindMedicines.tsx` in `Frontend/src/features/sales/`; `RENAMED` in `crates/cli/src/seed.rs` and `rename_seeded_user` in `crates/infrastructure/src/postgres/mod.rs`; `crates/api/src/purchase_order_pdf.rs`.
> **How it was tested:** `a_long_item_name_takes_a_second_line` covers the PDF; the sales, inventory and transfers unit tests pass (105); the browser tests `sales-entry`, `sales-orders` and `transfers` pass at phone, tablet and desktop sizes.

# Part 14: Work in My Tasks for the warehouse and receiving

## The big picture

In the same walkthrough a warehouse user could see that a stock transfer was approved but could not find where to send it out. Until now My Tasks listed only approvals. It now also lists work to do, so warehouse and receiving staff open one screen and see what is waiting for them.

- **Transfers to send.** A transfer the head of the supplying branch approved shows for the warehouse there as "Transfer to dispatch". Opening it goes to the transfer, where the dispatch is recorded.
- **Orders to pick, pack and send out.** A sales order shows as "Order to pick", then "Order to pack", then "Order to send out", the same stages as the warehouse board. The person who picked an order does not get it as a packing task, because packing is the second check; the head of the branch still does.
- **Deliveries expected.** A purchase order sent to its supplier shows for whoever receives goods at that branch once its date is today or past, or when no date was agreed. Opening it starts the receipt for that order.
- **Work is not an approval.** These tasks have no Approve or Reject button and never show under "Done by me". A task leaves the list when the work is done on its own screen.
- **Easier transfers list.** On the transfers list the whole row opens the transfer, and the number looks like a link. The button "Confirm receipt" is now "Confirm received".

> **Where in the code:** the five new task types in `crates/application/src/ports/tasks.rs`, who gets them in `crates/application/src/tasks.rs`, and the queries `transfers_to_dispatch`, `warehouse_orders` and `deliveries_expected` in `crates/infrastructure/src/postgres/tasks.rs`. On the web: `Frontend/src/features/tasks/labels.ts`, `Frontend/src/features/workspace/modules.ts`, and `TransfersPage.tsx` and `TransferPage.tsx` in `Frontend/src/features/transfers/`.
> **How it was tested:** `work_waits_for_the_people_who_do_it` follows a transfer from request to approval and checks who sees it, and checks purchase orders due today, later and with no date; the demo seed test checks that the order tasks match the orders at each warehouse stage. The browser test `my-tasks` signs in as the warehouse operator and opens an order to pick.

# Part 15: Delivery location and new customers on the order

## The big picture

The order form asks for less, and a salesperson can add a customer without leaving it.

- **No wait for payment.** For a few days the system held a cash customer's order until finance confirmed the money. That was taken out before it reached the main version, because some customers pay the driver on delivery and their orders would never have left. A cash customer's order now goes straight to the warehouse when it is confirmed.
- **Delivery location is a note box.** It replaces the Customer PO field and the Delivery list. It starts with the customer's saved address and can be retyped for one order. A place the customer did not have is saved to the customer when the order is confirmed, so the next order offers it. "Customer will collect" switches it off.
- **A new customer is added on the order.** "Add new customer" asks four things: name, type, phone and delivery location. The customer is on cash terms, belongs to the order's branch, and needs no licence to be sold to. If the name or phone matches a customer already there, that customer is offered first.
- **No walk-in sale.** Medina is not a shop, so the "Walk-in sale" button and channel are gone. Old walk-in orders still read as they did.

> **Where in the code:** `delivery_at` and `remember_delivery` in `crates/application/src/sales_orders.rs`; `add_address` in `crates/application/src/customers.rs`. On the web: `DeliveryLocation.tsx`, `NewCustomerBox.tsx` and `newCustomer.ts` in `Frontend/src/features/sales/`, with `OrderFormPage.tsx` and `orders.ts`.
> **How it was tested:** `a_cash_order_confirms_at_once_and_a_new_place_is_saved` confirms a cash customer's order through the web API; `a_typed_place_is_a_known_address_or_a_new_one` covers matching a typed place; On the web, unit tests cover the form, and the browser test `sales-entry` adds a new customer and confirms the order.

# Part 16: Importing suppliers from a file

## The big picture

Medina fills in one Excel file per list: products, suppliers, customers and employees. Customers could already be loaded from a file; suppliers had to be typed in one at a time. Braison added a supplier import that works the same way as the customer one: a file is checked first and nothing is created, each row is shown as ready, possible duplicate, already in Medina or wrong, and then a person with approval rights loads it.

- **All or nothing:** loading a file is one database transaction. If one row fails for a reason nobody expected, no supplier is created and the file can be loaded again.
  > **Code:** `apply_supplier_import` in `crates/infrastructure/src/postgres/supplier_import.rs`. **Tests:** `a_failed_import_creates_nothing` makes the second row fail in the database and checks that the first is gone too.
- **Codes for rows without one:** Medina gives the next free `SUP-0001`. Rows with their own code are created first, so a given code can never be one that the file uses further down.
  > **Code:** `next_code` in the same file. **Tests:** `given_codes_never_take_one_the_file_or_medina_uses`.
- **Two people at once:** imports are applied one at a time, and a row named like a supplier added since the check is left out. Two files holding the same supplier therefore create it once.
  > **Code:** the advisory lock and `added_since` in the same file. **Tests:** `files_applied_together_do_not_double_a_supplier`.
- **The template's example row is refused:** before this, forgetting to delete it would have created a real customer called "Example Pharmacy". It is known by its code, `EXAMPLE`, in both imports.
  > **Code:** `is_example` in `crates/application/src/list_file.rs`, which also holds the file reading both imports share. **Tests:** `only_the_code_makes_an_example_row`, and `who_may_check_and_apply` loads the untouched customer template.
- **One screen, two lists:** the upload box, the rows and the past imports are shared by the customer and supplier screens; each gives its own words and links. The buyer checks a file and a head of branch loads it. A head cannot see Procurement, so the page opens for them from the link of the checked file.
  > **Code:** `Frontend/src/components/ListImport.tsx` and `Frontend/src/features/procurement/SupplierImportPage.tsx`. **Tests:** `supplierImport.test.tsx` and the browser test `suppliers-import.spec.ts`.

# Part 17: Importing employees from a file

## The big picture

People were added to Medina one invitation at a time. Braison added an import that reads the employee template and invites everyone in it, each with a role and a branch. It works like the supplier import: check first, nothing happens, then load. The difference is what a mistake costs: a wrong cell here gives someone access they should not have.

- **Wide access needs a tick:** a Director, Finance officer or System administrator, and anyone with "All branches", is left out unless the administrator ticks that row. So is a name that is already in Medina or twice in the file.
  > **Code:** the rules are in `crates/application/src/employee_import.rs`. **Tests:** `people_are_invited_from_a_file_and_sign_in` ticks the director, leaves the finance officer, and checks that only the director is invited.
- **Nobody's access is changed:** an email that is already in Medina is left out, even if the file gives another role. People marked "Does not use the system" are left out and counted.
  > **Code:** the same file, and `insert_invitation` in `crates/infrastructure/src/postgres/identity.rs`, which the single invitation uses too. **Tests:** the same test lists a current member with a bigger role and checks they are left out.
- **All or nothing:** the whole file is one database transaction, and only people who may invite users can check or load a file.
  > **Code:** `crates/infrastructure/src/postgres/employee_import.rs`. Saving, listing and finishing an import is shared with suppliers in `list_import.rs`. **Tests:** the other tests in `tests/e2e/tests/employee_import.rs` cover a failure part way, two files at once, every role in the template, and the wrong role or organization.
- **Each person gets an email:** where login emails are set up, everyone invited is emailed a link to choose a password (Part 19). Elsewhere someone must still make each person's Keycloak account by hand.
  > **Code:** `Frontend/src/features/users/EmployeeImportPage.tsx`, opened from User Administration, with a filter for people joining the January training. **Tests:** `employeeImport.test.tsx` and the browser test `employees-import.spec.ts`.

# Part 18: Importing products from a file

## The big picture

This is the last of the four files. Medina's product list could be loaded before, but only as a list of medicines: no item codes, no packs and no supplier. Braison made the import read the product template, where each row is one item as it is sold, for example a box of 100 tablets of one brand. A row becomes a brand, a product, a stock item and its pack, and is then linked to the supplier it is bought from.

- **Three presses, two people:** the buyer uploads the file and sees at once which rows are ready. "Create products" makes them and sends them for approval. A second person approves, and the suppliers are linked straight after. Nothing can be bought or sold before the approval. At first this took nine presses; Braison shortened it on 1 January 2027 by letting each finished step start the next one.
  > **Code:** `next_step` in `crates/application/src/imports.rs` and `queue_next` in `crates/infrastructure/src/postgres/imports.rs`. **Tests:** `a_template_goes_on_by_itself_when_a_step_did_something`.
- **Linking keeps its permission:** the person who approves often may not manage suppliers. The links are therefore made in the name of the buyer who created the products, and only if the buyer may still do that on the day of the approval.
  > **Code:** `may_link` in the same file. **Tests:** `suppliers_are_linked_by_themselves_only_for_someone_who_still_may`.
- **The screens:** each press has one button, and the page says what comes next.
  > **Code:** `crates/application/src/imports.rs`, and `ImportRunPage.tsx` in `Frontend/src/features/products/`. **Tests:** `tests/e2e/tests/product_template_import.rs` takes a file through every step.
- **Nothing is guessed:** a strength, form or pack that cannot be read leaves the row in review with the reason. So does the same item listed under two codes. The other rows still go on.
  > **Code:** `crates/domain/src/catalogue/item_import.rs` reads a row. **Tests:** the unit tests in the same file.
- **Medina's own item codes are kept:** each stock item remembers its code from the old system. A second file with the same code finds the same item and does not make another.
  > **Code:** `by_code` in `crates/infrastructure/src/postgres/imports.rs`. **Tests:** the same end-to-end tests.
- **Suppliers come last, and can be repeated:** an item is linked to the supplier with exactly the name in the file. A name that is not in Medina is listed with its row; once the supplier is added, "Link again" does the rest.
  > **Code:** `link_item` in the same file. **Tests:** the end-to-end tests, and `takes a product template to linked suppliers in three presses` in `import.test.tsx`.
- **What each form means is built in:** "Eye drops" means drops given in the eye. The template's own forms are known from the start, and vague ones such as "Powder" always go to a person. A meaning Medina approves itself is used instead. Before, one person proposed the list and another approved it.
  > **Code:** `template_forms` in `crates/domain/src/catalogue/item_import.rs`. **Tests:** `the_templates_forms_need_no_mapping_but_an_approved_one_wins`.
- **The page shows one way in:** it opens on the product template, and "Download template" gives the Excel file with dropdowns and instructions. The two older lists are under "Other file types". The list of form meanings is offered only from a file with a word Medina does not know, and to a person who has one to approve.
  > **Code:** `ImportPage.tsx` in `Frontend/src/features/products/`; `product_template` in `crates/application/src/imports.rs`. **Tests:** `keeps the other lists and the mappings out of the way`, and `only_the_template_is_accepted_as_one`.
- **Cold chain:** the template asks whether an item is kept in the fridge, and the product is marked.
  > **Code:** `mark_cold_chain` in `crates/infrastructure/src/postgres/products.rs`. **Tests:** `cold_chain_is_kept_with_the_product`.
- **A long list loads too:** a trial with 5,000 made-up items failed, because every new record held its own lock in the database until the end and the database ran out. Now the import checks for duplicates once, at the end, under a single lock.
  > **Code:** `flag_drafted` in `crates/infrastructure/src/postgres/catalogue.rs`. **Tests:** `drafting_takes_one_lock_and_waits_for_other_writers`.
- **Prices wait:** selling prices, buying prices and VAT stay with the file. A price needs a cost to be checked against, and costs come with the opening stock.

# Part 19: Emailing people a link to sign in

## The big picture

Inviting someone used to be half the job: someone else then had to make their login in Keycloak (the sign-in server) and pass on a password by hand. Now Medina does both. It creates the login with no password in it, and Keycloak emails the person a link to choose their own. A new Users screen shows who has signed in and how each email went, with a button to send another.

- **Nobody else ever knows the password:** it is typed by the person, into Keycloak. Medina never sees it, stores it, shows it or emails it. An administrator who presses "Reset password" only causes an email to that person's own address.
  > **Code:** `send_link` in `crates/infrastructure/src/keycloak.rs`. **Tests:** `someone_who_signs_in_gets_a_reset_for_their_own_login` also checks that nothing goes to an address Medina does not show.
- **A failed email undoes nothing:** the invitation is saved first and the email is sent in the background, with five tries. If it still fails, the Users screen says why and the button sends a new one.
  > **Code:** `crates/application/src/login_emails.rs`, `crates/infrastructure/src/postgres/login_emails.rs`. **Tests:** `a_failed_email_is_retried_then_shown_and_can_be_sent_again`.
- **Opening the link proves the email is theirs:** Medina gives an invitation only to a login whose email is proven. The invitation link does that and sets the password in one go. It works for three days; a reset link works for one.
  > **Tests:** `an_invited_person_is_emailed_a_link_and_signs_in`.
- **A small key, kept in one place:** Medina's own Keycloak account can manage people and nothing else. Its secret is given only to the background worker and is not in the shared realm file.
  > **Code:** `deploy/keycloak/setup-login-emails.sh`.
- **Off until it is set up:** a server without the settings invites people as before, emails nobody, and says so on the Users screen.
  > **Tests:** `an_import_emails_everyone_it_invites_only_where_it_is_set_up`.
- **The screen:** no design exists for it, so it follows the customer list. Inviting one person, changing a role and suspending still have no screen.
  > **Code:** `Frontend/src/features/users/UsersPage.tsx`. **Tests:** `users.test.tsx`.

# Key concepts

### From 2a

- **Transaction:** a group of database changes that succeed or fail *together*. Saving a record, its history row and its audit log happens as one unit, so a half-saved record can never exist.
  > **Code:** each command opens one transaction (`self.pool.begin()`) in `crates/infrastructure/src/postgres/catalogue.rs`. **Tests:** the store tests check the record, review row and audit event all appear together.
- **Idempotency key:** if a phone loses signal and resends "create this ingredient", the server recognises the repeat by its key and doesn't create it twice.
  > **Code:** the key's fingerprint is computed in `crates/api/src/extract.rs` (`idempotency_key`) and stored in the `idempotency_records` table by `claim` in `postgres/support.rs`. **Tests:** `creates_and_review_steps_replay_by_key` sends the same request twice and gets the same record back. `concurrent_creates_with_one_key_make_one_record` fires 8 identical requests at once and checks the database holds exactly one row.
- **Version number (`expected_version`):** if two people edit the same draft, the second gets "someone changed this since you read it" instead of silently overwriting.
  > **Code:** a version check in the store before every edit. **Tests:** `only_drafts_can_be_edited` sends an old version number and expects `409 VERSION_CONFLICT`.
- **Row lock:** when two checkers click "approve" at the same instant, the database makes one wait, so the record is approved exactly once.
  > **Code:** `SELECT … FOR UPDATE` when a record is loaded for a change. **Tests:** `checkers_approving_and_rejecting_at_once_decide_once` fires 8 approve and reject requests at the same moment and checks only one wins. With the lock removed on purpose, it failed every time, which proves it works.
- **Audit log:** every action records who did what, and when. It is append-only, so history can't be erased.
  > **Code:** `audit()` in `postgres/support.rs` writes to the `audit_events` table. **Tests:** `every_command_leaves_audit_evidence` and `reject_and_deactivate_need_a_reason_and_history_is_kept` check the exact list of events and who made each.
- **Organization isolation:** another pharmacy company using the same system cannot see these records; it gets "404 not found".
  > **Code:** every database query includes `WHERE organization_id = …`. **Tests:** `another_organization_finds_nothing` signs in as a user from a second company and checks every route returns 404.
- **Tests and mutation checks:** to make sure the tests really work, the code was sometimes broken on purpose and a test was confirmed to fail. A test that still passes when the code is broken isn't protecting anything; this is how a race test that never actually raced was caught.
  > **Code:** nothing permanent. Each mutation was a temporary edit, undone straight after. **Tests:** the matching test was run against the broken code and confirmed to fail before the code was restored.

### Added in 2b

- **Whole numbers only:** conversions are integers multiplied together, never divided with a remainder, so nothing is ever rounded.
  > **Code:** `Conversion::to_base` and `from_base`. **Tests:** `round_trips_and_sums_are_exact`.
- **Generated column:** the database computes a barcode's lookup key itself from the printed text, so the key can never disagree with the barcode.
  > **Code:** `lookup_key … GENERATED ALWAYS AS (barcode_key(barcode))` in the 2b.2 migration. **Tests:** `barcodes_are_checked_and_keyed_like_the_domain` compares it with the Rust function.
- **Deferred check:** a rule checked when the transaction commits rather than after each statement. "Retire version 1, approve version 2" passes even though for a moment no version is approved.
  > **Code:** `sku_uoms_keep_barcoded_units` in migration `…02`. **Tests:** `a_barcoded_unit_keeps_an_approved_version`.
- **Locks:** a row lock (`FOR SHARE`) makes a conflicting change wait for the first transaction to finish; an advisory lock is a named lock on an idea (one barcode code) rather than on a row.
  > **Code:** `guard_packaging_parents` (row lock) and the `barcode:<org>:<key>` advisory lock in the store. **Tests:** the two-transaction race test and `stewards_racing_on_one_barcode_unit_or_alias_leave_one`.
- **Probes:** before fixing a suspected bug, a small throwaway test showed it happening, so only real bugs were fixed.
  > **Code:** nothing permanent. **Tests:** each review's findings and probes are recorded in the slice's plan.

### Added in 2d

- **File fingerprint (hash):** a short value computed from every byte of a file. The same file always gives the same fingerprint, so a repeated upload is recognised and nothing is imported twice.
  > **Code:** SHA-256 in `read_csv`; `import_runs` is unique per organization, kind and fingerprint. **Tests:** `the_same_file_again_returns_the_first_run_and_writes_nothing` and `concurrent_stages_of_one_file_make_one_run`.
- **Staging:** keeping raw input exactly as received, apart from the real catalogue, so every record can be traced back to the row it came from.
  > **Code:** `import_rows` and `import_row_records` (both append-only). **Tests:** `staged_rows_and_files_cannot_be_changed` and `row_records_are_kept_and_a_code_names_one_record`.
- **Review reason instead of a guess:** when the data is unclear, the row is set aside with a named reason for a person, never filled in.
  > **Code:** review reasons in `crates/domain/src/catalogue/list_import.rs`. **Tests:** `a_row_result_is_a_candidate_or_reasons` and the parser's unit tests.

### Added in increment 3

- **Ledger and projection:** the ledger (postings and entries) is the truth; the balances are a projection, a running total computed from it. If they ever disagreed, the ledger would win, and the reconciliation function would show the difference.
  > **Code:** the trigger `inventory_entries_apply` and the function `stock_ledger_differences` in the stock ledger migration. **Tests:** every schema test ends by checking there are no differences.
- **Deferred check:** some rules can only be judged once all of a posting's lines are written (for example, "a move from quarantine to available must not lose any units"). The database checks them when the transaction commits, and refuses the whole posting if one fails.
  > **Code:** the constraint trigger `inventory_postings_rules`. **Tests:** `each_kind_of_posting_keeps_its_rules_at_commit`.

### Added in 2c

- **Search form:** text is compared after the same clean-up on both sides (lower case, punctuation as spaces), done by one database function, so the stored names and the query can never be cleaned differently.
  > **Code:** `catalogue_search_text` in the 2c migration, and generated columns such as `products.search_label`. **Tests:** the search test finds "synthamox-forte" by the wording "Synthamox Forte 5g Caps".
- **Match tiers:** results are ranked by how they matched, and each says so, so a screen can show an exact hit differently from a partial one.
  > **Code:** the `VALUES` list in `crates/infrastructure/src/postgres/search.rs`. **Tests:** a brand match comes before a word match even when the word match's label sorts first.

### Added in increment 7

- **One transaction for a document and its stock:** a goods receipt, the stock it adds and the order it fills are saved together, or not at all. If any part fails, nothing changes, so the order can never say "received" without the stock being there.
  > **Code:** `post_receipt` in `crates/infrastructure/src/postgres/receiving.rs` calls `post_in` and `commit_ledger` in `crates/infrastructure/src/postgres/inventory.rs`. **Tests:** `receipts_are_checked_against_the_order` refuses posts part-way and checks that no stock appeared.

### Added with the screens

- **Showing is not allowing:** a screen hides or greys out what a person's role cannot do, but only to keep the screen clear. The API checks every permission again on every request, so a hidden button is never the thing that keeps someone out.
  > **Code:** `procurementAccess` in `Frontend/src/features/procurement/access.ts` decides what to show; the checks that count are in the backend services (`take_step` in `crates/application/src/purchase_orders.rs`). **Tests:** `drafts an order from the supplier's items and submits it for approval` checks that the buyer gets no Approve button; the backend's own tests cover the refusal.

### Added with the demo seed

- **A replayed answer is a snapshot:** repeating a request with the same key returns the answer saved the first time, even if the record has changed since. That is right for a phone that resends a request a second later. A program that comes back hours later has to read the record as it is now before deciding what to do next.
  > **Code:** `order` in `crates/cli/src/demo_seed.rs` creates with a key, then reads the order with `sales_orders::get` before each stage. **Tests:** `demo_seed_leaves_every_sales_and_finance_stage_and_runs_again` runs everything twice and compares every table.

# Where things stand

| Slice | State |
| --- | --- |
| 2a. Catalogue core | Merged into `main` ([PR #2](https://github.com/hassankirwa/medina/pull/2)) |
| 2b. Packaging | Merged into `main` ([PR #3](https://github.com/hassankirwa/medina/pull/3)) |
| 2c. Search | Reduced version done for the prototype: approved products by name, wording, brand, generic or ATC code; barcodes, aliases and suggestions later |
| 2d. Import, reduced | Done (R1 to R7): imports through the API, rehearsed on the real file; drafting and batch review run in the background |
| 3. Stock ledger, core | Done: 3.1 (database tables and rules), 3.2 (posting service), 3.3 (web API), 3.4 (stock in product search) |
| 7. Suppliers, buying and receiving, core | Done: 7.1 (suppliers and supplier items), 7.2 (purchase orders), 7.3 (goods receipts), 7.4 (quality release), 7.5 (the walkthrough and demo data), merged into `main` ([PR #3](https://github.com/hassankirwa/medina/pull/3)); 7.6 (names on procurement answers, for the screens), 7.7 (search as you type on suppliers and orders), 7.8 (demo data on the client's real medicines, `medina dev demo-data`; procurement screens next) |
| Procurement screens (frontend F6.4–F6.7) | Merged into `main` ([PR #8](https://github.com/hassankirwa/medina/pull/8)): suppliers, purchase orders, phone receiving, quarantine release; walked through on the local stack with the demo data. To do: run the browser tests |
| Demo data in one command (7.10) | Done: `medina dev demo-seed` runs `dev seed` and `dev demo-data`, then adds sales and finance demo data at every stage; safe to run again; `--no-catalogue` for machines without the client's file |

`./scripts/check.sh` passes with 800 tests across the whole repository, and `medina dev demo-seed` loads demo data for every module in one command. The backend for the 5 December prototype is complete: a new medicine can be bought, received, checked and found in stock, `medina dev seed` loads a small synthetic walkthrough, and `medina dev demo-data` loads the client's real medicines with demo packs, prices and stock. The procurement screens for that story are built in the web app.
