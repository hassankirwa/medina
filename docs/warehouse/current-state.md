# Medina warehouse restructure: current state (Phase 0)

- **Status:** draft for the owner's approval. Written 24 Dec 2026.
- **Read against:** branch `GS1-Medina`, created from `UAT` at commit `cd6e14c`. `origin/real-branches` was then merged in with the owner's approval (merge `f34287c`, no conflicts).
- **Database:** `medina_gs1` (container `medina-gs1-postgres`, `127.0.0.1:5435`), restored from a UAT dump of 24 Dec 2026 at migration `20261226000002`. All 147 tables match UAT row for row; `stock_ledger_differences` and `finance_open_item_differences` return nothing. UAT holds 3 sites (MAIN Nairobi, BR-A Mombasa, BR-B Kisumu), 165 stock balances and **no barcodes**.
- **Owner's answers (24 Dec 2026):** merge `real-branches` (done); keep its long codes and add a 3-letter `site_code` (plan D18); status model of section 7.1 (plan D19); artifacts stay public (plan D20). Still open: plan questions 8–11.
- **Covers:** `docs/warehouse/plan.md` section 3 and `plans/pending/finance-revision.md` section 3, row by row, plus the constraints and decisions Phase 1 depends on.
- Paths: `B/` = `Backend/`, `app/` = `Backend/crates/application/src/`, `infra/` = `Backend/crates/infrastructure/src/postgres/`, `M/` = `Backend/migrations/`.

---

## 1. Stack, and how to run, test and migrate

| Item | Today |
|---|---|
| Backend | Rust modular monolith: `domain ← application ← infrastructure ← api / worker / cli` (Axum, Tokio, SQLx, PostgreSQL, Keycloak). Rules in `B/AGENTS.md` |
| Frontend | React + TypeScript + Vite, Vitest and Playwright (`Frontend/package.json`) |
| Local services | `docker compose -f B/deploy/compose.dev.yml up -d --wait` (Postgres and Keycloak) |
| Migrate | `cargo run -p medina-cli -- migrate run`. Migrations are append-only, named `YYYYMMDD` + 6-digit sequence. The latest is `20261226000002_stock_counts.sql`, so the **next is `20261226000003`**. A new enum value needs a migration of its own |
| Backend checks | `B/scripts/check.sh` (fmt, clippy, migrate, `cargo test` against real Postgres, OpenAPI drift). Needs `DATABASE_URL` |
| Frontend checks | `npm run check` (API drift, typecheck, lint, format, tests, build) |
| Seeds | `medina dev seed`, `dev uat-users`, `dev uat-seed` (`B/crates/cli/src/`) |
| UAT server | Docker stack `medina-uat` (see `CLAUDE.md`). **`GS1-Medina` must never be deployed there or run against its database** |

`GS1-Medina` needs its own database copy (plan 0, Git and environments). It has not been made yet. Do that before Phase 1 migrations.

---

## 2. Branches: `UAT` and `real-branches`

- The two branched apart at `3d633f0`. UAT has the UAT seed and Docker deploy (`c5872d7`, `cd6e14c`). `real-branches` has the branch import (`9966722`), PO item search (`71cd171`), walkthrough fixes (`95c4651`, `ad51382`) and merge `8fb85d1`.
- `git merge-tree` reports **no conflicts**.
- **The two seeds disagree:** UAT seed renames BR-A to Mombasa and BR-B to Kisumu (`B/crates/cli/src/uat_users.rs:42-46`). `real-branches` makes BR-A Kakamega and BR-B Mombasa. Kisumu is not one of the 11 branches. Choose one before merging.
- **Branch codes on `real-branches` conflict with the plan.** `B/deploy/branches/medina.csv` uses `MAIN`, `KAKAMEGA`, `MALINDI`, `MIGORI`, `MOMBASA`, `NAKURU`, `NANDI`, `NAROK`, `BOMET`, `KERICHO`, `GARISSA`. The plan uses `HQ`, `KKG`, `MLD`… and the branch bin regex needs **3 letters**. A branch code can never change after it is created (`BranchChanges` holds only name, timezone, active: `app/ports/store.rs:67-71`). Branch codes allow up to 20 characters (`B/crates/domain/src/organization/mod.rs:43-56`).
  - **Recommendation:** keep `branches.code` as the permanent system key and add a separate `site_code` (3 letters, plan section 5) for labels and bin prefixes. Then the CSV can be imported as it is, and `MAIN` keeps its ID (plan 14.4).
- The CSV has no legal names (plan open questions 1–2 stay open).

---

## 3. `plan.md` section 3, checked

