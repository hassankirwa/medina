# Branch pricing, price list import/export, and stock transfers

Source design: Claude Design canvas "Medina Products Module"
(https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), screens A–E and B2, read 2026-12-06.
Decisions it builds on: BD-04 (minimum markups), BD-07 (one weighted-average cost pool per
organization), BD-20 (branch supply is an internal transfer at cost + 2%), BD-23 (the branch
10% applies to the transfer price: KES 100 → 102.00 → 112.20), BD-42/43 (who approves and who
sees cost), ADR 0006 (sender posts dispatch, receiver posts receipt), ADR 0012 (stock ledger).

## The rules being built

1. Transfer price = organization weighted-average cost × (1 + transfer markup); 2% today, from
   the approved `pricing` setting. Calculated, never typed.
2. Branch cost = the moving average of the transfer prices the branch received (BD-23, Q2).
   Before a branch's first transfer of a SKU, it is today's org average × (1 + transfer markup).
3. Branch minimum = branch cost × (1 + branch-selling markup), 10% today, rounded up to the cent.
   Under the margin basis: cost ÷ (1 − m) at each step.
4. An organization-list price must meet the highest branch minimum, because every branch that
   has no price of its own inherits it (decided 2026-12-06). Today's code checks it against
   organization cost × 1.10 instead; this plan changes that.
5. A branch sells at its own approved branch price where one exists, and at the organization
   list price otherwise. The Nairobi warehouse (MAIN) sells from the organization list only.
6. Below the minimum: allowed only with the approver's override and written reason (as today).
   Gross margin under 15% is flagged, never refused.
7. Company figures (valuation, company margin) use the organization cost only. The 2% is an
   internal charge and never enters company stock value.
8. Cost, branch cost, minimum, markup and margin are shown to `pricing.manage` and
   `pricing.approve` only. `pricing.quote` sees selling prices and their source.

## Phases

### Phase 0: Ground work
Verified when: the new designs are in the repo, and the decisions are recorded in
BUSINESS_DECISIONS.md and a transfers ADR.
Files to touch: `Frontend/assets/Designs/products-module/*`, `Backend/docs/BUSINESS_DECISIONS.md`,
`Backend/docs/adr/0014-stock-transfers.md`, `Backend/docs/data_dictionary.md`

#### Step 0.1: Copy the new screens and record the decisions (Size: S)
- Acceptance criteria: PriceLists, Transfer, PriceImport, and the updated PriceChange,
  ProductDetail and MobileLookup designs are copied, and the README lists them. BD-04 and BD-23
  are marked built for branch prices, and a new BD records rule 4 and the gate answers.
  ADR 0014 records the transfer lifecycle (Q1) and branch cost (Q2).
- Verification command: `git diff --stat` (docs only)
- Test seams: none (docs)
- Blocked by: gate approval

### Phase 1: Branch prices (screens A, B, C, E)
Verified when: a finance user can set a Mombasa price for Panadol through a request that a
second person approves; product detail, Price lists and mobile lookup show the branch price; a
price under 278.26 (cost 248.00) needs the override; sales staff never see cost.
Backend gate: `set -a; . ./.env; ./scripts/check.sh`. Frontend gate: `npm run check`, plus e2e
in mock mode.

#### Step 1.1: Domain: transfer price, branch cost and branch minimum (Size: S)
- Acceptance criteria: `transfer_price`, `branch_minimum` and a `PriceCheck` that is given a
  branch cost. The organization list is checked against the branch minimum. Both bases are
  tested (markup: 248.00 → 252.96 → 278.26; margin).
- Verification command: `cargo test -p medina-domain pricing`
- Files likely touched: `crates/domain/src/pricing.rs`, `crates/domain/src/settings.rs`
- Test seams: domain unit tests
- Blocked by: 0.1

