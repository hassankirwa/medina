# Finance module: double-entry sub-ledger for receivables and payables

Source design: Claude Design canvas (https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), finance pages, version
1796714397-ff22, copied to `Frontend/assets/Designs/finance-module/` (README maps the screen IDs).
Briefs: `docs/design-briefs/finance.md`, `docs/design-briefs/finance-ledger-addendum.md`.
Decisions: BD-33 (sub-ledger until go-live; the general ledger stays in the accounting package), BD-53 (no stock
or cost-of-sales entries; A2 totals them from stock records), BD-54 (numbers with the year, gapless, given on
posting), BD-07 (moving weighted-average landed cost), BD-40 (super admin), ADR 0007 (maker–checker),
ADR 0012 (stock ledger pattern reused), ADR 0013 (purchasing and receiving).
Branch: `finance-designs` (worktree `.claude/worktrees/finance-designs`), stacked on `sales-customers`.

## The rules being built

1. **Entries.** Every finance document posts one journal entry: a header (organization, branch, journal, date,
   source document) and lines (account, customer or supplier, description, tax code, debit or credit,
   `numeric(14,2)`). Debits equal credits and are above zero, checked in the posting function.
2. **Draft → (awaiting approval →) posted.** Drafts are editable, unnumbered and ignored by balances.
   Credit notes, write-offs, payment runs and manual adjustments need a second person to approve
   (never the maker, BD-40 applies to super admins too).
3. **Posted is final.** A trigger refuses any change to a posted entry or its lines except the
   balance-due column, which only the matching function moves. A fix is a reversal: a mirror entry,
   linked both ways, at most once per entry.
4. **Numbers** (BD-54): per organization, document type and year, from a row-locked counter in the
   posting transaction: INV-2026-00231, CN-, RCP-, BILL-, PR-, WO-, JE-.
5. **Matching.** A receivable or payable line keeps its balance due. Matching links a debit line and a
   credit line with the same account and partner for an amount, lowering both. An invoice is Not paid,
   Part paid or Paid from its balance due. Unmatching keeps the match as history (undone at, by whom).
6. **Periods.** Calendar months, Open → Closing → Closed. Nothing posts with a date in a closed month;
   re-opening needs the director and a reason.
7. **Accounts and taxes are settings.** Medina's short list of accounts (A3), mapped to the package's
   codes, and tax codes with rates and effective dates (A4) are governed settings (draft → approval →
   effective date). No rate is in code (BD-05).
8. **Stock is not posted** (BD-53). A2 totals inventory movement and cost of goods sold from the stock
   ledger and receipt costs.
9. **Who does what** (see question 5): finance officer records and posts, director approves, the head
   of branch and sales clerk take counter payments at their branch, telesales and supervisors see
   balances and record promises to pay, the auditor reads everything.

## Phases

Order: the ledger core first (highest risk: concurrency, immutability, matching), then payables (needs only
purchasing, which exists), then receipts against opening invoices (no sales orders needed), then matching,
and invoicing last, because it waits for sales dispatch and proof of delivery.

### Phase 0: Separate environment for this worktree
Verified when: `./scripts/check.sh` passes in the worktree against its own Postgres, and the main checkout's
`medina_dev` has none of the finance migrations.

#### Step 0.1: Own Postgres for the finance worktree (Size: XS)
- Acceptance criteria: a second Postgres on port 5434 (see question 3); the worktree's `Backend/.env`
  points at it; the main checkout is untouched.
- Verification command: `cd Backend; set -a; . ./.env; ./scripts/check.sh`
- Files likely touched: worktree `Backend/.env` only (untracked)
- Test seams: the existing gate
- Blocked by: none

### Phase 1: Ledger core (backend)
Verified when: entries post balanced with gapless numbers under concurrency, posted entries cannot change,
reversal and matching keep balances right, closed months refuse postings.
Files to touch: `Backend/migrations/2026121?_finance_*.sql`, `crates/domain/src/finance/`,
`crates/application/src/{finance.rs,ports/finance.rs}`, `crates/infrastructure/src/postgres/finance.rs`,
`crates/cli/src/finance_tests.rs`, `Backend/docs/{data_dictionary.md,adr/0017-finance-sub-ledger.md}`.

#### Step 1.1: Accounts, journals, periods, number counters (Size: M)
- Acceptance criteria: tables `finance_accounts` (code, name, kind, reconcilable), `finance_journals`
  (kind sale / purchase / bank / cash / mpesa / adjustment, branch for cash), `finance_periods`,
  `finance_document_numbers` (organization, document type, year, last number); default accounts and
  journals seeded per organization.
- Verification command: `./scripts/check.sh`
- Files likely touched: one migration, `crates/cli/src/seed.rs`
- Test seams: migration tests in `crates/cli/src/finance_tests.rs`
- Blocked by: 0.1

#### Step 1.2: Entries, lines, posting and the lock (Size: M)
- Acceptance criteria: `post_entry` refuses unbalanced, zero or closed-period entries and assigns the
  next number in the same transaction; 8 concurrent posts get 8 consecutive numbers; a trigger refuses
  updates or deletes of posted entries and lines (balance due excepted, through the matching function).
- Verification command: `./scripts/check.sh`
- Files likely touched: migration, domain `finance/entry.rs`, Postgres store
- Test seams: application service against Postgres (`finance_tests.rs`)
- Blocked by: 1.1

#### Step 1.3: Reversal and matching (Size: M)
- Acceptance criteria: `reverse_entry(id, reason)` posts the mirror once and links both; `match_lines`
  requires same account and partner, a debit and a credit, amount ≤ both balances due; `unmatch`
  restores both balances and keeps history; invoice payment status follows balance due.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration (`finance_matches`), domain, store
- Test seams: application service against Postgres
- Blocked by: 1.2

#### Step 1.4: Permissions, roles and audit (Size: S)
- Acceptance criteria: finance permissions granted per question 5 (super admin gets all through the
  existing trigger); every post, reversal, match and approval is audited; `access_model.py` regenerated.
- Verification command: `./scripts/check.sh; ./scripts/access_model.py`
- Files likely touched: migration, `scripts/access_model.py`, `docs/access_model.md`
- Test seams: e2e permission tests (`tests/e2e/tests/finance_access.rs`)
- Blocked by: 1.1

### Phase 2: Journals screens and finance shell (J1, J2, F0 skeleton)
Verified when: a finance officer opens Finance → Journals, filters entries and opens one; the auditor sees
the same read-only; others get no Finance tab.

#### Step 2.1: Entries API (Size: S)
- Acceptance criteria: list (journal, status, period, branch, account filters) and detail with lines,
  matches and reversal links; OpenAPI regenerated.
- Verification command: `./scripts/check.sh; ./scripts/openapi.sh` then Frontend `npm run gen:api`
- Files likely touched: `crates/api/src/{routes,dto}/finance.rs`, `tests/e2e/tests/finance_entries.rs`
- Test seams: e2e API tests
- Blocked by: 1.3, 1.4