| Need | Plan said | Verdict | Evidence | Note |
|---|---|---|---|---|
| One main warehouse plus branches | Yes | **Confirmed** | `M/20261116000002_identity_organization.sql:40-41` (`branches_one_main_warehouse`). Line 39 is the comment | Branch kind can never change |
| Nested locations, bins, transit | Yes | **Confirmed** | Same file `:43` enum `warehouse, store, bin, transit`; `dispatch` added at `M/20261212000006_fulfilment_kinds.sql:17`; nesting `:49, 59-64` | Code: `^[A-Z0-9][A-Z0-9_.-]{0,39}$` (`:50`), **unique per organization**, not per site (`:57`). No code path updates a location after creation |
| Quarantine, QA release by two people | Yes | **Partly** | `M/20261127000004_quality_decisions.sql:62-65` | Only blocks the person who **posted** the receipt. Whoever drafted it is not checked. Quarantine is a status at the same location, not a quarantine location. Plan D6 needs more |
| Earliest-expiry reservation | Yes | **Confirmed** | `B/crates/domain/src/inventory/reservations.rs:94-123`; `infra/reservations.rs:44-56` (advisory lock per org/site/SKU), `:167-185` (`FOR UPDATE`) | Already across **all** locations of one site. Transfers only *show* FEFO; the dispatcher picks batches by hand (`app/transfers.rs:66-67`) |
| Two-step transfers with found/lost | Yes | **Confirmed** | `M/20261209000002_transfers.sql:14-15, 84-85, 116-123, 179-210, 245-266` | draft → submitted → approved (second person, DB) → dispatched → received. Short quantity stays in transit until found or lost. Main warehouse → branch only, checked in the app (`app/transfers.rs:292-305`) |
| Pick, then second person packs | Yes, customer orders | **Confirmed** | `M/20261212000009_sales_delivery.sql:269-313`, guard replaced in `M/20261212000012_pack_override_holder.sql:5-35`; `app/delivery.rs:83-112` | Head of branch can override with a reason. Plan D11 says *never*: decide whether that override stays |
| Pack and case sizes | Yes | **Partly** | `M/20261120000001_catalogue_packaging.sql:117-157` (`sku_uoms`), `:204-239` (`barcodes`, gtin8/12/13/14 with check-digit CHECK) | Each unit is a flat factor of the base unit; no pack → case → pallet chain, no pallet unit |
| Bin moves, put-away, splitting by hall | No | **Confirmed** | Posting rules in `M/20261226000002_stock_counts.sql:432-560`; pick lists per whole site `app/fulfilment.rs:63-80` | Only workaround is a two-line adjustment, which is wrong for this |
| More than one dispatch spot per site | No | **Confirmed** | `M/20261212000007_sales_fulfilment.sql:12-13` (`locations_one_dispatch_per_site`); also `locations_one_transit_per_site` at `M/20261209000002_transfers.sql:360-361` | Pick and dispatch code assumes one, made on first use |
| Nairobi separate from HQ | No: one site `MAIN` | **Confirmed** | `B/crates/cli/src/seed.rs:27-35`; renamed "Nairobi" by `uat_users.rs:42-46` | It sells (`app/sales_orders.rs:674-679`) and invoices (invoice `site_id` = order site, `infra/invoicing.rs:306, 418`). BD-52 says the main warehouse may sell: D15 reverses BD-52 and needs a new BD |
| Recalled, rejected, returned, suspected fake | No | **Confirmed** | `M/20261126000001_stock_ledger.sql:5` (`available, quarantine, damaged, expired`) | **Any status can move to any status** by a bucket move; plan section 8 transitions do not exist yet |
| Pick, pack, check on transfers | No | **Confirmed** | `transfer_picks` only records what the dispatcher took | |
| Customer payments and balances | Separate plan | See section 5 | | |
| Stock counts | Yes | **Confirmed** | `M/20261226000002_stock_counts.sql` (freeze, four eyes) | No schedule, no job |
| Zone type | No | **Confirmed** | | |
| Cold-chain flag | Yes | **Confirmed** | `M/20261205000002_product_profiles.sql:48` | |
| Controlled and look-alike flags | No | **Confirmed** | Same file `:24-26` (schedule only `otc`, `rx`; "controlled classes wait for BD-34") | BD-34 must be decided for `CTRL` |
| Put-away suggestion, refill | No | **Confirmed** | `planning.replenishment.run` exists but is unused | |
| Location labels, GLN, eTIMS ID, recall, temperature | No | **Confirmed** | Searched code, migrations and frontend | eTIMS columns exist on invoices but nothing writes them (`M/20261221000001_sales_invoices.sql:68-72`) |
| Settings for GS1 and PPB | No | **Confirmed** | Org-level governed settings exist (`M/20261206000003_governed_settings.sql:30-71`, keys at `M/20261222000002_credit_control.sql:13-15`) | **No site-level settings and no feature flags.** Reuse the governed-settings proposal pattern; add a site table |

### Ledger, cost and checks (plan section 10 invariants)