#### Step 1.2: Schema: branch price lists (Size: S)
- Acceptance criteria: `price_lists.kind` allows `branch` with a `branch_id` (one list per
  branch, created on first use). A price change belongs to exactly one list. "In force at
  branch B" resolves branch row, then organization row, in SQL with an index.
- Verification command: `./scripts/check.sh` (sqlx migrations + repository tests)
- Files likely touched: `migrations/2026120700000x_branch_price_lists.sql`,
  `crates/infrastructure/src/postgres/pricing.rs`
- Test seams: repository tests against Postgres
- Blocked by: 1.1

#### Step 1.3: Price change requests with branch scope (Size: M)
- Acceptance criteria: create a request for the organization list or for one branch. Approval
  checks each line against the right minimum, evidence included (branch cost, transfer %, minimum).
  Four eyes and override are unchanged. The OpenAPI spec is regenerated and its tests pass.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/pricing.rs`, `crates/api/src/routes/prices.rs`,
  `crates/api/src/dto/prices.rs`, `Frontend/src/api/schema.d.ts`
- Test seams: application tests (approve under minimum with and without override, org list vs
  branch); API test for scope validation
- Blocked by: 1.2

#### Step 1.4: Price reads by branch (Size: M)
- Acceptance criteria: `GET` prices by branch for one SKU (detail panel A). `GET` price lists
  by branch with filters `branch_only`, `below_minimum`, `margin_flagged`, paged (screen B).
  Lookup returns the user's branch price and its source (E). Cost fields are null for
  `pricing.quote`.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/pricing.rs`, `crates/api/src/routes/prices.rs`,
  `crates/api/src/routes/products.rs`
- Test seams: application read tests with a sales user and a finance user
- Blocked by: 1.2

#### Step 1.5: Web: price change request with branch scope (screen C) (Size: M)
- Acceptance criteria: a scope choice; per line branch cost, minimum, current price and its
  source, change %, markup and margin now → new; approver override with reason; "you drafted
  this" lock. Settings values are read from the API, never typed in.
- Verification command: `npm run check` and `E2E_BASE_URL=http://localhost:5174 npx playwright test pricing`
- Files likely touched: `PriceChangePage.tsx`, `priceChangeForm.ts`, `pricingMath.ts`,
  `src/mocks/pricing.ts`, `e2e/pricing.spec.ts`
- Test seams: `pricing.test.tsx` component tests; mock-mode e2e
- Blocked by: 1.3

#### Step 1.6: Web: Price lists by branch, product detail panel, mobile lookup (screens B, A, E) (Size: M)
- Acceptance criteria: screen B with branch selector, level, filters, the finance/sales views
  and the empty state; the product detail "Prices by branch" table and transfer row; LookupPage
  shows the user's branch prices with their source.
- Verification command: `npm run check` and mock-mode e2e `products-pricing`
- Files likely touched: `PriceListsPage.tsx`, `ProductPricing.tsx`, `ProductDetailPage.tsx`,
  `LookupPage.tsx`, `pricingReads.ts`, `src/mocks/pricing.ts`
- Test seams: component tests per view; mock-mode e2e
- Blocked by: 1.4

Checkpoint: PR 1 (steps 1.1–1.6) opened, gated, and real-stack walkthrough run.

### Phase 2: Price list import and export (screen B2)
Verified when: exporting Mombasa prices to .xlsx and .csv, editing `new_price` and importing it
back creates a draft request with only the valid changed rows; nothing goes live without approval.

#### Step 2.1: Export (Size: S)
- Acceptance criteria: export the organization list or one branch, chosen levels, .xlsx or
  .csv. Cost columns are present only for cost readers and marked read-only. A blank template
  can be downloaded.
- Verification command: `./scripts/check.sh`
- Files likely touched: `crates/application/src/price_import.rs` (new),
  `crates/api/src/routes/prices.rs`, `Backend/Cargo.toml` (xlsx crate, Q3)
- Test seams: application test that reads its own export back
- Blocked by: Phase 1

