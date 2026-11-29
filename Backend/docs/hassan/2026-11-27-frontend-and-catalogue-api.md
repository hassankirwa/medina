# 2026-11-27: what changed on `HassanFrontend` (for Braison)

Hassan, with Claude Code. Branch `HassanFrontend`, from merging `main` at `d3f2623` (your PR #3) to `5ee69da`, plus the commit that adds this note. Most of the work is frontend, but four commits change backend code or dev setup. They are listed first, because they affect your branches.

## What you need to do

1. **Expect conflicts in the catalogue list code.** `CatalogueStore::list` and `catalogue::list_records` each gained a parameter (section 2). Merge `HassanFrontend` before you change those functions.
2. **Follow two OpenAPI rules in new handlers** (section 1). Two new tests fail if a handler breaks either:
   - Give every `#[utoipa::path]` an `operation_id` if the function is called `list`, `get`, `create` or `update`, or anything else another module also uses.
   - Add `#[into_params(parameter_in = Query)]` to every query-string `IntoParams` struct.
3. **Local dev:** to get `admin2@`, reload Keycloak and unlink the users who had signed in before. The runbook now gives both steps (section 4).

## Backend changes

### 1. OpenAPI: unique operation IDs, query parameters declared as query (`b33a254`)

The API behaved correctly; only `docs/api/openapi.json` described it wrongly, in two ways that give generated clients wrong types without any compile error.

- **Repeated operation IDs.** utoipa uses the handler's function name. `list`, `get`, `create` and `update` were each used by up to 8 routes. openapi-typescript keys operations by ID, so the last route won. The frontend's catalogue list was typed as audit events, catalogue create as a branch, and suppliers, purchase orders and goods receipts as one another.
  - **Fix:** 24 handlers now set an `operation_id` naming their resource, such as `list_suppliers` or `get_purchase_order`. Function names and routing are unchanged.
- **Filters declared as path parameters.** `AuditQuery`, `users::PageQuery` and `catalogue::ListQuery` lacked `#[into_params(parameter_in = Query)]`. Their 11 filters were documented as required path parameters, and openapi-fetch drops a path parameter the URL doesn't have, so a catalogue `status` filter was never sent.
  - **Fix:** the attribute on those three structs.
- **Guard:** two tests, `openapi::tests::operation_ids_are_unique` and `path_parameters_are_in_the_path`, both failed before the fix. The frontend's `Frontend/scripts/gen-api.mjs` also refuses to generate types from a spec with either problem.

### 2. `GET /api/v1/catalogue/{collection}?q=`: typed-text filter (`9ebecdf`)

**Why:** the frontend's record pickers (choose a formulation, brand, SKU…) loaded whole collections. That doesn't scale to the 1,870 imported products.

**What:**
- **Match rule:** a record matches when `q` starts a word of its name, both put through 2c's `catalogue_search_text`. So `amox` finds "Co-Amoxiclav" but `moxi` finds nothing.
- **Names:**
  - the label people see
  - for products, also the source wording
  - for SKUs, also the stock code in its `SKU-000123` form (built in SQL like `StockCode`'s `Display`, without `lpad`'s truncation)
- **Validation:** blank `q` means no filter. Over 100 characters, or no letter or digit, gets a 422 on `q`.
- **Unchanged:** status, parent, paging and visibility rules. `q` never shows a reader drafts.
- **Code:**
  - `CatalogueStore::list(…, parent, text: Option<&str>, page)`
  - `list_records(…, parent, text, page)`
  - validation in `catalogue::list_text`
  - per-entity expression in `postgres::catalogue::search_expression`
- **No migration:** matched on the fly, without an index, which is fine at thousands of rows per organization.

**Tests:**
- unit test `list_text_is_trimmed_and_needs_a_letter_or_digit`
- store test `lists_filter_by_text_from_the_start_of_a_word` (it also runs the filter on all nine record types to check the SQL)
- API test `lists_find_records_by_typed_text`

### 3. `GET /api/v1/catalogue/skus?parent_id=<product>` (`5fed640`)

**Why:** the product page found a product's SKUs by loading every SKU, because `parent_id` was refused for `skus`.

**What:**
- `accepts_parent_filter` now includes `Sku`, and the store filters on `product_id`. `skus_product_idx` already covers it.
- Visibility is unchanged: readers still see approved SKUs only.

**Tests:**
- API test `skus_list_by_product`.
- The two unit tests that pinned the old rule now pin the new one, and the store test checks that its parent columns match `accepts_parent_filter` for every record type.
- `packaging.rs` now checks the refusal on `formulations`.

### 4. Admins are the catalogue stewards (`2ee2c3e`), BD-38

**Decision:** Hassan decided the system admins do catalogue stewardship, with more than one admin later. The implementation changes no permissions:
- Each admin is given both `system_admin` and `catalogue_steward`.
- `system_admin` alone still means users, branches and sessions.
- Stewardship can later move to other staff by changing role grants.
- ADR 0009's four eyes is unchanged, so approving catalogue records needs two admins.
- Recorded in `access_model.md` and `BUSINESS_DECISIONS.md`.

**Dev seed and realm:**
- `admin@` gets both roles.
- A new `admin2@medina.test` has both roles; it's in the realm file too.
- `steward@` and `steward2@` stay, because `prototype.rs` uses them.
- The seed never changes existing users, so on an existing dev database grant `admin@` the role with `PUT /api/v1/users/{id}/access`, or reset the database.

**Runbook fix:** "New dev users after a realm change" said signed-in users relink on their next sign-in. They don't:
- The re-imported Keycloak gives every user a new subject.
- Medina keeps the old `idp_subject`.
- So those users get `ACCOUNT_NOT_PROVISIONED`. That happened to `admin@` tonight.

The runbook now gives the dev-only SQL that unlinks them.

### 5. Merge of `main` (`af70171`)

The only conflict was in `docs/runbooks/local-development.md`. It kept both sides: the login-theme bullet from this branch, and your fuller dev-user list with the prototype-data and new-dev-users sections.

## Frontend (for context)

`Frontend/docs/TASKS.md` has the details.

- **Products module (F2):**
  - product browser and search, showing available and on-hand stock at the working branch
  - product detail, with stock by location and batch
  - catalogue lists per record type
  - draft and edit forms for all nine record types
  - submit, approve, reject (comment required) and deactivate; Approve is disabled, with the reason, on the user's own work
  - review queue, duplicate flags, packaging and audit history
- **Record pickers** search as you type, using `?q=` above.
- **Catalogue import** is now a tab of Products (Products → Import), and the separate Data Import tile is gone:
  - it imports only the catalogue, its users are the stewards, and the frontend plan already listed its screens under Products
  - screens: upload, runs, run detail (read, make drafts, submit and approve, polled until done; rows by review reason), and dosage-form mappings with four eyes
  - opening balances (the director's `imports.commit`) will go in Inventory
- **Checks:**
  - unit and integration: 62 tests
  - mock-mode e2e: 44 runs at phone, tablet and desktop
  - headed walkthroughs against the local stack: Products, 20 steps; import with `admin@` and `admin2@`, 14 steps

## Asks for the backend (not blocking)

- **Import, code to SKU mapping:** the plan's "Import: mapping" screen maps a legacy code to an approved SKU. It needs an API.
- **Import, dry-run reconciliation:** counts and differences before approval, plus a review export.
- **Unit list endpoint:** the forms suggest unit codes from the seeded list, because the organization's `inventory_units` can't be read through the API.
- **Actor names in audit events:** `actor_label` is null for users. Stewards can't read `/users`, so the UI shows "you" or "another steward" instead of a name.
- **2c barcode tier:** search by barcode, so the frontend's barcode-lookup screen can be built (F2.9).

## Checks on the final commit

- **Backend:** `./scripts/check.sh` (macOS, Postgres 17 in Docker): fmt and clippy clean, migrations applied, 434 passed, 1 ignored, OpenAPI up to date.
- **Frontend:** `npm run check` green.
