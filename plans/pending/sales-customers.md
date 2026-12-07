# Sales module, slice 1: customers, credit, price agreements, My Tasks

Source design: Claude Design canvas (https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), sales pages,
copied to `Frontend/assets/Designs/sales-module/` (README maps the screen IDs), read 2026-12-07.
Brief: `docs/design-briefs/sales-order-to-delivery.md`. Decisions: BD-47 (no discount rules, agreements
and overrides only), BD-48 (balance by upload and manual entry until finance exists, see
`Backend/docs/finance_later.md`), BD-49 (warehouse records delivery), BD-50 (build order), BD-43 (who
sees cost), BD-42 (price approvals), ADR 0007 (maker–checker).

Screens in this slice: S1, S1p, S2a, S2b–c (empty until orders and telesales exist), S2d, S2e, S2f,
S2p, S3, S4a, S4b, S5a, S5b, CR1 and CR2 (reduced: no payment behaviour or suggested limit), X1, X1p.
Not in this slice: T*, O*, W*, D*, DC1, DC2, X2.

## The rules being built

1. A customer has a code (CUS-00001, numbered per organization), name, type (pharmacy, clinic,
   hospital, walk-in), optional KRA PIN (11 characters: letter, 9 digits, letter) and PPB licence,
   home branch, price level (wholesale or retail), payment terms (cash, 7, 14, 30, 60 days), status
   (active, on hold, blocked), contacts with a purpose (orders, accounts, deliveries, owner) and one
   primary per purpose, delivery addresses with a route and delivery days, one default.
2. Saving warns, never refuses, when another customer has the same normalized phone, KRA PIN or a
   near-identical name. The user confirms "it is a different customer" to save.
3. Credit limit: changed only by request (finance), with a reason; a second person approves
   (director, super admin), never the requester. The current limit stays until approval.
4. Balance: finance records a customer's balance and age bands (not due, 1–30, 31–60, 61–90, 90+)
   with an as-of date, by manual entry or by a file upload (preview, then apply, like price import).
   Credit used = latest balance + confirmed orders not yet invoiced (0 until orders exist).
5. Hold: new orders can be saved but not confirmed. Block: no new orders. Both need a reason.
6. Price agreement (AG-0001): one customer, one selling branch, a period (from, to), lines of
   SKU × unit × agreed price. It is a price list of kind `customer` changed only through the existing
   price-change request flow (draft → submitted → approved), so the minimum check, override with
   reason, four eyes and audit are the ones already built. Below the branch minimum needs the
   approver's override.
7. What a customer pays at branch B for SKU × unit: an agreement price in force on that day, else
   B's own list at the customer's level, else the organization list at that level.
8. Cost, minimum and margin on agreements are shown to `pricing.manage` and `pricing.approve` only.
9. My Tasks lists every document the signed-in user may decide and did not create, across modules.

## Phases

### Phase 1: Customer records (S1, S1p, S2a, S2f, S2p, S3)
Verified when: a sales supervisor creates Coast Care Pharmacy with two contacts and two addresses,
gets the duplicate warning on a second one with the same phone, finds it in the list by phone, and
sees the change in History; a telesales agent can read but not edit.
Backend gate: `cd Backend; set -a; . ./.env; ./scripts/check.sh`. Frontend gate: `npm run check`,
e2e in mock mode.

#### Step 1.1: Schema and domain for customers (Size: M)
- Acceptance criteria: tables `customers`, `customer_contacts`, `customer_addresses`,
  `delivery_routes` (per branch, seeded M1/M2… in dev seed), `customer_numbers`; constraints for one
  primary per purpose and one default address; normalized phone and KRA PIN columns indexed for
  duplicate search; trigram index on name. Domain validates KRA PIN, phone and terms.
- Verification command: `./scripts/check.sh`
- Files likely touched: `migrations/20261211000001_customers.sql`, `crates/domain/src/sales/customers.rs`
- Test seams: domain unit tests; repository tests against Postgres
- Blocked by: gate approval