#### Step 2.2a: Multi-product price change requests (Size: M)
- Acceptance criteria: a request's lines each carry their SKU; one request may change many
  products on one list and date (up to 5,000 lines). Approval checks and publishes every line
  in one step under the same maker-checker and override rules. One-product requests from the
  product page work as before.
- Verification command: `./scripts/check.sh`
- Files likely touched: new migration (lines gain `sku_id`, backfilled; unique per SKU, level
  and unit; `price_changes.sku_id` null for a multi-product request), `crates/application/src/pricing.rs`,
  `ports/pricing.rs`, `infrastructure/src/postgres/pricing.rs`, `api/src/dto/prices.rs`
- Test seams: `crates/cli/src/branch_pricing_tests.rs` (database), e2e `tests/e2e/tests/prices.rs`
- Blocked by: Phase 1

#### Step 2.2b: Import: upload, match columns, check rows, create draft (Size: M)
- Acceptance criteria: up to 5,000 rows. Columns are matched to `product_code`, `branch_code`,
  `price_level`, `new_price`, `effective_date`. Each row is checked: unknown code, bad number
  (`3,40`), no change, below minimum, flagged. A downloadable error report. Valid rows become
  draft request lines, never live prices. Costs are never imported.
- Verification command: `./scripts/check.sh`
- Files likely touched: `crates/application/src/price_import.rs`,
  `crates/api/src/routes/prices.rs`, `crates/api/src/dto/prices.rs`
- Test seams: application tests on fixture files (one per error kind)
- Blocked by: 2.1, 2.2a

#### Step 2.3: Web: import and export screen (B2) (Size: M)
- Acceptance criteria: four steps (export or template, upload and match, check rows, create
  request); "leave out errors and no-change rows"; a link to the created draft. The request
  page shows a multi-product request's lines grouped by product.
- Verification command: `npm run check` and mock-mode e2e
- Files likely touched: `PriceImportPage.tsx` (new), `lazy.tsx`, routes, `src/mocks/pricing.ts`
- Test seams: component tests; mock-mode e2e
- Blocked by: 2.2

Checkpoint: PR 2.

### Phase 3: Stock transfers with transfer pricing (screen D)
Verified when: MAIN dispatches 40 boxes of Panadol to Mombasa at 252.96. Stock leaves MAIN into
transit at dispatch and arrives at Mombasa on receipt; a short or damaged quantity is recorded
and stays visible until resolved. Company stock value is unchanged by the transfer, and the
Mombasa branch cost becomes its moving average of transfer prices received.

#### Step 3.1: Schema and domain: transfer documents and lifecycle (Size: M)
- Acceptance criteria: `transfers` and `transfer_lines` with the Q1 lifecycle and an optimistic
  version; four eyes on approval (approver ≠ requester), held in the database too. Transfer
  price per line is fixed at dispatch with its evidence (average cost, setting version). A line
  without a cost blocks dispatch.
- Verification command: `./scripts/check.sh`
- Files likely touched: `migrations/2026120700000x_transfers.sql`,
  `crates/domain/src/inventory/transfers.rs` (new)
- Test seams: domain lifecycle tests; migration guard tests
- Blocked by: Phase 1 (1.1 transfer price)

#### Step 3.2: Ledger postings: dispatch and receipt (Size: M)
- Acceptance criteria: new posting kinds. Dispatch, posted at MAIN, moves stock from MAIN
  locations to MAIN's transit location, batch by batch (FEFO suggested, editable). Receipt,
  posted at the branch, takes received quantity into branch stock and damaged quantity into
  the damaged bucket; any short quantity stays in transit. Both go through the existing posting
  service with its guarantees.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration (posting kinds, transit locations seeded per site),
  `crates/domain/src/inventory/mod.rs`, `crates/application/src/inventory.rs`,
  `crates/infrastructure/src/postgres/inventory.rs`, `crates/cli/src/seed.rs`
