# Sales module, unified: Telesales + Sales Orders in one module, redesigned

Status: approved 2026-12-15 (all phases; gate 2: proposed tabs, Customers tile kept and also shown as a Sales tab). Branch `sales-unified` off `main` (own worktree, so the
uncommitted `purchase-order-documents` work is untouched).
Designs: the six screens the user supplied on 2026-12-15 (call desk + incoming call, new order from an
incoming call, callback order, email order, order confirmed ×2), to be copied to
`Frontend/assets/Designs/sales-module/unified/`.

## Decisions (gate 1, answered 2026-12-15)

- **No discounts** (BD-47 stays): the discount chip, "Discount" row and "Net unit price" are left
  out; totals are Subtotal → Total.
- **Incoming call is simulated** (BD-15 stays): "Log incoming call" opens the design's popup
  (customer matched by phone number), Answer & open order / Decline. Mute, Hold and the timer are
  UI only. Africa's Talking webhook in a later slice.
- **Delivery straight from the source warehouse to the customer**: no via-branch transfer, no
  "Branch received" step. The delivery address may be missing on a phone order and **edited after
  confirmation** until the order is put on a delivery run.
- **Provenance + attachments**: received by, salesperson, customer PO, email subject, message
  reference, attachment files (stored, viewable from the order).

## Screens

Sales module shell (one tile "Sales" on the workspace; the Telesales and Sales Orders tiles go,
`/m/telesales` and `/m/sales-orders` redirect). Tabs (gate 2, approved):

`All modules | My call desk | Sales orders | Callbacks | Call history | Backorders | Customers`

1. **My call desk** (screen 3): heading, search, date filter (Today / Tomorrow / This week), type
   filter, "Schedule callback", the callbacks table (Time EAT, Customer, Contact, Phone, Reason,
   Status). The incoming-call popup is opened from "Log incoming call"; a row's callback opens the
   callback order screen.
2. **Order entry** (screens 1, 2, 5), one page with three headers:
   - Phone · Incoming call: green call bar (Connected · contact, phone, timer, Mute/Hold/End call),
     call reference, created by, salesperson, customer strip with available credit.
   - Phone · Outgoing call (callback): call bar, reason, "Callback completed when call outcome is
     saved".
   - Email / WhatsApp · Manual entry: provenance card (subject, reference, customer PO, attachment,
     received by, entered by, salesperson).
   Body: Find medicines (search, Form, Strength, Location filters, Available only), results with
   Exact brand / Alternative tags, quantity stepper + Add / Choose, product detail strip, Stock
   availability (on hand, reserved, available per location, refresh); right column Current order
   (lines with steppers and remove, Subtotal, Total, "Estimate · tax/delivery confirmed at
   review"), Source warehouse, Delivery (address or collect), Review order / Save draft.
   End call asks for the outcome (existing end-call dialog) and links the order.
3. **Order confirmed / order detail** (screens 4, 6): title by status, SO code, channel chip,
   customer strip, stepper `Confirmed → Awaiting allocation | Allocated → Picking → Dispatched →
   Delivered` (derived from the order status), order items, total, Delivery
   (Source warehouse → Customer, transport), View order / Download order summary / Back to Sales
   orders; right column Status summary, Source & provenance (with attachment View), Event history
   (from the audit log).
4. **Sales orders** (new): full-width table: SO code, date, customer, channel, salesperson, lines,
   total, status chip; filters (status incl. Awaiting approval, channel, salesperson, date, search)
   in the URL. Row click opens the detail. A ⋯ menu per row: Call customer (starts an outgoing call
   to the order's contact), Email customer (mailto with the summary), WhatsApp, View, Edit draft,
   Review & confirm, Edit delivery address, Download summary, Cancel — each shown only when the
   status and the user's rights allow it.
5. Callbacks, Call history, Backorders: existing pages moved under the new shell, restyled to match.
6. **Customers**: the existing customer list/detail rendered under the Sales shell; the Customers tile stays for finance/credit users (gate 2).

Visual language from the screens (soft blue gradient background, white rounded cards, blue primary
buttons, pill chips) applied through the Sales shell and shared parts, not one-off CSS per page.

## Backend

1. Migration: `sales_orders` gains `received_by` (user, nullable), `salesperson_id` (user, default
   creator), `customer_po`, `source_subject`; table `sales_order_attachments` (order, file key,
   name, content type, size, uploaded by/at). `source_reference` stays.
2. `source_site` stays the selling site = source warehouse (reservation site); Source warehouse
   picker lists the sites the agent may sell from.
3. New use case `change_delivery` on a confirmed order (address label or collect), allowed until
   the order is on a dispatch run; audited.
4. Attachments: upload (pdf/png/jpg, ≤10 MB), list, download through the existing object store;
   read = order read rights.
5. Product search for order entry: form, strength, location filter, available-only, alternatives
   (same ingredient + strength) flagged — extend the existing search endpoint if it lacks these.
6. Order events endpoint (from `audit_events` for the order, ordered by `seq`).
7. Call ↔ order link for callback orders (callback reason shown); start-outgoing-call from an order.
8. OpenAPI regenerated; `npm run gen:api`; MSW mocks updated; demo/prototype seeds get email and
   WhatsApp orders with provenance.

## Tests

Domain/application unit tests (delivery change rules, attachment limits, salesperson default),
backend e2e (create with provenance, upload/download attachment, change delivery before/after
dispatch, rights), frontend unit tests (row actions per status/rights, stepper mapping), Playwright:
call desk → incoming call → order → confirm → detail; orders table → ⋯ → actions; row click →
detail. Gates: `./scripts/check.sh`, `npm run check`, e2e on mock mode.

## Phases (one PR each, merge commits)

1. Shell + navigation merge + Sales orders table with ⋯ actions + detail redesign (screens 4, 6).
2. Call desk + incoming popup + order entry redesign (screens 1–3, 5).
3. Backend: provenance, attachments, delivery change, search filters, events; wire screens.
4. Seeds, mocks, e2e, docs (TESTING_GUIDE, demo walkthrough).