#### Step 2.2: Finance tab, J1, J2, F0 tiles that exist so far (Size: M)
- Acceptance criteria: routes `/finance`, `/finance/journals`, `/finance/journals/$id`; loading, empty,
  error states; mock data.
- Verification command: Frontend `npm run check`; Playwright `e2e/finance-journals.spec.ts` on the mock server
- Files likely touched: `Frontend/src/features/finance/`, `Frontend/src/mocks/finance.ts`, routes
- Test seams: Playwright on mock mode, component tests
- Blocked by: 2.1

### Phase 3: Settings (A3 accounts mapping, A4 tax codes)
Verified when: a finance officer proposes a mapping or tax rate change, the director approves it, and it
takes effect on its date; postings use the tax code's rate on the document date.

#### Step 3.1: Governed keys `finance_accounts` and `finance_tax` (Size: M)
- Acceptance criteria: the setting key check widened; tax codes (standard, zero-rated, exempt,
  withholding VAT) with rates and effective dates; account mapping to the package's codes.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration, `application/src/settings*.rs`, API, e2e tests
- Test seams: e2e API tests
- Blocked by: 1.4

#### Step 3.2: A3 and A4 screens (Size: S)
- Acceptance criteria: both screens with the governed approval flow already used by pricing settings;
  "sample, to be confirmed by the accountant" banners while BD-05 is open; M-Pesa "Connect" disabled.
- Verification command: Frontend `npm run check`; Playwright spec
- Files likely touched: `Frontend/src/features/finance/settings/`
- Test seams: Playwright on mock mode
- Blocked by: 3.1

### Phase 4: Payables (P1, P2, P3, P3p, P4)
Verified when: a bill is entered from a posted goods receipt, matched three ways, an exception decided,
posted; a payment run is proposed, approved by the director, paid; supplier ageing shows the rest.

#### Step 4.1: Supplier bill with 3-way match, backend (Size: M)
- Acceptance criteria: a bill names one supplier and one or more posted receipts of that supplier;
  lines prefilled from the receipts; ordered vs received vs billed on quantity and unit price; each
  difference needs a decision (accept with approval, pay received only, hold, dispute); posting creates
  the Purchases entry (question 4 for price differences); due date from supplier terms.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration (`supplier_bills`, lines, exceptions), application, store, API, e2e tests
- Test seams: e2e API tests
- Blocked by: 1.3, 3.1

#### Step 4.2: P1 and P2 screens (Size: M)
- Acceptance criteria: list with supplier, status, due this week and exceptions filters; enter-and-match
  screen with the Accounting panel.
- Verification command: Frontend `npm run check`; Playwright spec
- Files likely touched: `Frontend/src/features/finance/payables/`
- Test seams: Playwright on mock mode
- Blocked by: 4.1

#### Step 4.3: Payment runs, backend (Size: M)
- Acceptance criteria: propose bills due up to a date grouped by supplier with a bank account; director
  approves (never the proposer); "mark paid" posts one payment entry per supplier matched to its bills;
  remittance advice PDF.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration, application, store, API, PDF rendering, e2e tests
- Test seams: e2e API tests
- Blocked by: 4.1

#### Step 4.4: P3, P3p, P4 screens and My Tasks types (Size: M)
- Acceptance criteria: payment run and phone approval; supplier ageing and statement check; My Tasks
  shows bill exceptions and payment runs.
- Verification command: Frontend `npm run check`; Playwright spec
- Files likely touched: `Frontend/src/features/finance/payables/`, `application/src/tasks.rs`
- Test seams: Playwright on mock mode, e2e API for tasks
- Blocked by: 4.3

### Phase 5: Customer receipts against opening invoices (F5, F5s, F5c, F6, F9, F9a, F10)
Verified when: opening invoices imported from the old system show on a customer's Account tab and in ageing;
a payment (M-Pesa, bank, cash, cheque, withholding certificate) is recorded, allocated oldest first, leftover
on account; reversing a bounced cheque re-opens the invoices; the statement shows a running balance.

#### Step 5.1: Opening invoices import (Size: M)
- Acceptance criteria: file upload (preview, errors, apply) of open invoices per customer (number, date,
  due date, amount still owed) posted against the opening-balances account; approval by a second person;
  a file is never applied twice.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration, application import, API, e2e tests
- Test seams: e2e API tests
- Blocked by: 1.3, question 1

#### Step 5.2: Payments and allocation, backend (Size: M)
- Acceptance criteria: record payment with method and reference; duplicate reference warning; allocation
  as matches; withholding certificate as its own line against "VAT withheld"; reverse with reason;
  re-allocate.
- Verification command: `./scripts/check.sh`
- Files likely touched: migration (`customer_payments`), application, store, API, e2e tests
- Test seams: e2e API tests
- Blocked by: 1.3, 1.4

#### Step 5.3: F5, F5s, F5c (desktop, phone, 80 mm receipt), F6 screens (Size: M)
- Acceptance criteria: as designed; the counter screen shows no accounting detail.
- Verification command: Frontend `npm run check`; Playwright spec
- Files likely touched: `Frontend/src/features/finance/payments/`
- Test seams: Playwright on mock mode
- Blocked by: 5.2

#### Step 5.4: Statements, Account tab, live ageing; credit switches to the ledger (Size: M)
- Acceptance criteria: F9, F9p, F9a and F10 from posted entries; customer credit used = ledger balance +
  confirmed orders not invoiced; the BD-48 balance upload is retired for customers with ledger history.
- Verification command: `./scripts/check.sh`; Frontend `npm run check`; Playwright spec
- Files likely touched: `application/src/credit.rs`, finance statements, `Frontend/src/features/customers/`
- Test seams: e2e API tests, Playwright
- Blocked by: 5.2, 5.1

### Phase 6: M-Pesa and bank matching (F7, F8)
Verified when: an M-Pesa file imports, lines auto-match by account reference or phone, unmatched lines are
matched by hand into F5; a bank CSV does the same; cheques move received → banked → cleared or bounced.
Steps 6.1 backend (M), 6.2 screens (M). Blocked by 5.2. File formats: see "Not yet specified".

### Phase 7: Invoicing from deliveries, credit notes (F1, F2, F2p, F3, F3d, F3b, F3p, F4)

Status: planned 2026-12-10; gate answered 2026-12-10 (Q1–Q4 below); defaults per the product owner's
instruction "use best practice for now, allow me to change the settings when I go live" (2026-12-10).
Builds on `finance-integration` (ADR 0017 finance sub-ledger, ADR 0016 fulfilment). Migrations `20261221*`.

