# Sales module, slice 2: sales orders, reservations, telesales

Status: draft for approval (2026-12-08); gate answered 2026-12-08 (Q1–Q4 below). Builds on slice 1 (PR #19) and the customer hub H1 (PR #20);
branch `sales-orders` stacked on `customer-hub` until both merge.
Designs: `Frontend/assets/Designs/sales-module/` T1–T4, O1–O6, X2, ST (brief
`docs/design-briefs/sales-order-to-delivery.md`). Decisions in force: BD-06 (credit limits, approver
open), BD-08 (reservation hold, open), BD-15 (order source channels, manual), BD-27 (telesales sell
main stock, default), BD-43 (cost visibility), BD-47 (no discount rules), BD-51, BD-52, BD-55 (no
retail fallback), BD-56 (customers hub; licence block).

## The rules being built

1. **One order workflow for every channel**: phone, WhatsApp, email, walk-in (BD-15: the channel and
   its reference are recorded by hand; no integration). Number SO-00001 per organization.
2. **Statuses (this slice):** Draft → Awaiting approval → Confirmed, plus Cancelled and (line level)
   Backordered. Picking, packing, dispatch and delivery come in slice 3. Header status is derived
   from lines where quantities decide it.
3. **Line quantities:** ordered, reserved, backordered, cancelled (picked, dispatched in slice 3).
   Quantities are whole sale units (box, strip) converted to base units exactly.
4. **Price:** frozen on the line at confirmation: agreement → selling branch list → organization
   list at the customer's level (resolution from slice 1). A unit with no price at the customer's
   level cannot be ordered (BD-55). A price below the selling branch minimum needs an **override
   request with a reason** (approved by `pricing.override`: sales supervisor, head of branch).
5. **Credit check at confirmation:** used + this order ≤ limit, else a **credit exception** with a
   reason (approver: head of the selling branch or the director, with a comment, never the order's maker; sales supervisors approve price overrides only, BD-06). Cash-only customers (no limit) confirm without a credit check.
   Customer **on hold**: drafts allowed, confirmation refused. **Blocked**: no new orders.
   **Licence expired** (BD-56): confirmation refused unless a head of branch overrides with a reason.
6. **Reservations:** confirmation reserves stock at the selling site, earliest expiry first (FEFO),
   only from the available bucket of unexpired, released batches, never more than available minus
   other reservations, under concurrency. Short lines: backorder or cancel, chosen per line.
   A confirmed order holds its stock until it is picked or cancelled; an order awaiting approval holds it for 4 hours (extendable), after which it is released and the order must be confirmed again (BD-08).
7. **Selling site:** telesales sell from the main warehouse only; other branches' stock is shown for
   information (BD-27 default). Sales clerks sell from their own branch.
8. **After confirmation** a line is never edited: the remainder is cancelled (with a reason, releasing
   its reservation) and a new order is made if needed. A stale edit of a draft returns 409.
9. **Open orders count against credit:** the customer summary's `open_orders` becomes the value of
   confirmed and awaiting-approval lines not yet invoiced (slice 1 showed 0.00).
10. **Calls:** manual call records (in / out, customer, agent, start, duration, outcome, notes, linked
    order) and callbacks (open → in progress → completed / cancelled, due time, assignee, reason,
    outcome, next callback). No telephony integration (PRD FR-06).
11. **Order confirmation document:** printable page (browser print to PDF) and a WhatsApp share text
    (wa.me link with the summary); no server-side PDF in this slice.

## Phases

### Phase 1: Reservations (risk first)
Verified when: two agents confirming at the same moment can never reserve more than is available;
an expired or blocked batch is never reserved; releasing returns exactly what was held; the
customer-visible "available" equals on hand minus reserved everywhere it is shown.

#### Step 1.1: Reservation schema and service (Size: M)
- Acceptance criteria: `stock_reservations` (site, location, SKU, batch, base quantity, source
  document and line, status active / consumed / released / expired, expires_at); reserve, release,
  extend and consume operations through one service; per SKU-site advisory lock; FEFO allocation;
  available-to-promise read used by search, product stock panels and X2.
- Verification command: `cd Backend; set -a; . ./.env; ./scripts/check.sh`
- Files likely touched: `migrations/2026121200000x_stock_reservations.sql`,
  `crates/domain/src/inventory/reservations.rs`, `crates/application/src/reservations.rs`,
  `crates/infrastructure/src/postgres/reservations.rs`, `crates/application/src/inventory.rs`
- Test seams: DB tests including a concurrent double-reserve test; property-style test that
  reserved ≤ available after random reserve / release sequences
- Blocked by: gate approval

#### Step 1.2: Expiry job and availability everywhere (Size: S)
- Acceptance criteria: a durable job releases awaiting-approval reservations past `expires_at` (BD-08), retries
  safely, audits; product search, stock panels and lookup show reserved and available-to-promise.
- Verification command: `./scripts/check.sh`; frontend `npm run check`
- Files likely touched: `crates/worker/src/main.rs`, `crates/application/src/jobs.rs` handler,
  search and stock read queries, `Frontend/src/features/products/stockParts.tsx`
- Test seams: job test with a clock; search API e2e
- Blocked by: 1.1

### Phase 2: Sales orders backend
Verified when: an agent takes customer → exact SKU → price → confirm; over-limit and below-minimum
orders wait for approval and confirm on approval; a retry of confirm returns the same result; a
cancelled remainder releases exactly its reservation; a held, blocked or licence-expired customer is
refused as rule 5 says.

#### Step 2.1: Orders, lines, drafts (Size: M)
- Acceptance criteria: schema (orders, lines, numbering, channel and source reference, delivery
  address or collect at branch, requested delivery date, selling site, version); create / edit draft
  (whole-draft PUT with version), add lines with live price and availability preview; list with
  filters (status, channel, branch, mine, date range) and detail.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `migrations/…_sales_orders.sql`, `crates/domain/src/sales/orders.rs`,
  `crates/application/src/sales_orders.rs`, ports, postgres, `crates/api/src/routes/sales_orders.rs`, dto
- Test seams: application tests; API e2e
- Blocked by: 1.1

#### Step 2.2: Confirm, approvals, cancel, backorders (Size: M)
- Acceptance criteria: confirm (idempotent) runs rule 4–7 checks, reserves, snapshots prices, routes
  exceptions to Awaiting approval (reservation held 4 hours while awaiting approval); approve / reject per exception type
  with four eyes; cancel remainder with reason; extend reservation; backorder list and "allocate
  now" when stock arrives (staff allocate, oldest first suggested; nothing reserves on its own); open orders feed the customer summary; My Tasks gains order
  approvals.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `crates/application/src/sales_orders.rs`, `crates/application/src/tasks.rs`,
  `crates/application/src/customer_summary.rs` (or where H1 put it)
- Test seams: application tests per rule; API e2e for the gate scenarios; retry test
- Blocked by: 2.1

### Phase 3: Order screens (O1–O6, X2, customer Orders tab)
Verified when: the O3 review shows "what will happen" before confirm; an approver approves from O5
and My Tasks; O4 shows quantities, batches, timeline and the stale-edit message; the X2 panel shows
here / other branches (info) / reserved / incoming; phone layouts for O1 and O5.

#### Step 3.1: List, new order, review and confirm (Size: M)
- Acceptance criteria: O1, O2 (all channels, walk-in variant O2w with cash customer), O3, X2 panel
  component; customer picker from H1; filters in the URL.
- Verification command: `npm run gen:api && npm run check`; e2e `sales-orders.spec.ts`
- Files likely touched: `Frontend/src/features/sales/*`, `Frontend/src/mocks/salesOrders.ts`, router, modules
- Test seams: component tests (line math with exact decimals, review summary); Playwright
- Blocked by: 2.2

#### Step 3.2: Detail, approval, backorders, customer tab (Size: M)
- Acceptance criteria: O4 (actions by status, print page, WhatsApp share), O5 desktop and phone,
  O6, customer Orders tab registered through the H1 registry, My Tasks links.
- Verification command: `npm run check`; e2e `sales-orders-approval.spec.ts`
- Files likely touched: `Frontend/src/features/sales/*`, `Frontend/src/features/tasks/*`
- Test seams: Playwright (one sign-in per test)
- Blocked by: 3.1

### Phase 4: Telesales
Verified when: an agent starts a call from the call desk, finds the customer, takes an order in the
active call workspace (T2) with the availability panel, ends the call with an outcome, schedules a
callback that appears on their desk when due; the customer Calls tab lists calls and callbacks.

#### Step 4.1: Calls and callbacks backend (Size: S)
- Acceptance criteria: calls (CALL-00001), callbacks with states and assignee, outcome and next
  action, link to an order; desk query (due now / overdue / later today, recent calls, my open orders).
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: `migrations/…_calls.sql`, `crates/application/src/telesales.rs`, routes
- Test seams: application tests; API e2e
- Blocked by: 2.1

#### Step 4.2: Telesales screens (Size: M)
- Acceptance criteria: T1 (desktop, phone), T2 with its four states (out of stock with incoming
  date and backorder, below minimum with inline override request, over credit, customer on hold),
  T3, T4, customer Calls tab.
- Verification command: `npm run check`; e2e `telesales.spec.ts`
- Files likely touched: `Frontend/src/features/telesales/*`, `Frontend/src/mocks/telesales.ts`
- Test seams: Playwright
- Blocked by: 4.1, 3.1

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Reservations | Separate reservations table, not ledger postings | A reservation is a claim, not a movement; the ledger stays movements only (ADR 0012) |
| Quotes | A draft order prints or shares as "Quotation" with today's prices; no quote document | User at gate 2026-12-08 |
| Hold time | Confirmed: until picked or cancelled; awaiting approval: 4 h, extendable | User at gate (BD-08) |
| Credit exception approver | Head of selling branch or director | User at gate (BD-06) |
| Backorders | Staff allocate from the Backorders list | User at gate |
| Order PDF | Printable page + WhatsApp text, no server PDF | Smallest thing that meets O4; finance PDFs (F3p) may bring server PDFs later |
| Hand-typed prices | Every hand-typed price needs `pricing.override` approval, not only below the minimum | Product owner 2026-12-08: a lower hand price is a discount (BD-47) |
| Exception reasons | Credit and licence exceptions need a reason at confirm (422 without) | Product owner 2026-12-08 |
| Reject and hold expiry | Rejection returns the order to draft and releases stock; an expired 4 h hold refuses approval (409 `HOLD_EXPIRED`) and the order is confirmed again | Product owner 2026-12-08 |
| Credit and backorders | Backordered quantities count against credit (quantity minus cancelled, at frozen prices) | Product owner 2026-12-08 |
| Cancelling a waiting line | Cancelling a line voids its own pending exceptions (a price); an order awaiting approval left with none is confirmed as confirmation would have done, its stock held until picked or cancelled; after the hold ran out it stays waiting and is confirmed again | Implementation choice after review 2026-12-09 (not a product-owner decision) |
| Retries | A retried confirm, decision, cancel, extension or allocation with the same key replays its stored result before any check on the order's or customer's current state (the caller must still read the order; the key is theirs) | Implementation choice after review 2026-12-09 |

### Follow-up: Plain documents and retail outlets (BD-58)

#### Step 5.1: Document style, Retail outlet, General sale (Size: M)
- Acceptance criteria: customer `document_style` branded | plain (default branded, set with customers.manage, audited, on S3 form and customer header); customer type `retail_outlet` (no licence required, no licence block); product profile flag `general_sale` (catalogue.draft holders, audited); confirmation (and draft preview as a blocker) refuses non-general-sale lines for retail outlets; the order print page and WhatsApp share text render Plain (no Medina name, logo, contacts) for plain customers.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`; frontend `npm run gen:api && npm run check`; Playwright sales-orders specs
- Blocked by: none (Phases 1–4 done)

## Not yet specified
- Slice 3 (picking, packing, dispatch, delivery recorded by warehouse per BD-49): fog until its pickup.
- Walk-in counter sale hand-over (immediate issue at the counter): needs slice 3's issue posting.
- Sales rep commission (BD-35), prescriptions (BD-32), controlled drugs (BD-34): out of scope.

## Always / Never
- Always: exact decimal strings; one Idempotency-Key per intent (create, confirm, approve, cancel);
  maker–checker on every approval; filters in the URL; cost only for finance (BD-43).
- Never in this slice: picking, dispatch, invoices, payments, discount rules (BD-47), reserving at a
  site the user cannot sell from, editing a confirmed line.

## Progress
| Phase | Status |
| --- | --- |
| 1 Reservations | done 2026-12-08 (steps 1.1, 1.2; ADR 0015) |
| 2 Sales orders backend | done 2026-12-08 (steps 2.1, 2.2) |
| 3 Order screens | done 2026-12-08 (steps 3.1, 3.2) |
| 4 Telesales | done 2026-12-08 (4.1 backend, 4.2 screens) |
| 5.1 Plain documents and retail outlets (BD-58) | done 2026-12-09 |

### Phase 1 notes (2026-12-08)
- Choices: one advisory "stock lock" per organization, site and SKU, taken by reserving, consuming and every posting that takes available stock (so the ledger issue path and reservations share it); balance rows locked in key order after it. The database re-checks claims on insert and postings against claims.
- A claim on a batch that has since expired holds nothing, so the expired stock can be moved out; re-allocating that line is picking's job (slice 3).
- Expiry: each timed hold enqueues a durable job at its end; the handler expires every due hold (idempotent, audited as the worker).
- Status figures (out of stock, below reorder) now use available to promise.
- No reservation API of its own: Phase 2 calls `reserve_in` / `release_in` / `extend_in` inside the order's transaction; slice 3 calls `consume_in` before posting the issue.
- Found, not changed: stock in a supplying site's transit location still counts as that site's `available` in search (ADR 0014); it is never reserved.

### Phase 2 notes (2026-12-08)
- One commit for 2.1 and 2.2: confirmation, approval and cancellation share the same migration, store and DTO files as the draft.
- Choices: one assessment (price, minimum, availability, credit, customer and licence status) serves both the draft preview (quotation, BD-57) and confirmation. Lock order: order row, then the customer credit lock, then the stock locks in SKU order. Credit is checked on (quantity − cancelled) × frozen price; a backordered line counts.
- Exceptions: credit and licence need a reason at confirm (`credit_reason`, `licence_reason`; without one, 422 with the figures). Price: every hand-typed price needs a `pricing.override` approval (the plan said only those below the minimum), and a price in force below the minimum creates one with an automatic reason. Credit: head of the selling branch (`sales.order.approve_exception`) or the director (`customers.credit.approve`); licence: head of branch. The migration removes `sales.order.approve_exception` from the sales supervisor (BD-06). No new permission keys.
- A rejection returns the order to draft and releases its stock. When the 4-hour hold runs out, approval is refused (`HOLD_EXPIRED`) and the order is confirmed again: pending exceptions are voided and new ones are asked for.
- Rule 7 is held by branch grants (`sales.order.create` at the site), not by a role check.
- Backorders are never allocated on their own: the list is oldest first, with the free stock now; "allocate now" reserves what is free.
- My Tasks links an order exception to `/tasks` until the phase 3 screens exist.
- Not done (awaiting the product owner): Plain document style, Retail outlet customer type, General sale product flag.

### Phase 3 notes (2026-12-08)
- 3.1: O1/O1p list (filters in the URL), O2/O2w new and edit, X2 availability panel, O3 review with "when you press Confirm" (reservations, short lines, approvals, hold) and the reasons credit and licence need, ST stale edit. 3.2: O4 detail (actions by status, steps, activity, batches, print, WhatsApp), O5/O5p approval, O6 backorders, the print page (a draft prints as "Quotation"), customer Orders tab (S2b) and "New order" quick action; My Tasks opens the order's approval page.
- API gap closed: order lines carry `batches` (lot, expiry, base units held), for O4's "Batches reserved". No other backend change.
- Not shown, the API doesn't give them: incoming stock (X2, O6 "expected stock"); O5's overdue age, 12-month history and previous overrides (the customer's credit strip is shown instead); picking onwards in O4's tracker (warehouse slice).
- Approving decides every exception the approver may decide, one request each with its own key; rejecting one returns the order to draft.
- MSW mocks every endpoint; seeds an order awaiting approval (SO-00039), a backorder still waiting and one whose stock arrived (SO-00038) and a draft at Mombasa (SO-00040). The mock lists credit exceptions in My Tasks per branch only (not the director's).

### Phase 4 notes (2026-12-08)
- 4.1: migration `20261212000003_telesales_calls` (`sales_calls` CALL-00001, `sales_callbacks`); API tag `telesales`: `GET/POST /calls`, `GET /calls/{id}`, `POST /calls/{id}/end`, `GET/POST /callbacks`, `GET/PUT /callbacks/{id}`, `POST /callbacks/{id}/start|complete|cancel`, `GET /telesales/desk`. Everything with `sales.callback.manage` at the site; no new permission.
- Choices: one call in progress per agent (`CALL_IN_PROGRESS`); only the agent on a call ends it; `order_taken` needs the order, and a linked order must be the same customer's; a call already made is recorded with `started_at` up to 7 days back; duration from start to end unless given. A callback's assignee must take callbacks at its site; completing one may schedule the next in the same transaction. The desk buckets the caller's open callbacks: overdue (more than 15 minutes late), due now (within 15 minutes), later today (the site's time zone), upcoming.
- The desk does not carry "my open orders": the screens read `GET /sales-orders?mine=true` (no second copy of order figures).
- Q4 default applies: no prospects; an unknown caller is created as a customer first.
- 4.2: T1 call desk (`/telesales`: start a call with the customer picker, the open-call banner, today's callbacks with Call now, counters, recent calls, my orders in progress), T1p phone layout, T2 active call (`/telesales/calls/$callId`: timer, customer chip and orders, callbacks for the customer, end call with outcome, linked order and notes), T2s order states by the existing order form and review (opened from the call with `?channel=phone&customer&call`, an "On call" banner leads back), T3 callbacks (`/telesales/callbacks`: open or closed, mine or everyone, schedule, reschedule, complete with the next one, cancel with a reason), T4 call history (`/telesales/history`), the customer Calls tab through the H1 registry, quick actions Log call and Schedule callback. Filters in the URL; MSW mocks in `src/mocks/telesales.ts`.
- 4.2 limits: the assignee of a new callback is the caller (no picker yet); call history narrows direction, outcome and text over the latest 200 calls the API returns (API filters agent and customer only); incoming stock is not shown (no API).