#### Step 1.2: Customer API (Size: M)
- Acceptance criteria: list (search name/code/phone, filters branch, type, route, status, over limit;
  paged), detail, create, update with version (stale edit → 409), duplicate check endpoint, set
  status with reason, history from audit. Permissions per the decision log. OpenAPI regenerated.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/customers.rs`, `crates/application/src/ports/customers.rs`,
  `crates/infrastructure/src/postgres/customers.rs`, `crates/api/src/routes/customers.rs`,
  `crates/api/src/dto/customers.rs`, `docs/access_model.md`
- Test seams: application tests; `tests/e2e` API tests (create, duplicate warning, stale edit, 403)
- Blocked by: 1.1

#### Step 1.3: Customers module screens (Size: M)
- Acceptance criteria: workspace tile opens `/customers`; S1 list with filters in the URL and phone
  layout; S2 header and tabs (Overview, History working; Orders, Calls show "arrives with sales
  orders"); S3 form with field errors and the duplicate banner; mocks seed the design's customers.
- Verification command: `cd Frontend && npm run gen:api && npm run check`; e2e `customers.spec.ts`
- Files likely touched: `Frontend/src/features/customers/*`, `Frontend/src/mocks/customers.ts`,
  `Frontend/src/router.tsx`, `Frontend/src/features/workspace/modules.ts`, `Frontend/e2e/customers.spec.ts`
- Test seams: component tests for the form state; Playwright at desktop and phone
- Blocked by: 1.2

### Phase 1b: Customer import
Verified when: a synthetic file of 50 customers previews with row errors and duplicate candidates;
applying creates the clean rows once (a second apply of the same file creates nothing) and leaves
ambiguous rows for review; importing an opening credit limit raises limit requests, never sets a
limit directly.

#### Step 1b.1: Import backend (Size: M)
- Acceptance criteria: upload CSV/XLSX (calamine), map columns (name, type, phone, KRA PIN, town,
  route, home branch, price level, terms, optional legacy code and credit limit), preview row errors
  and duplicates against existing customers and within the file, apply clean rows in one
  transaction, idempotent per file hash; legacy code kept for re-import matching. Needs
  `customers.manage` plus `imports.stage`; apply by a head of branch or super admin.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/customer_import.rs`, `crates/api/src/routes/customers.rs`,
  `migrations/20261211000004_customer_import.sql`
- Test seams: application tests with synthetic files (bad KRA PIN, duplicate phone, re-import)
- Blocked by: 1.2

#### Step 1b.2: Import screen (Size: S)
- Acceptance criteria: Customers › Import tab: upload, column mapping, preview with errors and
  duplicates, apply, run history; follows the price import screen (B2) pattern.
- Verification command: `npm run check`; e2e `customers-import.spec.ts`
- Files likely touched: `Frontend/src/features/customers/import/*`, `Frontend/src/mocks/customers.ts`
- Test seams: Playwright
- Blocked by: 1b.1, 1.3

The real customer list is confidential like the product list: never committed or used in tests.

### Phase 2: Credit (S2e, S4a, S4b, CR1, CR2 reduced)
Verified when: finance requests 100,000 → 130,000 for Coast Care, the requester cannot approve, the
director approves and the limit changes with history; finance uploads a balance file, previews
errors, applies it, and CR1 shows used/limit and age bands with the as-of date.

#### Step 2.1: Credit limits with approval (Size: M)
- Acceptance criteria: limit change requests (draft-less: submitted → approved / rejected /
  withdrawn), one open request per customer, four eyes, audit; initial limit set the same way.
- Verification command: `./scripts/check.sh`
- Files likely touched: `migrations/20261211000002_customer_credit.sql`, `crates/domain/src/sales/credit.rs`,
  `crates/application/src/credit.rs`, `crates/api/src/routes/customers.rs`
- Test seams: application tests (self-approval refused, second open request refused)
- Blocked by: 1.2

#### Step 2.2: Balances: manual entry and file upload (Size: M)
- Acceptance criteria: `customer_balances` rows (amount per age band, as-of date, source manual or
  upload run, who); latest per customer wins. Upload reads CSV/XLSX (calamine, as price import),
  matches by customer code, previews unknown codes and bad numbers, applies in one transaction,
  idempotent per file hash. Exact decimal strings throughout.
- Verification command: `./scripts/check.sh`
- Files likely touched: `crates/application/src/customer_balances.rs`, `crates/infrastructure/src/postgres/customers.rs`,
  `crates/api/src/routes/customers.rs`
- Test seams: application tests with a synthetic file; API e2e for preview and apply
- Blocked by: 1.2

#### Step 2.3: Credit screens (Size: M)
- Acceptance criteria: S2e tab, S4a dialog, S4b approval page (maker sees the disabled approve),
  credit control list (CR1 without days-to-pay) and profile (CR2 without payment behaviour, suggested
  limit or auto-hold), balance entry dialog and upload page. Finance-only fields hidden for others.
- Verification command: `npm run check`; e2e `customers-credit.spec.ts`
- Files likely touched: `Frontend/src/features/customers/credit/*`, `Frontend/src/mocks/customers.ts`
- Test seams: Playwright (request, refuse self-approval, approve as director; upload preview)
- Blocked by: 2.1, 2.2, 1.3

### Phase 3: Price agreements (S5a, S5b, S2d)
Verified when: finance drafts AG-0003 for Coast Care at Mombasa with a line below the minimum, the
approver must tick override with a reason, and after approval S2d shows 399.00 "Agreement AG-0003"
for Metformin box while other products show the Mombasa or organization price.

#### Step 3.1: Customer price lists and resolution (Size: M)
- Acceptance criteria: `price_lists.kind` allows `customer` with `customer_id`, `branch_id`, `valid_to`
  and number AG-xxxx; price-change requests accept a customer list; the minimum is the selling
  branch's; resolution order agreement → branch → organization in one SQL query with an index.
- Verification command: `./scripts/check.sh`
- Files likely touched: `migrations/20261211000003_customer_price_lists.sql`, `crates/domain/src/pricing.rs`,
  `crates/application/src/pricing.rs`, `crates/infrastructure/src/postgres/pricing.rs`
- Test seams: repository tests (expired agreement falls back; branch list beats organization)
- Blocked by: 1.1

#### Step 3.2: Agreement API and "what this customer pays" (Size: S)
- Acceptance criteria: list agreements (status, branch, ending in 30 days), detail with lines and the
  finance-only fields nulled for others, quote endpoint `GET /customers/{id}/prices?sku=&branch=`.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/api/src/routes/customers.rs`, `crates/api/src/dto/customers.rs`
- Test seams: API e2e (sales role sees no minimum or margin)
- Blocked by: 3.1

#### Step 3.3: Agreement screens (Size: M)
- Acceptance criteria: S5a list, S5b detail with step track and approve/override, new agreement and
  amendment reuse the price-change form; S2d pricing tab with the price lookup.
- Verification command: `npm run check`; e2e `customers-agreements.spec.ts`
- Files likely touched: `Frontend/src/features/customers/agreements/*`, `Frontend/src/features/products/priceChangeForm.ts`
- Test seams: Playwright (override required below minimum; sales view hides cost)
- Blocked by: 3.2, 1.3

### Phase 4: My Tasks (X1, X1p)
Verified when: the director's inbox lists the open credit request, agreement, price change, transfer
and purchase order with age and stake; a document they created shows the disabled approve; Done by
me lists what they decided.

#### Step 4.1: Tasks endpoint (Size: M)
- Acceptance criteria: `GET /my-tasks?view=waiting|done&type=&branch=` unions the approvable
  documents (price changes, agreements, credit limits, transfers, purchase orders, catalogue
  reviews, quality release) filtered by the caller's permissions and scope; one query per source,
  merged and paged in the application.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/tasks.rs`, `crates/api/src/routes/tasks.rs`
- Test seams: application tests per role (director, head of branch, finance)
- Blocked by: 2.1, 3.1

#### Step 4.2: My Tasks screen (Size: S)
- Acceptance criteria: My Tasks tile opens the inbox (desktop and phone); rows link to the existing
  approval pages; filters in the URL.
- Verification command: `npm run check`; e2e `my-tasks.spec.ts`
- Files likely touched: `Frontend/src/features/tasks/*`, `Frontend/src/mocks/tasks.ts`
- Test seams: Playwright
- Blocked by: 4.1

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Discounts | None now; agreements and overrides only | BD-47, user at gate 2026-12-07 |
| Balance source | Upload and manual entry; finance module later | BD-48, user at gate |
| Proof of delivery | Warehouse records it, no driver role | BD-49, user at gate (slice 3) |
| First slice | Customers, credit, agreements, My Tasks | BD-50, user at gate |
| Agreements as data | Price list of kind `customer` through price-change requests | Reuses minimum check, override, four eyes and audit; the prices schema already planned customer lists |
| Agreement scope | One customer × one selling branch × period | Design S5b; the minimum depends on the selling branch |
| Who edits customers | `customers.manage` also granted to telesales agent and sales clerk (with supervisor, head of branch, super admin) | User at gate 2: customers arrive by phone and at the counter; duplicate warning guards |
| Customer visibility | `customers.read` at any branch reads every customer; edit needs `customers.manage` at the home branch | User at gate 2: telesales at HQ serve branch customers |
| Credit roles | New `customers.credit.manage` (finance: request limit, record balance, upload), `customers.credit.approve` (director, super admin; never the requester), `customers.hold` (finance, head of branch, sales supervisor: hold and release), `customers.block` (director: block and unblock) | User at gate 2 |
| Customer import | In this slice: CSV/XLSX import with preview and duplicate review (Phase 1b) | User at gate 2 |

## Not yet specified
- Phase 2: the balance file's exact column names (proposed: customer_code, balance, not_due,
  days_1_30, days_31_60, days_61_90, days_90_plus, as_of); confirm with a sample from finance.
- Slice 2 (orders and telesales): reservation hold, backorder policy, credit exception approver.
- Slice 3 (warehouse, dispatch): fog, researched at its pickup.

## Always / Never
- Always: exact decimal strings for money; one Idempotency-Key per intent; maker–checker on every
  approval; cost fields null for non-finance; filters in the URL; desktop and phone where designed.
- Never in this slice: discount tiers, volume breaks, schemes (BD-47); invoices, payments, statements,
  days-to-pay, suggested limit, auto-hold on ageing (finance_later.md); sales orders, calls,
  callbacks.

## Progress
| Phase | Status |
| --- | --- |
| 0 Ground work (designs, BD-47–50, finance_later) | done (cf48a94) |
| 1 Customer records | done 2026-12-07 (backend 1.1, 1.2; web screens 1.3: list, detail, form, hold/block; credit, orders, calls and pricing tabs are placeholders) |
| 1b Customer import | done 2026-12-07 (backend 1b.1, screen 1b.2). Choices: columns matched by name and common spellings, no manual mapping (the run shows what each column was read as); rows whose legacy code is already a customer are reported, never updated; an opening credit limit is kept as a note on the row until credit control (phase 2) can raise limit requests; apply has no four-eyes, like typing customers in; checking needs `imports.stage` plus `customers.manage` somewhere (in practice heads of branch and super admin), applying needs `imports.approve`; mock mode reads CSV only |
| 2 Credit | backend done 2026-12-07 (2.1 limits with approval, 2.2 balances by hand and upload, credit summary, credit control, limit requests from an import; BD-51). Choices: limit approval does not bump the customer's version; age bands only for credit staff; a blank date in a balance file is the day of the check. Screens done 2026-12-07 (2.3: list used/limit column and over-limit filter, header credit summary, Credit tab with limit request and balance dialogs, Credit control with limit requests and balance uploads, approval page, raise limit requests from an import run). Choices: design CR2 is the customer's Credit tab for credit staff, not a separate page; no average days to pay, tiers, payment behaviour, suggested limits or auto-hold rules until the finance module; mock mode reads balance files as CSV only |
| 3 Price agreements | backend done 2026-12-07 (3.1 customer lists and resolution, 3.2 agreement API and customer prices; BD-52). Choices: `selling_branch_id` (not `branch_id`) so an agreement is never a branch list; any site may sell under one, the main warehouse on the organization rule; agreement prices ignore the customer level (recorded per line); only a live agreement blocks a period; one open request per agreement; agreement request lines not edited (withdraw and propose again). Screens done 2026-12-07 (3.3: `/customers/agreements` list with search, status, site and ending-in-30-days filters in the URL; `/customers/agreements/$id` detail with step track, agreed vs branch list price, finance-only minimum, margin and check, the open request's proposed prices and the price change approval (override and reason, four eyes); `/customers/agreements/new?customer=` and `/customers/agreements/$id/amend`; the customer's Pricing tab with its agreements and the what-this-customer-pays lookup; products price change pages name the agreement). Choices: the decision panel is the products one reused; the amendment form adds prices row by row ("Change" on a current price prefills it); mock mode lists agreement requests under Price changes only when filtered by agreement |
| 4 My Tasks | done 2026-12-07 (backend 4.1 `GET /my-tasks`, waiting and done, seven sources; screen 4.2 `/tasks` with Waiting for me / Done by me, type and branch filters in the URL, table from tablet up and cards on a phone, disabled approve on the caller's own documents, count badge on the tile). Choices: import runs not a source (catalogue drafts cover them); returned POs and packaging rejections not in Done; below-minimum counted for requests of 50 lines or fewer; branch filter narrows only; quality decisions one row per line and outcome; the screen loads up to 200 tasks and says so past that; rows open the existing approval pages (quality release opens the quarantine queue) |