#### Rules
1. Source: an invoice line is one `sales_deliveries` row: delivered quantity × frozen `sales_order_lines.unit_price` (VAT-exclusive, BD-04).
2. Never invoiced twice: unique `sales_invoice_lines.delivery_id` over non-cancelled invoices; drafts made with an Idempotency-Key.
3. Timing (setting `invoice_timing`): `per_delivery` (default) | `per_order_complete`.
4. Dates: invoice date = `delivered_on` (tax point); due date from `customers.payment_terms` (cash = invoice date).
5. Tax: product override else organization default class (seed: standard); rate via `effective_tax` / `TaxCode::rate_on(date)` (`TAX_SETTINGS_NOT_APPROVED` if missing); code and rate frozen per line; rounding 2 dp half-up per line (setting `per_line | per_invoice`).
6. Posting on issue: `post_in` SALES journal: Dr 1100 Receivables (customer, gross, due date); Cr 4000/4010/4020 Sales by tax kind (net); Cr VAT output (tax code's account). Accounts from `effective_accounts`. Number INV-YYYY-NNNNN at posting (BD-54).
7. eTIMS off by default (`etims_enabled=false`); nullable `etims_invoice_no`, `etims_cu_serial`, `etims_qr`, `etims_signed_at`.
8. Credit notes CN-YYYY-NNNNN against one posted invoice; reasons price_correction | damage | short_delivery (returns later); quantity ≤ invoiced − credited; original line's code and rate; Dr 4090 Sales credits (new, mapped in A3) + VAT output, Cr Receivables; applied with `match_in` or left on account.
9. Credit used = ledger balance + not-yet-invoiced open orders (undelivered + delivered without live invoice line), valued with VAT (Q3). Replaces G11 and the `credit::open_orders()` stub.
10. Plain customers (BD-58 part 3, provisional default): plain layout, sent separately to the accounts contact, never packed with goods; seller registered name, KRA PIN (and eTIMS block when on) always in small print, not switchable.

#### Gate answers (product owner 2026-12-10)
- Q1 Issuing: drafts generated automatically; a finance officer reviews and issues in bulk from F1; no second approver.
- Q2 Credit notes: finance officer raises any; sales supervisor may raise damage / short delivery; director (`finance.approve`) approves every one, never the maker; amount limit possible later as a setting.
- Q3 Credit exposure: not-yet-invoiced valued with VAT.
- Q4 Customers with only an uploaded balance: first invoice held until their opening invoices are imported.

#### Steps
- 7.1 Invoice tables, settings (`finance_invoicing`: default_tax_code, rounding, invoice_timing, etims_enabled; key check keeps every key), `product_tax_codes` overrides with bulk proposal (M). Files: `migrations/20261221000001_sales_invoices.sql`, `domain/src/finance/{settings,invoice}.rs`, `application/src/finance_settings.rs`, `cli/src/seed.rs`. Blocked by: integration green.
- 7.2 Draft generation and issue, idempotent, concurrency-safe; cancel draft frees deliveries; posted fixed only via credit note or `reverse_in`; Q4 hold (M). Files: `application/src/{invoicing,ports/invoicing}.rs`, `postgres/invoicing.rs`. Blocked by: 7.1.
- 7.3 Credit switches to invoiced quantities (S): redefine `customer_open_orders_except`, remove `credit::open_orders()`. Blocked by: 7.2.
- 7.4 Invoices API, PDF (`invoice_pdf.rs`, shared `pdf_layout.rs` from `remittance_pdf.rs`), branded and plain, email/WhatsApp links to the accounts contact (M). Blocked by: 7.2.
- 7.5 Credit notes backend, four eyes in DB, over-credit refused, apply or on account (M). Blocked by: 7.2.
- 7.6 Month end (`deliveries_invoiced` blocking, credit notes not posted), My Tasks (`CreditNote`, `DeliveriesToInvoice`) (S). Blocked by: 7.2, 7.5.
- 7.7 Screens F1, F2, F2p, F3d, F3, F3b, F3p print page (M). Blocked by: 7.4.
- 7.8 Screens F4 credit notes, A4 invoicing settings and bulk product tax override (S). Blocked by: 7.5, 7.6.

Verification: backend `cd Backend; set -a; . ./.env; ./scripts/check.sh` (+ `./scripts/openapi.sh` from 7.4); frontend `npm run gen:api && npm run check`; Playwright `finance-invoices.spec.ts`, `finance-credit-notes.spec.ts`, `--workers=1`.

#### Assumptions
Whole quantities and 2 dp prices (only VAT rounds); seed adds 4090; credit notes move no stock; refunds later; no discount lines; walk-in hand-over invoiced on hand-over; F2p read-only.

### Phase 8: Credit control live (F10b auto-hold, F11 collections, F12 write-off)

Status: planned 2026-12-10; gate answered 2026-12-10 (Q1–Q4). Defaults per the product owner's instruction
"use best practice for now, allow me to change the settings when I go live": every threshold is a governed
setting. Builds on phase 7 (PR #23). Migrations `20261222*`.

#### Rules
1. One writer (BD-56): finance never writes `customers`; holds and releases go through a new Customers
   command `apply_credit_rule_status` (service actor `service:credit-rules`, reason with the rule and facts,
   version raised so stale forms get 409, history in `customer_status_changes`).
2. `customers.status_source` person | credit_rule: the rules only hold Active customers and only release
   holds they made; never touch Blocked customers or a person's hold.
3. Governed setting `finance_credit_control`, rule modes off | warn | hold. Sample defaults (Q4): invoice
   overdue > 60 days ignoring < KES 1,000 → hold; used > 110% of limit → hold; cheque bounced in 90 days →
   hold; broken promise to pay → warn. Exempt customers with reason; release when clear; run 06:00 Nairobi;
   `release_grace_days` 7 (Q1: after a person releases an auto-hold, only a new fact re-holds within the
   grace). Suggested limit: 12 months, cover 1.2, round up to 10,000, one step lower when average days to
   pay > terms + 15; none for cash customers; "not enough history" under 3 months.
4. Warn: My Tasks notice and flag, no status change. Hold: through the command with a reason like
   "Auto-hold: INV-2026-00141 66 days overdue (rule > 60)".
5. Write-off: finance (finance.manage) requests on open invoices of one customer with reason and evidence
   (Q3; collections staff suggest via a note); director approves, never the maker (DB check); posts
   WO-YYYY-NNNNN in ADJ: Dr 6100 Bad debts / Cr 1100 Receivables, matched to each invoice; amount ≤ due;
   undone only by reversal. VAT: gross to bad debts (Q2); relief later by J3; setting `write_off_vat`
   gross | claim_relief for later.
6. Promises to pay belong to Finance (amount, due ≤ 30 days, one open per customer, kept / partly kept /
   broken from receivables credits); calls belong to Telesales (`sales_calls.purpose` sales | collections).

#### Steps (risk first)
- 8.1 System status path and hold history (S). Blocked by: none.
- 8.2 Rules setting and pure evaluation incl. suggested limit (M). Blocked by: none.
- 8.3 Durable rules job (daily 06:00, self-rescheduling with dedupe; single-customer runs after payments,
  credit notes, write-offs; idempotent; rule states for F10b) (M). Blocked by: 8.1, 8.2.
- 8.4 Write-off backend (M). Blocked by: 8.2.
- 8.5 Collections backend: worklist, collection calls, promises, notes (M). Blocked by: 8.3.
- 8.6 Credit profile API (payment behaviour, suggestion, rule states, hold history), My Tasks
  (credit hold, broken promise, write-off), month end (write-offs decided blocking) (S). Blocked by: 8.3–8.5.
- 8.7 Screens F10b and credit control settings (M). Blocked by: 8.6.
- 8.8 Screens F11, F11p (M). Blocked by: 8.5, 8.6.
- 8.9 Screens F12 write-off (S). Blocked by: 8.4.
Verification: `cd Backend; set -a; . ./.env; ./scripts/check.sh` (+ `./scripts/openapi.sh`,
`./scripts/access_model.py` when needed); `npm run gen:api && npm run check`; Playwright `--workers=1`.

#### Gate answers (product owner 2026-12-10)
- Q1 Re-hold after a person releases: 7-day grace (setting); only a new fact re-holds within it.
- Q2 Write-off VAT: full amount to bad debts; relief claimed later by adjustment.
- Q3 Write-off requests: finance only; director approves.
- Q4 Default modes: overdue, over-limit, bounced cheque hold; broken promise warns.

#### Not yet specified
- Real thresholds (settings ship as samples); VAT bad-debt relief rules (BD-05); recovery of a written-off
  debt (for now reverse then allocate); statement run F9r; dunning letters by email.

#### Always / Never
- Always: reasons on every status change; service-actor audit; four eyes on write-offs; Idempotency-Key;
  Decimal money; BD-51 visibility.
- Never: finance SQL touching `customers`; auto-releasing a person's hold or a block; editing a posted
  write-off; hard-coded thresholds.

### Phase 9: Close and export (A1, A2, J3, STf, X1f remaining)
Month-end checklist, director close and re-open with reason, summary journals CSV/Excel with history,
manual adjustment with approval.

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Accounting boundary | Sub-ledger until go-live, full GL later | BD-33, user 2026-12-07 |
| Stock entries | None; A2 totals from stock records | BD-53 |
| Numbering | Per org, type and year, gapless, on posting | BD-54 |
| Money | Never floats. Postgres plain `numeric` with a whole-cents check (`scale(x) <= 2`, below 1e12) for every ledger amount: a `numeric(14,2)` column silently rounds 0.005 to 0.01 before any check runs, so the ledger refuses sub-cent amounts instead (found by the schema tests, 2026-12-08); unit prices and costs stay `numeric(20,6)`; Rust `rust_decimal::Decimal` inside domain types; JSON strings; web app sums with the BigInt helpers in `features/products/priceMath.ts` (moved to a shared `lib/decimal.ts`), never `Number` | Every document, M-Pesa and bank line is in whole cents, so the ledger is too: a 4-decimal ledger can balance in the database yet differ by a cent on the printed invoice or the export. Extra precision lives on unit prices and costs, and rounding to cents happens at one defined point (the line amount; BD-05 decides line vs invoice VAT rounding). Same as credit limits and price columns today |
| Concurrency | Row-locked counters, not SERIALIZABLE | Same as stock postings and PO numbers; no retry loops |
| Immutability | Trigger on posted rows; reversal only | Same as the stock ledger (ADR 0012) |
| Unmatch | History kept, not deleted | Audit |
| Opening balances | Each old open invoice imported (BD-59) | User 2026-12-08: ageing and statements right from day one |
| Working beside sales | Phases 0–6 and 9 now in this worktree; 7–8 wait for sales dispatch and calls | User 2026-12-08 |
| Test isolation | Second Postgres on port 5434 for this worktree | User 2026-12-08: shared `medina_dev` and parallel sqlx tests collide |
| Bill vs receipt price | Bill prefilled from posted receipts; a price difference posts to a purchase price variance account; stock cost is not recalculated | User 2026-12-08 (accountant may confirm) |
| Permissions | As in the brief's role table; super admin all | User 2026-12-08 |
| Sending statements | PDF download plus WhatsApp link; email later | User 2026-12-08 |
| Assumed, not objected | KES 2 decimals, calendar-month periods, unmatch kept as history, bills without differences post without approval, PR- prefix for payment runs | Listed at the gate 2026-12-08 |
| Where drafts live | The ledger holds posted entries only; drafts and approvals live on the documents (bills, credit notes, adjustments); J1's Draft and Awaiting approval rows come from those documents | Same shape as the stock ledger; a posted row never changes, so no update path to guard |
| Balance due | A projection table `finance_open_items`, written only by ledger triggers | Lines stay fully immutable |
| Order of phases | Ledger core, payables, receipts, matching; invoicing waits for dispatch | Payables and opening-invoice receipts need nothing from sales |
| Credit note vs invoice reversal (phase 7 review, 2026-12-10) | Reversal refused while a note is pending or posted (`INVOICE_HAS_CREDIT_NOTES`); reversing a posted note's entry marks it `reversed` and frees it | A reversed invoice frees its deliveries for a new invoice, so a live note would credit twice |
| Credit note VAT (phase 7 review) | Crediting what is left of a line takes the line's remaining VAT as invoiced; partial credits capped by the remainder; DB caps VAT and gross too | Per-invoice rounding put a cent on one line; a full credit left 0.01 due, three one-unit notes credited a cent too much |
| Deliveries covered by a recorded balance (phase 7 review) | On or before the latest recorded balance's `as_of`: billed by the old system for every customer; never drafted or counted | G11; ledger customers were drafted and counted twice |
| per_order_complete in month end (phase 7 review) | Deliveries of incomplete orders are information, not blocking; left out of My Tasks | They can't be invoiced until the order completes |
| Seller details (phase 7 review) | Issue needs registered name and KRA PIN (`SELLER_DETAILS_MISSING`); no "not set" fallback | Every invoice must name the seller (BD-58 part 3) |
| Logo body limit (phase 7 review) | Documents proposal routes take the 500 KB logo base64 + 64 KB; history omits logos | The 256 KB default refused any logo over ~190 KB |
| Bulk issue over 100 (phase 7 review) | Ready to invoice issues a larger selection in runs of 100 (keys `key-0`, `key-1`, …) and merges the results | The API takes 100 per request |
| Credit note raise replay (phase 7 review) | The Idempotency-Key replays before invoice checks | A retry after the invoice changed must answer the note it made |
| Closed-month re-draft after reversal (phase 7 review) | Known limitation, not fixed: a freed delivery re-drafts with its own date; issuing in a closed month is refused (`PERIOD_CLOSED`); correct by re-opening the month or by a credit note | No simple consistent fix: the tax point is the delivery date |
| Bounced vs mistaken payment reversal (phase 8 review, 2026-12-10) | A reversal says why: `bounced` (cheques only) or `entered_in_error`; required for a cheque, anything else is entered in error; the bounced-cheque rule reads `bounced` only; reversals before the column: cheques backfilled as bounced | Best-practice default (user 2026-12-10: defaults now, changeable at go-live). A clerk correcting a mistake must not hold the customer for 90 days; the bounce flag is a fact about the cheque, not a threshold, so it is not a governed setting |
| Grace keys after repeated holds (phase 8 review) | While the rules hold, `hold_keys` keeps held, waived and already-known keys | A second release must cover the first hold's facts (Q1) |
| Rules vs a person's change mid-run (phase 8 review) | The rules apply a status only if the latest status change is the one read with the facts | A release during a long daily run wins; the next run looks again |
| Daily run chain (phase 8 review) | The next day's run is queued before the day runs, at the sample's time if the setting cannot be read | A dead-lettered day must not stop the days after it |
| Suggested limit window (phase 8 review) | Payment behaviour looks at `suggested_limit.months` (12 before a value is approved); history counts up to those months | No hard-coded 12 (Never: hard-coded thresholds); `min_months` above 12 can be met |
| Write-off entry reversal (phase 8 review) | The journal's reversal refuses a write-off's entry (`USE_WRITE_OFF_REVERSE`); the entry page links to the write-off instead | Only the write-off's reversal undoes the matches, queues the rules and records why |
| Promise paid window (phase 8 review) | Payments recorded after the promise was made, dated by its date; a promise replaced after its date passed short is stamped broken by the replacement | Money already paid does not keep a new promise; no break goes unrecorded |

## Not yet specified
- Phase 3, 7: VAT rates per tax class, withholding VAT, eTIMS required or not, VAT rounded per line or per
  invoice (BD-05, accountant). eTIMS connection itself is fog until BD-05 is answered.
- Phase 5: the old system's open-invoice export columns (BD-30 historical extract).
- Phase 6: M-Pesa statement file format (paybill statement CSV or Excel columns) and each bank's CSV layout:
  fog, needs real sample files at pickup.
- Phase 5, 9: sending statements and remittances by email or WhatsApp: no email or messaging service is
  chosen (question 6).
- Phase 7: credit notes from returns wait for the returns design (second canvas).
- Phase 8: auto-hold rule thresholds (days overdue, amount) need the director's numbers.

## Always / Never
- Always: money as `Decimal`/`numeric`/strings, never floats or JS `number`; balanced entries, reversal-only fixes, maker–checker on approvals, audit, idempotency keys on
  creates and actions, branch scoping, loading/empty/error states, sample-rate banners while BD-05 is open.
- Never (this plan): chart-of-accounts editor, trial balance, P&L, balance sheet, payroll, fixed assets,
  budgets, multi-currency, live M-Pesa API, stock or cost-of-sales entries, hard-coded tax rates.

## Progress
| Phase | Status |
| --- | --- |
| Groundwork (designs, BD-33, BD-53, BD-54) | done (edf58ab) |
| Plan | approved 2026-12-08 |
| 0 Separate environment | done 2026-12-08 (Postgres `medina-finance-postgres` on 5434; gate 572 passed) |
| 1 Ledger core | Done 2026-12-08. 1.1 + 1.2: migration `finance_ledger` (posted-only entries, drafts live on documents; balance due in `finance_open_items`). 1.3: migration `finance_matching`, domain `finance::{money, entry}`, port, services, store `postgres/finance.rs` (a reversal settles the original's open lines; matching a non-open line is `NOT_FOUND`). 1.4: migration `finance_permissions`, access model regenerated, ADR 0017, data dictionary. 12 schema tests, 4 store tests, 9 unit tests. Permission tests through HTTP (`finance_access.rs`) move to phase 2, where the first routes land |
| 2 Journals screens | Done 2026-12-08. 2.1: `GET /finance/entries` (journal, status, period, branch, account, search; newest first by date and number; cursor pages), `GET /finance/entries/{id}` (lines with names and balance due, matches per line with undone history, reversal links), `POST /finance/entries/{id}/reverse`, `GET /finance/accounts`, `GET /finance/journals`; 2 API tests incl. permissions (`finance_entries.rs`), 1 more store test. 2.2: Finance module live (replaces the Accounts & Finance and Payments "later" tiles; `/m/accounts` and `/m/payments` redirect), F0 overview with the tiles that have data, J1, J2 with reverse dialog; mock store; auditor persona; `e2e/finance-journals.spec.ts` (3 tests × 3 sizes); full Playwright 206 passed. Deviation: the overview's other tiles are listed as coming, not faked |
| 3 Settings | Done 2026-12-08. 3.1: governed keys `finance_accounts` and `finance_tax` (migration `finance_settings` widens the key check), domain `finance::settings` (tax kinds, dated rates, KRA PIN; 3 unit tests), service `finance_settings` (chart checks, `effective_tax` refuses with `TAX_SETTINGS_NOT_APPROVED`), 12 routes; 2 API tests (`finance_settings.rs`). 3.2: Settings tab with A3 (package codes per account, M-Pesa Connect disabled) and A4 (codes, dated rates, KRA PIN, eTIMS not decided), one shared governed-flow frame, sample banner, mock store, `e2e/finance-settings.spec.ts` (4 tests × 3 sizes). Backend 605 passed; frontend 250 unit; Playwright 218 passed. Note: the sales branch may widen `setting_proposals_key_check` too: merge keeps every key. Pre-existing flake seen once: `products::heads_of_branch_keep_reorder_rules...` (movement order on equal timestamps), passes alone |
| 4 Payables | Done. 4.1 done 2026-12-08: migration `supplier_bills` (bills and lines, invoice once per supplier, receipt line once per live bill, four-eyes check, posted and cancelled bills fixed), domain `finance::bill` (match, decisions, line VAT, entry; 3 unit tests), service and store, 6 routes; 2 API tests (`supplier_bills.rs`). 4.2 done 2026-12-08: Bills tab (P1), Enter a bill, bill screen (P2: three-way match, decisions, entry preview, submit, approve or send back, post, cancel); mock store with sample tax codes approved; `e2e/finance-bills.spec.ts` (4 tests × 3 sizes). Backend gate passed; frontend 250 unit; Playwright 230 passed. Mock finance persona gains `procurement.po.read`, as the real role has. OpenAPI schema `BillReceiptLineDto` (a first name collided with receiving's `ReceiptLineDto`). 4.3 done 2026-12-08: migration `payment_runs` (runs PR-<year>-<n>, suppliers, bills, four-eyes check, a bill on one open run), propose, approve or send back, cancel, mark paid (one payment entry per supplier matched to its bills, the bank's reference), remittance PDF (`pdf-writer`, integer layout); API test. 4.4 done 2026-12-08: supplier ageing and statement check reads; My Tasks types `supplier_bill` and `payment_run`; screens Payment runs (list, propose, run with phone-friendly decision, mark paid, remittance PDF and printable page) and Supplier ageing with the statement check; mock store; `e2e/finance-payment-runs.spec.ts` (3 tests × 3 sizes). OpenAPI test `schema_names_are_unique` added after a second schema name collision (`AgeingDto`; supplier ones now `Supplier*`); duplicate `SideDto` removed. Mock fix: the seeded posted bill's total and balance were 0.00. Backend gate passed; frontend 255 unit; Playwright 239 passed. Phase 4 done. |
| 5 Receipts on opening invoices | Done 2026-12-09. 5.1 done 2026-12-09: migration `opening_invoices` (checked files kept whole, invoices brought in, four-eyes and once-only checks), service, store, 5 routes (check, list, get, approve / send back / apply, template); 2 API tests (`opening_invoices.rs`). Assumption: the old system's export columns are unknown (BD-30), so the file follows Medina's template with common column aliases. Backend gate passed. 5.2 done 2026-12-09: migration `customer_payments` (RCP numbering, methods, references, withholding certificate, reversal), service, store, 7 routes (list, record, by reference, get, re-allocate, reverse, customer's open invoices); counter recording with `finance.counter` (today, oldest first, own branch); ledger `reverse_in` and `unmatch_in` usable inside other transactions; 2 API tests (`customer_payments.rs`), 2 unit tests. Deviation: walk-in cash without a customer and "put on hold" on reversal wait for phases 7 and 8. 5.3 done 2026-12-09: Payments tab (`features/finance/receipts/`): F6 list with filters and a detail drawer (matches, posted entry's Accounting panel, re-allocate dialog, reverse dialog), F5/F5s record payment (methods, live duplicate-reference warning with confirm, cheque fields, withholding certificate, oldest-first editable allocation, over-payment on account, entry preview), F5c counter (phone-first, today at the branch, oldest-first preview, no accounting) and F5cr 80 mm receipt page with print and WhatsApp link, opening invoices screen (check, row errors, director approves or sends back, finance applies); Finance tile and a counter-only Finance for `finance.counter` (heads of branch); overview tile "Payments on account"; mock stores `financePayments.ts`, `financeOpening.ts` (customer ids now the customers mock's; ADJ journal, 3900 account); `e2e/finance-payments.spec.ts` (6 tests × 3 sizes). Deviation: the design's per-match "Unmatch" in the F6 drawer is Re-allocate, as the API has no single-match unmatch for payments. 5.4 done 2026-12-09: customer credit switches to the ledger: a customer with Receivables entries takes its balance and age bands from open items (debits by due date, unmatched payments lower the balance) on today's date in Nairobi; recorded balances refused (`BALANCE_ON_LEDGER`), balance-file rows flagged, and rows of customers that reached the ledger after the check skipped on apply; `balance_from_ledger` on the credit summary. Receivables reads: customer statement (`GET /finance/receivables/customers/{id}/statement`: opening, lines with running balance, closing, ageing on the last day, open invoices, unmatched; at most a year) and receivables ageing (`GET /finance/receivables/ageing`: bands, unmatched, balance, weighted days to pay, last payment); 1 API test (`receivables.rs`), 2 unit tests. Screens: Statements tab (F9, F9p phone layout, A4 print page for PDF, email and WhatsApp links to the accounts contact), Credit control tab with receivables ageing (F10: branch, over-limit and overdue filters, drill-down to invoices, CSV export), customer Account tab for `finance.read` (F9a, Record payment opens on the customer), Credit tab wording for ledger customers; mock `financeStatements.ts`; `e2e/finance-statements.spec.ts` (4 tests × 3 sizes). Assumption: confirmed orders not invoiced stay 0.00 until sales orders exist (superseded 2026-12-10: open orders now come from sales orders, see phase 7). Deferred: F9r statement run (bulk send) and F10's tier column (customers have no tier yet); the PDF is the browser's print-to-PDF of the A4 page |
| 6 Matching | Done 2026-12-09. 6.1: migration `statement_matching` (imports and lines kept once per journal by reference, date and amount; statuses unmatched, suggested, matched, bounced, set aside; one line per payment; banked and cleared dates on cheque payments), a forgiving statement reader (`application/src/statement_files.rs`: header row found in the first 30 rows, column aliases, day-first dates, `1,234.00`, `KES 1,234.00`, `-350.00` and `(350.00)` amounts, only completed M-Pesa transactions, layouts in `Backend/docs/statement_files.md`), matching on import (a payment already recorded with the reference is linked; the M-Pesa account number or a `CUS-…` in the bank details that is a customer code or old code records the payment at once, oldest first, in the statement's journal, linked in the same transaction; a contact phone (80%) or the customer's name in the bank details (60%) is suggested; money out naming an unreversed cheque is suggested as a bounce), 10 routes (import, list and get imports, list and get lines, match, bounce, set aside, cheque register, banked / cleared); a retry of the same decision returns the line; 1 API test (`statement_matching.rs`) on the made-up sample statements in `Backend/tests/fixtures/statements/` (M-Pesa org portal CSV, KCB-style bank CSV), 4 unit tests. 6.2: Payments sub-sections M-Pesa matching and Bank matching (F7, F8: import with read / new / already imported and rows not read, queues Suggested · Unmatched · Matched · Set aside · Bounced with counts, confirm a suggestion, match by hand with the customer picker, set aside with a reason, confirm a bounce, statements imported) and Cheques (register: not cleared yet / all, mark banked, mark cleared); mock `financeMatching.ts` (reads the same CSVs; seeded lines record no entries, so other specs keep their numbers); `e2e/finance-matching.spec.ts` (4 tests × 3 sizes), 7 unit tests. Assumptions: the M-Pesa and bank layouts are not confirmed from real files (fog until sample files arrive), so the reader takes common column names. Deviations: "split across customers" is deferred; "not a customer payment" is set aside with a reason, and its adjustment (J3, with approval) comes with phase 9; matching by hand allocates oldest first, with re-allocation from Payments, instead of opening F5's allocation inline. |
| 7 Invoicing, credit notes | Done 2026-12-10. Unblocked 2026-12-10: sales slice 3 (PR #22) is built, and `finance-designs` is merged with the sales stack on branch `finance-integration` (finance ADR renumbered 0017; finance's opening-balances decision renumbered BD-59, since sales took BD-55). Credit with the ledger (integration of the sales stack and finance, 2026-12-10, migration `20261220000011_open_orders_ledger.sql`): used = balance (from the ledger for a customer with receivable entries, else the latest recorded balance) + `customer_open_orders`. For a ledger customer no recorded balance covers a delivery, so delivered value stays in open orders until it is invoiced; finance phase 7 (invoices from deliveries) replaces this with the invoice. Recorded customers keep G11. 7.1–7.3 done 2026-12-10: migrations `20261221000001_sales_invoices.sql` (governed key `finance_invoicing`, account 4090 Sales credits, `sales_invoices` and lines with one live line per delivery, status guard, reversal trigger) and `20261221000002_open_orders_invoiced.sql` (`finance_sales_vat_rate`; open orders = undelivered + delivered not on an issued invoice, with VAT; replaces the interim above); domain `finance::invoice` (settings, tax per line, per-line or per-invoice rounding, due dates, entry; 7 unit tests); service `invoicing` (generate, issue, cancel draft, get) and `finance_settings` invoicing proposals; store `postgres/invoicing.rs` (advisory lock per organization for generation, lock order documented; Q4 `OPENING_INVOICES_REQUIRED`); the sales order credit check counts the order with VAT; dev seed approves sample tax codes, invoicing settings and an account mapping with 4090; 4 tests through the application (`tests/e2e/tests/invoicing.rs`: eight concurrent generations make one draft, cancel and reversal free deliveries, credit used = ledger + not invoiced in every state, Q4, closed month, override, per-order timing and per-invoice rounding, a seeded random run). No routes yet (7.4). Delivered value is valued at its delivery date's rate (the invoice's tax point), undelivered at today's. 7.4–7.6 done 2026-12-10: invoice API (ready to invoice, generate, list with filters and cursor, get with lines, entry, seller, eTIMS and share links, issue, bulk issue with a result per invoice, idempotent cancel, PDF) and the governed `/settings/finance-invoicing` routes; shared `pdf_layout.rs` (out of `remittance_pdf.rs`) and `invoice_pdf.rs` (branded; plain keeps the seller's registered name and KRA PIN in small print and eTIMS when on); email and WhatsApp links to the invoices contact, else the primary; API test `invoices.rs` (shared floor `tests/invoice_floor`). Credit notes: migration `20261221000003_credit_notes.sql` (CN numbering at posting, reasons, lines on invoice lines with frozen code and rate, over-credit trigger on quantity and net over live notes, four eyes in a check), new branch permission `finance.credit_note.raise` for sales supervisors (damage and short delivery only, Q2), approval posts Dr 4090 and VAT output, Cr 1100, matched to the invoice up to what is due and the rest on account; routes `/finance/credit-notes`; API test `credit_notes.rs`, 3 unit tests. Month end: `deliveries_invoiced` blocking and new blocking `credit_notes_posted`; My Tasks `credit_note` (director) and `deliveries_to_invoice` notice (finance, deliveries over a day old, filtered in SQL before the cap). Frontend: generated types, task labels, month-end mock fields. Deviations: the branded style has no logo or address (no such organization fields yet): Medina's colour band, the organization's name and the issuing site make its contact block; a raiser edits a sent-back note and submits it again (only the maker edits); the `deliveries_to_invoice` notice has no API test (deliveries are append-only and dated today in tests). 7.7 done 2026-12-10: Invoices tab (`features/finance/invoices/`): F1 Ready to invoice (site, customer and delivery-date filters in the URL; "Draft invoices" drafts every waiting delivery, as the API takes no selection; drafts ticked and issued together) with F3b results (issued or refused per draft with the reason in plain words); F2 list (search, status, site, customer and date filters in the URL, paid / part paid / unpaid) and F2p phone cards (read-only); F3d / F3 detail (lines, VAT by code, totals, Accounting panel with the ledger entry, which is how an issued invoice is undone, eTIMS block only when eTIMS is on, credit notes on the invoice, issue and cancel-draft dialogs); F3p print page `/finance/invoices/$id/print`, branded (organization name, logo, address, contacts, site) or plain (none of them; seller's registered name and KRA PIN in small print); PDF download; Email (mailto) and WhatsApp links to the invoice contact; links from the customer Account tab and O4 order detail; My Tasks `deliveries_to_invoice` opens Ready to invoice. API change: a holder of `finance.credit_note.raise` lists one of their sites' invoices (`site_id` required), so a supervisor can find the invoice to credit. Mock `financeInvoices.ts`; `e2e/finance-invoices.spec.ts` (5 tests × 3 sizes); 6 unit tests. 7.8 done 2026-12-10: F4 credit notes (`features/finance/credit-notes/`): list with a status filter, new (pick an issued invoice, then reason and units or amount per line; a supervisor sees damage and short delivery only), detail (lines, VAT, who raised and decided; the maker edits and submits; the director approves, which posts it, or sends it back with a comment, never their own; maker or finance cancels; once posted, what was applied to the invoice and what stays on account); Finance shell opens the credit note screens to a supervisor; My Tasks `credit_note` opens the note. A4 additions: Invoicing settings (default tax code, rounding, timing, eTIMS, bulk product tax overrides: tick products and set one code) and Document details. Organization document details: governed key `organization_documents` (migration `20261221000004_organization_documents.sql`; address, phone, email, website, PNG or JPEG logo up to 500 KB checked by magic bytes), `/settings/organization-documents` routes and `GET /organization/document-details` for any member; printed on branded documents only (invoice PDF header: address and contacts; order, delivery note and invoice print pages: with the logo). Mocks `financeCreditNotes.ts`, settings mock with invoicing and document details, a sales supervisor persona (Samuel Mutua, Mombasa); `e2e/finance-credit-notes.spec.ts` (3 tests × 3 sizes). Deviations: the logo is not drawn in the invoice PDF (the PDF writer has no images), only on the print pages; "apply to the invoice or keep on account" is not a choice: approval applies up to what is due and keeps the rest on account, as 7.5 built it. |
| 8 Credit control | Done 2026-12-10. Unblocked 2026-12-10: phase 7 is done (sales slice 2 is built). 8.1–8.4 done 2026-12-10 (backend). 8.1: migration `20261222000001_customer_status_source.sql` (`customers.status_source` person / credit_rule; append-only `customer_status_changes` with checks: a person or the service, the rules only hold an active customer or release their own hold); Customers command `apply_credit_rule_status` (service `service:credit-rules`, domain reason check reused, re-checked under the row lock, version raised, `updated_by` kept, service audit event); the person's path records history too; `status_source` on the customer API. 8.2: governed key `finance_credit_control` (migration `20261222000002_credit_control.sql` keeps every key), domain `finance::credit_control` (setting with sample defaults per Q1/Q2/Q4, pure `evaluate`, `decide`, `suggested_limit`; 11 unit tests), `/settings/finance-credit-control` routes (with `sample`); exempt customers must exist. Nothing runs until a value is approved. 8.3: `credit_rule_states`; `CreditRulesHandler` (job `credit_rules`, daily dedupe `credit_rules:{org}:{date}` at `run_at` Nairobi, self-rescheduling, worker queues today's per organization at start-up); single-customer runs queued in the transaction of a payment recorded or reversed, a credit note posted, a write-off posted or reversed; rerun idempotent. 8.4: migration `20261222000003_write_offs.sql` (write-offs, lines, evidence ≤ 5 × 10 MiB PDF/JPEG/PNG, four eyes and immutability in the database, reversal trigger, 6100 and 2215 seeded); WO-YYYY-NNNNN in ADJ, Dr 6100 / Cr 1100 matched per invoice, amounts re-checked under the open items' lock, `PERIOD_CLOSED`, reversal re-opens the invoices; `/finance/write-offs` routes (list, request, get, approve / reject / withdraw / reverse, evidence upload and download); 3 unit tests. E2E: `credit_rules.rs` (3 tests: overdue → held with reason as the service, payment → released by the queued run, a person's hold and a block untouched, 8 concurrent runs → one history row, rerun changes nothing, stale form 409, grace after a person's release and re-hold after it, next day queued once, start-up scheduling once per organization, the setting over HTTP), `write_offs.rs` (four eyes incl. the DB check, amount ≤ due at request and approval, evidence limit, ADJ posting, closed month, reversal re-opens, rules runs queued, audit order by seq). Deviations: over-limit applies only to a limit above zero; overdue facts come from ledger open items only (customers known by a recorded balance have no invoice dates); `claim_relief` refuses approval (`VAT_RELIEF_NOT_READY`) until the relief adjustment exists; reversal is a step of the step route (`/write-offs/{id}/reverse`, reason in `comment`). 8.5–8.6 done 2026-12-10 (backend): migration `20261222000004_collections.sql` (`sales_calls`/`sales_callbacks.purpose` sales | collections, a collection call never takes an order; `collection_assignments`; `payment_promises` one current per customer, superseded when replaced open, terms immutable, `broken_at` once; append-only `collection_notes`; `payment_promise_paid`); domain `finance::collections` (promise status, 30-day window, bands; 3 unit tests); collection calls and callbacks by `finance.collections` at the customer's home branch through the Telesales commands (`purpose`), read by every collector; `/finance/collections` worklist (overdue × oldest days; assignee, branch, broken only, band; total), assignee PUT, promises and notes GET/POST; the rules job stamps broken promises once (service audit) and the broken-promise rule reads them while something is past due; `GET /finance/receivables/customers/{id}/credit-profile` (BD-51: exposure and bands, 12-month behaviour, last payment incl. bounced, oldest overdue, current promise, rule states, suggested limit, 20 status changes); My Tasks `credit_hold` (finance, head of home branch), `broken_promise` (assignee, finance), `write_off` (director), narrowed in SQL; month end `write_offs_decided` (blocking) and `written_off` (information); dev seed approves the sample credit control. E2E `collections.rs` (2 tests). Deviations: assignment is a plain PUT without an Idempotency-Key (idempotent, audited); a partly kept promise counts as broken for the rule; promise status is by the day read while `broken_at` is by the run's day. 8.7–8.9 done 2026-12-10 (screens, no backend change): 8.7 F10b credit profile on the customer Credit tab for ledger customers and at `/finance/credit/$customerId` (exposure, payment behaviour, rules with what each finds now, suggested limit with Request limit change prefilled, hold history with source, release with a required reason through the customer status command), Auto-hold badge in the customer header, Credit control settings through the governed flow (`/finance/settings/credit-control`). 8.8 F11 / F11p collections worklist (`/finance/collections`: assignee, branch, broken only, band in the URL; assign; log call, schedule callback, record promise ≤ 30 days, add note; promise chips; customer drawer with promise history and notes; phone cards); collectors without `finance.read` get a Finance tile that opens Collections. 8.9 F12 write-offs (`/finance/write-offs`, new, detail: open invoices up to what is due, reason, evidence ≤ 5 PDF/JPG/PNG ≤ 10 MiB; Accounting panel; director approves or rejects with a comment, never the maker; reverse with a reason; optional block of the customer after approval with its result shown), write-offs on the invoice page, My Tasks `write_off` opens the write-off. Mocks `financeCredit.ts`, `financeCollections.ts`, `financeWriteOffs.ts` (auto-held Lakeview, a broken promise, a write-off awaiting approval); `e2e/finance-credit-control.spec.ts`, `finance-collections.spec.ts`, `finance-write-offs.spec.ts` (3 tests × 3 sizes each). Deviations: assignment offers me and collectors seen on the worklist (no collectors endpoint); write-offs on an invoice are matched by document number; blocking after approval reads the customer's version, then runs the status command. Phase 8 done |
| 9 Close and export | Done 2026-12-09. 9.1: migration `month_end` (periods gain who asked to close and a version; a period history with comments required to send back or re-open; manual adjustments and their lines, numbered `MA-YYYY-NNNNN`, with four-eyes checks in the database: the approver is never the maker, the poster never the approver, sent back needs a comment; an export history; none of the history rows can be changed or deleted). A close checklist computed from the ledger: blocking: the month has ended, earlier months closed, debits equal credits, no bill, payment run or adjustment left unposted in the month, no statement line left unmatched or suggested; for information: transfers in transit, deliveries invoiced, stock valuation. Steps (request close, close, send back, re-open) re-check under the period row's lock, which postings hold FOR SHARE. Months close in order; a closed month re-opens only when no later month is closed. Summary journals per journal and account with the approved mapping's package codes, exported as CSV or Excel (amounts as text) and kept in the history with a SHA-256 of the file. Adjustments are trial-posted when sent, so the ledger's rules (active accounts, customer or supplier on control lines, month open) answer at once; posted to the ADJ journal with the approver as `approved_by`. X1f: task type `manual_adjustment` in My Tasks (director, `finance.approve`). 10 routes, 1 API test (`month_end.rs`), 4 unit tests. 9.2: Finance tab Month end with Month-end close (A1: months with status, checklist, figures, steps, history), Journal export (A2: totals by journal and account, each line opening J1 filtered by journal, account and month; CSV and Excel downloads; unmapped accounts warning; history marking previews) and Adjustments (J3: list, new adjustment with a live Difference, "Send for approval" enabled only at 0.00, approve / send back / post / cancel; a set-aside statement line starts one with its money account and amount); STf messages ("Not balanced: debits KES …, credits KES …" and "Posted entries can't be edited. Reverse it instead." on the entry page); mock `financeMonthEnd.ts` (September and October closed, November waiting for the director, MA-2026-00001 waiting; posts nothing, so other specs keep their numbers); `e2e/finance-month-end.spec.ts` (7 tests × 3 sizes), 11 unit tests. Assumptions: amounts in the export are written as text so Excel never turns them into floats; an open month may be exported as a preview, and the history says so. Deviations: A2 does not yet total stock movement and cost of sales from stock records (BD-53), so the checklist lists stock valuation for information only; "deliveries invoiced" waits for sales dispatch (phase 7). |