- Ledger is append-only by trigger (`M/20261126000001_stock_ledger.sql:229-243`); balances are written only by triggers (`:246-267`), keyed `(organization, location, sku, batch, bucket)` with no negatives (`:163-178`).
- `stock_ledger_differences(org)` is a **function**, not a view (`:336-349`).
- Average cost: one pool per organization, `sku_costs` (BD-07). Transfers at cost + 2% move only `branch_sku_costs` (BD-20, BD-44). Plan D5 matches.

---

## 4. Telesales and HQ stock (plan 11.4)

- Each sales order has one `site_id` and reserves stock there only (`M/20261212000002_sales_orders.sql:28-29`). The site may be the main warehouse or any branch the user can sell at.
- So **orders at `MAIN` sell straight from main-warehouse stock and invoice from it.** After the split (D15) these must move to the 11.4 flow (transfer HQ → Nairobi plus a Nairobi sale, in one transaction).
- Invoices: drafted from deliveries, issued by finance (`app/invoicing.rs:62, 93`). Number `INV-<year>-<n>` is per organization. No eTIMS integration and no branch ID field.

---

## 5. `finance-revision.md` section 3, checked

All 19 claims hold. Corrections:

| Claim | Correction | Evidence |
|---|---|---|
| Oldest first | By **due date** first, then entry date | `infra/customer_payments.rs:483-500` |
| Cash-only branch checks | Stricter: cash **must** have a branch and M-Pesa/bank **cannot** | `M/20261220000001_finance_ledger.sql:35, 78` |
| `pick_journal` | "First" = lowest code; bank and M-Pesa ignore branch | `app/customer_payments.rs:220-243` |
| Payment screen text | Confirmed wrong: invoices apply nothing automatically | `Frontend/src/features/finance/receipts/RecordPaymentPage.tsx:525`; `infra/invoicing.rs:534-618` |
| Difference checks | SQL **functions**, not views | `stock_ledger_differences`, `M/20261220000002_finance_matching.sql:113` |
| `match_in` | In `infra/finance.rs:558`, not `invoicing.rs` | |
| BD file | `Backend/docs/BUSINESS_DECISIONS.md`; next free is BD-62 | |
| Creating branch accounts | Only the migration seed creates finance accounts and journals; no app code does | `finance_ledger.sql:428-488` |
| Balance approver role (FR8) | Branch scope belongs to the **user**, not the role: the role would apply at every branch that user can reach | `M/20261116000002_identity_organization.sql:133-168` |

---

## 6. Rules rechecked on 24 Dec 2026 (plan section 4)

| Source | Finding | Effect on the plan |
|---|---|---|
| Court ruling (Citizen, 23 Dec 2026) | Suspension of mandatory **unit-level** serialisation kept; batch-level traceability may still be enforced; onboarding to Facility 360 and Practice 360 continues; a licence renewal should not be refused only for unfinished onboarding. No end date | Wording fix only. `gs1.require_pack_serial = false` stays |
| PPB *Standards for Authentication and Traceability* (CEO/EIU/GUD/107, rev. 0, 27 Nov 2026) | Reporting uses **GS1 EPCIS 2.0** (XML or JSON-LD): shipping and receiving events with source and destination GLNs, packing and unpacking (aggregation), decommissioning, recall and destruction. GTINs and GLNs must be **registered with PPB** before use. DataMatrix: GTIN first, then 21/17/10 in any order, FNC1 after variable fields. Annex VII: stock finished before 1 Jan 2027 may be sold under batch traceability | Phase 9 adapter has a defined target. **`scan_events` and the ledger must keep enough to build an EPCIS event later:** event time and offset, GLN of the site, business step, disposition, GTIN + lot (+ serial, SSCC) |
| PPB GDP guideline, July 2019 | 30 °C and 75% RH, 2–8 °C, twice-daily readings, mapping for at least a year and every 2–3 years, yearly KEBS calibration, records kept shelf life + 1 year, self-inspection twice a year: all as in the plan. Also: stock records kept **5 years for narcotics, 2 for other drugs**; purchase and sale records **5 years** | Add retention settings. GDP Version 2 (2023) still not read |
| KRA VAT guide | Tax point = earliest of delivery, invoice or payment | finance 10A confirmed |
| KRA TIMS schedule, July 2026 | Vaccines, insulin, medicaments, syringes listed as exempt | finance 10B in line; accountant still checks |

---

## 7. Conflicts with plan section 10