- Test seams: application tests: dispatch more than available is refused; full, short and
  damaged receipts; balances afterwards
- Blocked by: 3.1

#### Step 3.3: Transfer API and branch cost (Size: M)
- Acceptance criteria: request, submit, approve, reject, dispatch, receive, and resolve a
  discrepancy, under the `transfers.*` permissions at the right site (approve and dispatch at
  the sender, receive at the receiver). Receipt updates the branch's own average cost (new `branch_sku_costs` with history, like `sku_costs`). Idempotency keys on
  every write.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/transfers.rs` (new),
  `crates/api/src/routes/transfers.rs` (new), `crates/api/src/dto/transfers.rs` (new)
- Test seams: API tests per permission; application test for the branch cost after receipt
- Blocked by: 3.2

#### Step 3.4: Web: transfers list and transfer screen (D) (Size: M)
- Acceptance criteria: the list under Products › Transfers; the TR screen with steps, lines,
  totals (value at main cost, internal charge, value at transfer price) for finance and a
  warehouse view without values; the "no cost" block; receipt with short and damaged
  quantities. "transfer 40" on product detail opens a prefilled draft.
- Verification command: `npm run check` and mock-mode e2e `transfers`
- Files likely touched: `src/features/transfers/*` (new), `ProductDetailPage.tsx`, routes,
  `src/mocks/transfers.ts` (new), `e2e/transfers.spec.ts` (new)
- Test seams: component tests; mock-mode e2e
- Blocked by: 3.3

Checkpoint: PR 3 (backend 3.1–3.3) and PR 4 (web 3.4), or one PR if review size allows.

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Scope | All three blocks: branch prices, import/export, transfers | User, 2026-12-06 |
| Organization-list minimum | Must meet the branch minimum (cost × 1.02 × 1.10) | User, 2026-12-06: no inheriting branch sells under its 10% unseen |
| Base of the branch 10% | Transfer price, not organization cost | BD-23 (2026-11-16); the design follows it |
| MAIN's own selling price | Organization list only; no MAIN branch list | Design shows "Change list price" for MAIN; one source for main sales |
| Price levels | Keep level × sale unit (wholesale/retail × box/strip) | Already built; the design's WHOLESALE_BOX etc. are export spellings of it |
| Valuation | Company stock value stays at organization average cost through transfers | BD-20, PRD rule 12 |
| Reservations | None in this plan; dispatch checks stock at dispatch time | No reservation mechanism exists yet; PRD "reserved" step waits for it |
| Transfer lifecycle (Q1) | draft → submitted → approved → dispatched → received; short stays in transit until resolved, damaged goes to the damaged bucket | User, 2026-12-06; matches the PRD and `transfers.approve` (head of MAIN, never the requester) |
| Branch cost (Q2) | Each branch keeps its own moving average of the transfer prices it received; before its first transfer of a SKU, org average × 1.02 | User, 2026-12-06; branch margins reflect what the branch paid |
| Direct supplier receipts at a branch | Enter the branch average at landed cost, without the 2% | Assumption: the 2% is charged only on supply from MAIN |
| Org-list minimum with per-branch costs | Planned: the highest branch minimum across branches inheriting the price. Built (2026-12-09): the organization list keeps the default floor (org average × 1.02 × 1.10); only a branch's own price is checked on the branch's own average | Checking every branch's cost would block valid organization prices for branches that have their own price; the inheritance-aware rule is a follow-up (see Not yet specified) |
| Branch price checks | A branch's own price uses its own moving average where it keeps one, else org average × 1.02 | Q2: branch margins reflect what the branch paid; applied in reads, change views, import check and approval |
| Transfer sender | `from_branch_id` optional, defaults to the main warehouse | A branch requester cannot list the main warehouse through `/branches`; MAIN is the only sender |
| Prices before dispatch | The transfer view quotes today's transfer price and values to cost readers, and flags lines without cost to everyone | Design D shows values and the no-cost block before dispatch; dispatch still fixes the prices |
| Excel library (Q3) | Add `calamine` (read) and `rust_xlsxwriter` (write), latest versions at install time | User, 2026-12-06 |
| Import creates (Q5) | One multi-product draft request per import, a line per product, level and unit, approved in one step | User, 2026-12-06; matches B2 ("Create price change request · N lines"); one approval per sheet instead of one per product |
| Import scope (Q6) | One price list per file: every row's `branch_code` must match the first row's, other rows are errors | User, 2026-12-06; a request still belongs to exactly one list |
| Starting branch (Q4) | `branch-pricing` stacked on `pricing-followups` (PR #13); rebase onto main after #13 merges | User, 2026-12-06 |

## Not yet specified
- Phase 3: tax treatment of the 2% internal charge (BD-20 says to confirm with the accountant).
  No journal entries are written in this plan.
- Phase 3: branch-to-branch transfers (BR-A → BR-B). This plan builds MAIN → branch only; the
  schema does not forbid the other.
- Follow-up: organization-list minimum that checks the highest own cost among branches that
  inherit the organization price (branches without their own price for that level and unit).
- Fog: reservations and partial dispatch (PRD increment 8). Researched when sales orders reserve
  stock.

## Always / Never
- Always: prices change only through an approved request; settings values come from the API;
  exact decimals end to end (no floats); idempotency key per intent; mock data for every new
  endpoint so CI e2e passes in mock mode; a work-log row in `docs/IMPLEMENTATION_STATUS.md`
  per session.
- Never: a live price written by an import; the 2% in company stock value or company margin;
  cost shown to `pricing.quote` users; automatic transfers from planning; customer price
  agreements (separate later work); touching `schema.txt`.

## Progress
| Phase | Status |
| --- | --- |
| 0 Ground work | done (BD-44, BD-45, ADR 0014, designs copied in) |
| 1 Branch prices | done: backend (6e22e56) and web app; gates `./scripts/check.sh`, `npm run check`, mock e2e green. Added during build: `sites` and `product_id` on `GET /price-lists` (finance may not see every branch through the branch listing; rows link to the product) |
| 2 Import/export | done on `price-import`: export (77d8b30), multi-product requests (fbb3165), import check and draft (25df836), web screen B2; gates `./scripts/check.sh`, `npm run check`, mock e2e green. Added during build: a missing column's error names the file's columns so the screen can ask for them; mock mode reads and writes CSV only |
| 3 Transfers | done on `transfers`: 3.1 schema, ledger rules and lifecycle (abcfece); 3.2/3.3 store, use cases and API (d89265b); branch own cost in price checks and pre-dispatch prices (c961dec); web 3.4 (transfers list, TR screen, new transfer from a product or Lookup, mocks, e2e). Gates `./scripts/check.sh` (513 tests), `npm run check`, mock e2e `transfers` green. Added during build: losses are written off as a `transit_release` with the reason (no adjustment into transit); the transit location `{BRANCH}.TRANSIT` is made on first dispatch; an expired batch is received as damaged; `from_branch_id` defaults to MAIN |

## Execution record
- Shipped: branch price lists (phase 1), price list import and export (phase 2, PR #15), stock
  transfers MAIN → branch with transfer pricing and branch own cost (phase 3).
- Deviations: the organization-list minimum keeps the default floor rather than the highest
  inheriting branch's cost (decision log); the transfer view quotes prices before dispatch;
  the sender defaults to MAIN.
- Verification: backend `./scripts/check.sh` all checks passed (513 tests, including
  `tests/e2e/tests/transfers.rs`, 4 tests); web `npm run check` (186 tests) and mock-mode
  Playwright `e2e/transfers.spec.ts` 12/12 on phone, tablet and desktop. In the full mock
  suite, `products.spec.ts` "two stewards take a record from draft to approved" fails on
  desktop with or without these changes (checked on a clean worktree of c961dec).