1. **Statuses vs locations.** Today "picked", "ready to ship" and "in transit" are *where* stock is (dispatch and transit locations, bucket `available`), not a bucket. Adding them as buckets would record the same fact twice.
   **Recommendation:** buckets carry quality state only. Proposed mapping:

   | Plan status | Model |
   |---|---|
   | Released | bucket `available` (keep the word in the UI) |
   | Receiving, Quarantine | bucket `quarantine`; Receiving = at a `RECV` location |
   | On hold | new `on_hold`; existing `damaged` stays and is shown as "On hold: damaged" (no rename of UAT data) |
   | Returned, Rejected, Recalled, Suspected fake | new buckets |
   | Expired | keep `expired` |
   | Picked, Ready to ship, In transit | location type plus handling unit (SSCC) status, not a bucket |

   Every new bucket means rewriting `check_inventory_posting()`, `quality_decisions_bucket`, Rust `check_line` (`B/crates/domain/src/inventory/mod.rs:179-264`) and the reservation filters, and adding a transition table enforced in the database.
2. **One dispatch and one transit location per site:** drop `locations_one_dispatch_per_site` and change how pick and dispatch find their staging location (lanes A–E).
3. **Location codes are unique per organization:** fine with the plan's prefixes; keep the rule.
4. **No way to edit locations:** the backfill (hall, zone…) needs a new update path with audit.
5. **Splitting MAIN:** Nairobi must be a new `branch`; its stock moves by real transfers at cost + 2%. Open orders, reservations, counts and price lists stay on MAIN until they finish (plan 14.9). Branch profit reports will show the opening transfer.
6. **Packaging:** add an ordered level (pack, case, pallet) and parent to `sku_uoms`, or a new table; GTIN stays in `barcodes`.
7. **Feature flags per site:** none exist; Phase 1 must add them (plan 14).

---

## 8. Behaviour to lock in with tests before Phase 1

| Behaviour | Test | State |
|---|---|---|
| FEFO across two locations of one site | `B/tests/e2e/tests/reservations.rs:325` `earliest_expiry_first_partial_lines_and_exact_release` (store + bin) | Existing |
| Two people reserving the last pack | `reservations.rs:898` `concurrent_reservations_never_promise_more_than_there_is` | Existing |
| QA release refused for the receipt poster | `goods_receipts.rs:1789-1795` (database rule) | Existing |
| Average cost after receipt and reversal | `pricing.rs:304` `receipts_cost_their_lines_and_move_the_average` | Existing |
| A transfer never changes company stock value; only branch cost moves | `transfers.rs` `a_transfer_never_changes_the_company_stock_value` | **New** (Phase 0) |

Run on 24 Dec 2026 against the `medina_gs1` server, after the merge: `transfers` 9 passed (new test included); `goods_receipts`, `pricing`, `reservations` 24 passed; `cargo fmt --check` and `cargo clippy -p medina-e2e --all-targets -D warnings` clean. The full `scripts/check.sh` (whole workspace and frontend) has not been run.

## 8a. Backup restore problem found

A plain `pg_restore` of the UAT dump fails: SQL function `barcode_key(text)` calls `gtin_check_digit_ok(code)` without `public.`, and `pg_restore` runs with an empty search path, so table `barcodes` and 17 dependent objects are not created (18 errors). The `medina_gs1` copy was restored through SQL with that one call qualified. **Fix on UAT** with a migration that qualifies the call or sets `search_path` on the function, then prove a restore (plan 14.1).

---

## 9. Proposed table names

Following the code's conventions (plural snake case, `organization_id` on every row):

| Plan name | Proposed |
|---|---|
| `organization_settings` | extend `setting_proposals` with key `compliance_codes` |
| `site_settings` | `branch_compliance` (branches are called `branches` in the code) |
| `settings_history` | reuse the proposal history and `audit_events` |
| Site code, GLN, route | new columns on `branches`: `site_code`, `gln`, `legal_name`, `route_code`, `route_stop` |
| `handling_units`, `handling_unit_contents` | as planned |
| `scan_events` | as planned, plus EPCIS fields (section 6) |
| `tasks` | `warehouse_tasks` (avoid clashing with My Tasks) |
| `routes` | reuse `delivery_routes` (`M/20261211000001_customers.sql:30-45`) |

---

## 10. Questions for the owner

Answered 24 Dec 2026: merge `real-branches` (yes, done); long codes plus `site_code` (yes); status model (yes); artifacts stay public.

Also settled by the plan itself (recorded as plan D22): the picker-checks-own-order override is removed (D11); QA release is refused to whoever drafted or posted the receipt (D6); "controlled" is a per-product flag the pharmacist ticks.

Scope (plan D21): `GS1-Medina` carries both `plan.md` and `finance-revision.md`.

Still open (plan section 18, question 8): sample data naming. UAT seed calls BR-A Mombasa and BR-B Kisumu; `real-branches` calls BR-A Kakamega and BR-B Mombasa, and BR-A's sample customers and routes are Mombasa's. After the merge, a fresh `dev uat-users` leaves BR-A as "Kakamega (dev)" with Mombasa customers. It does not affect GS1 work or the `medina_gs1` copy.
