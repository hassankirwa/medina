# Sales module, slice 3: picking, packing, dispatch, delivery

Status: approved 2026-12-09 ("approved all": G1, G4, G10, G11 as answered and defaults G2, G3, G5–G9, G12, G13 below). Builds on slice 2 (`plans/pending/sales-orders.md`, PR #21).
Designs: `Frontend/assets/Designs/sales-module/` W1, W2, W2p1, W2p2, W3, D1, D2, D3, D4a–d (D4 becomes a
desktop form: the warehouse records proof of delivery, BD-49). Decisions in force: BD-08, BD-15, BD-27,
BD-43, BD-49, BD-56, BD-57, BD-58, ADR 0012, 0014, 0015, `Backend/docs/finance_later.md`.

## The rules being built (recommended; final after the gate)
1. **Order statuses:** Confirmed → Picking → Packed → Dispatched → Delivered, plus Partly delivered and
   Cancelled. Header status follows the lines. Lines gain picked, packed, dispatched, delivered and
   returned quantities (sale units, base units in postings).
2. **Pick lists** (PL-00001) per site, one or more orders, lines grouped by location, the reserved batch
   suggested (FEFO). The picker confirms batch and quantity, swaps the batch with a reason, or marks short.
3. **Stock movement (G1):** pick moves stock from the shelf to the site's `DISPATCH` staging location and
   consumes the reservation; dispatch moves it from staging to transit (vehicle); delivery issues the
   delivered quantity from transit. Failed delivery returns to staging; refused or damaged goes to
   quarantine. Staging and transit never count as available to sell.
4. **Short pick:** follows the line's short choice (backorder by default), releases what was not taken;
   nothing re-reserves on its own (BD-57).
5. **Packing check by a second person (G4):** never the picker, enforced in the database.
6. **Delivery runs** (DR-00001): route, date, vehicle and driver as free text, ordered stops; a run carries
   orders and already-dispatched transfers; dispatching a run is one transaction.
7. **Delivery note:** A4 print page with batch and expiry, signature box, backorder note, no prices.
   Plain style per BD-58 (no Medina name, logo or contacts).
8. **Proof of delivery** recorded by a warehouse operator per stop: delivered (received-by name, scan),
   partly delivered (lines and reason), failed (closed, refused, wrong address).
9. **Credit before finance (G11):** delivered value stays in open orders until a balance upload dated on
   or after the delivery.
10. **Counter hand-over (G10):** a confirmed walk-in or collect order is picked and issued at once by the
    sales clerk; no packing check, no run.

## Phases

### Phase 1: Pick and staging postings (risk first)
Verified when: a pick never takes another order's stock; a swap to an expired or blocked batch is refused;
a short pick releases exactly what it did not take; staging and transit never show as available.

#### Step 1.1: Ledger kinds and staging (Size: M)
- Acceptance criteria: posting kinds `sales_pick`, `sales_dispatch` (moves within a site), `sales_delivery`
  (issue from transit), `delivery_return`; location type `dispatch` made on first use; search and
  availability exclude staging and transit.
- Verification command: `cd Backend; set -a; . ./.env; ./scripts/check.sh`
- Files likely touched: kinds migration (separate file, like `20261209000001_transfer_posting_kinds.sql`),
  `migrations/…_sales_fulfilment.sql`, `crates/domain/src/inventory/mod.rs`,
  `crates/application/src/inventory.rs`, `crates/infrastructure/src/postgres/inventory.rs`, `postgres/search.rs`
- Test seams: DB tests per kind; raw insert against the deferred postings trigger
- Blocked by: gate

#### Step 1.2: Pick service (Size: M)
- Acceptance criteria: each pick line consumes its reservation then posts `sales_pick` in one transaction
  under the stock lock; a swap releases, reserves and consumes the picked batch (reason when not FEFO);
  short pick releases the rest and backorders or cancels; Idempotency-Key on every command.
- Verification command: as 1.1
- Files likely touched: `crates/domain/src/sales/fulfilment.rs`, `crates/application/src/fulfilment.rs`,
  ports, `postgres/fulfilment.rs`, `postgres/reservations.rs`
- Test seams: concurrent pick vs reserve; swap onto another order's claim (`STOCK_RESERVED`); expired
  batch; property test on line quantities
- Blocked by: 1.1

### Phase 2: Packing, runs, dispatch, delivery backend
Verified when: four eyes on packing holds in the database; a run dispatches atomically; delivered,
partly delivered and failed each leave ledger, line quantities and credit consistent.

#### Step 2.1: Packing and board (Size: S)
- Acceptance criteria: pack check (counts, cartons, note, send back), packer ≠ picker; board counts by
  stage, route, date; Ready list.
- Verification command: `./scripts/check.sh && ./scripts/openapi.sh`
- Files likely touched: fulfilment files, `crates/api/src/routes/fulfilment.rs`, DTOs
- Test seams: application tests; API e2e
- Blocked by: 1.2

#### Step 2.2: Delivery runs and dispatch (Size: M)
- Acceptance criteria: runs (create, stops, reorder, version); dispatch posts `sales_dispatch` for every
  order in one transaction; transfers join only once dispatched by their own command; delivery note read
  model.
- Verification command: as 2.1
- Files likely touched: `migrations/…_delivery_runs.sql`, `postgres/delivery_runs.rs`, `postgres/transfers.rs`
- Test seams: atomic rollback test (one stop fails, nothing posts)
- Blocked by: 2.1

#### Step 2.3: Proof of delivery and returns (Size: M)
- Acceptance criteria: stop outcomes with reasons, scan stored in Postgres (5 MB, JPEG/PDF); delivered
  posts `sales_delivery`; undelivered goes to staging or quarantine; `customer_open_orders` per rule 9.
- Verification command: as 2.1
- Files likely touched: `postgres/delivery_runs.rs`, `postgres/credit.rs`, SQL `customer_open_orders`
- Test seams: one test per outcome; credit test with a balance as-of date
- Blocked by: 2.2

#### Step 2.4: Counter hand-over (Size: S)
- Acceptance criteria: walk-in and collect orders picked and issued from the shelf in one command
  (`inventory.issue.post`).
- Verification command: as 2.1
- Files likely touched: `crates/application/src/fulfilment.rs`
- Test seams: API e2e
- Blocked by: 1.2

### Phase 3: Screens
#### Step 3.1: Warehouse (Size: M)
- Acceptance criteria: W1 board, W2 pick list desktop and phone (scan as a text field), W3 packing.
- Verification command: `npm run gen:api && npm run check`; Playwright `warehouse.spec.ts`
- Files likely touched: `Frontend/src/features/warehouse/*`, `src/mocks/warehouse.ts`
- Blocked by: 2.1

#### Step 3.2: Dispatch (Size: M)
- Acceptance criteria: D1 ready, D2 run, D3 delivery note (branded and plain, reusing the order print
  page), D4 proof-of-delivery form; O4 tracker and picked / dispatched columns.
- Verification command: as 3.1; Playwright `dispatch.spec.ts`
- Files likely touched: `Frontend/src/features/dispatch/*`
- Blocked by: 2.3, 3.1

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Credit for ledger customers (integration) | Delivered value stays in open orders until invoiced when the balance comes from the finance ledger | Implementation choice 2026-12-10; a ledger customer has no recorded balance to cover a delivery; finance phase 7 replaces it |
| Reservation end | Consumed at pick (BD-08 "until picked") | Staging is not sellable, so no claim is needed after the pick |
| Batch swap | Release, reserve, consume in one transaction | A reservation is exact to location and batch |
| Drivers and vehicles | Free text | BD-49: no driver sign-in |
| Permissions | Existing `inventory.pick`, `inventory.dispatch.post`, `inventory.issue.post`, `transfers.dispatch` | Held by the warehouse operator and sales clerk already |
| Where stock leaves (G1) | Pick → staging, dispatch → transit, delivery → issue | Product owner 2026-12-09; supersedes ADR 0015's assumption of issue at pick |
| Packing check (G4) | Always a second person, never the picker; head of branch overrides in a one-person branch | Product owner 2026-12-09 |
| Short pick (G2) | Follows the line's short choice (backorder default), reason from a list, supervisor told in My Tasks | Product owner approved default 2026-12-09 |
| Batch swap rule (G3) | Any eligible batch not claimed by another order; reason when not FEFO | Product owner approved default 2026-12-09 |
| Dispatch (G5) | Only packed orders join a run; backordered remainder ships later as its own pick | Product owner approved default 2026-12-09 |
| Transfers on runs (G6) | Transfer dispatched by its own command first; run records vehicle and stop; branch still receives | Product owner approved default 2026-12-09 |
| POD (G7) | Warehouse operator records after the driver returns, desktop form (BD-49) | Product owner approved default 2026-12-09 |
| Failed goods (G8) | Failed → staging, order re-sent or cancelled by sales; refused or damaged → quarantine | Product owner approved default 2026-12-09 |
| Delivery note (G9) | Batch and expiry, signature box, backorder note, no prices; Plain variant per BD-58 | Product owner approved default 2026-12-09 |
| Scans (G12) | Postgres bytea, 5 MB, JPEG or PDF | Product owner approved default 2026-12-09 |
| Forgotten runs (G13) | No outcome within 24 h → My Tasks for head of branch | Product owner approved default 2026-12-09 |
| Counter hand-over (G10) | Walk-in and collect orders picked and issued at once by the sales clerk | Product owner 2026-12-09 |
| Credit after delivery (G11) | Delivered value stays in open orders until a balance upload dated on or after delivery | Product owner 2026-12-09 |
| Cancelling picked stock | Staged and packed units go back to the shelf they were picked from (`pick_return`; expired batches to `expired`); in-transit units cannot be cancelled | Implementation choice 2026-12-09 (not a product-owner decision): staged stock with no order would be unsellable and unowned |
| Hand-over postings | Shelf → staging → transit → out (`sales_pick`, `sales_dispatch`, `sales_delivery`) in one transaction, base units | Implementation choice 2026-12-09: keeps one ledger path for every sale and avoids `issue`'s sale-unit rule |
| Refused or damaged at delivery | Quarantine at the location picked from, out of the order (cancelled with a reason); expired on the road → `expired` | Implementation of G8 |
| Order status after confirmation | Follows the lines (`sales_order_progress`); `delivered` once nothing is left and something was delivered | Implementation choice 2026-12-09 |
| Packed collect orders | A collect order the warehouse picked is handed over once packed (staging → transit → out); while only staged it waits for the packing check | Implementation choice 2026-12-09 (review fix): picked collect orders had no way out |
| Cancelled order on a planned run | Cancelling an order's last packed units removes its pending stop from a planned run (audited `delivery.run.stop_removed`, run version unchanged to keep the run-before-order lock order); an emptied run cannot be dispatched | Implementation choice 2026-12-09 (review fix) |
| Cancelling a run | A planned run can be cancelled with a reason (status `cancelled`); its stops are released and its orders stay packed | Implementation choice 2026-12-09 (review fix) |
| Delivery date | Not before the site-local date the run left, not after tomorrow; default is the later of run date and dispatch date | Implementation choice 2026-12-09 (review fix): keeps G11 from being bypassed by a backdated delivery |
| Pack override in the database | The trigger honours an override only from an active member holding `sales.order.approve_exception` with the site granted | Implementation choice 2026-12-09 (review fix) |


## Not yet specified
- Customer returns after delivery and credit notes: need finance.
- A batch that expires on the truck: proposed it still issues if valid at dispatch.
- Barcode formats (GS1) for batch scanning; a vehicles table; branch-to-branch transfers on runs.

## Always / Never
- Always: every movement through the one posting function; one Idempotency-Key per intent; exact
  decimals; Plain style on delivery notes; stock locks first in SKU order, then balance rows.
- Never: invoices or payments, a driver login, automatic backorder allocation, issuing without consuming
  the reservation, editing a posted entry.

## Progress
| Phase | Status |
| --- | --- |
| 1 Pick and staging | done 2026-12-09 (steps 1.1, 1.2; see notes below) |
| 2 Packing, runs, dispatch, delivery | done 2026-12-09 (steps 2.1–2.4 and the two phase 1 gaps; see notes below) |
| 3 Screens | done 2026-12-09 (steps 3.1, 3.2; see notes below) |

### Phase 1 notes (2026-12-09)
- Step 1.1: migrations `20261212000006_fulfilment_kinds.sql` (enum values) and `20261212000007_sales_fulfilment.sql`. Posting kinds `sales_pick`, `sales_dispatch`, `sales_delivery`, `delivery_return`, with their rules in the deferred `inventory_postings_rules`. Location type `dispatch`, one per site, made on first pick. `location_sellable()` leaves staging and transit out of every available figure. No claim can be made at staging. ADR 0016 is new, and ADR 0015 is amended (consumed at pick).
- Step 1.2: pick lists (`PL-00001`) with lines, and order line `picked_quantity`; the order status becomes `picking`. Routes: `GET/POST /pick-lists`, `GET /pick-lists/{id}`, `POST /pick-lists/{id}/lines/{n}/pick` (takes, short reason, swap reason) and `POST .../short` (nothing found), all with an Idempotency-Key. Permission `inventory.pick`; no grant changed.
- Tests: e2e `fulfilment.rs` has 5 tests (pick and staging, short pick, swap and `STOCK_RESERVED`, expired batch, pick racing a reservation). `ledger_schema.rs` has a per-kind rules test. Domain tests include a randomised property test on the line split.
- Deviations:
  - A swap does not reserve the swapped batch before consuming it. Under the SKU's stock lock it posts directly, and the ledger's reserved check protects other orders, so the effect is the same.
  - There is no separate swap route: a swap is a pick from a batch the line does not hold.
  - The My Tasks short-pick notice for supervisors is not built. The short reason and note are recorded on the pick line and in the audit.
  - An order line on an open list cannot be allocated or cancelled. An order with picked stock cannot be cancelled as a whole until phase 2 returns staged stock.
  - Cost averaging still counts staged stock.

### Phase 2 notes (2026-12-09)
- Migrations `20261212000008_delivery_kinds.sql` (enum values) and `20261212000009_sales_delivery.sql`: posting kind `pick_return` and its rule, `delivery_return` may also land in `expired`; order statuses `packed`, `dispatched`, `partly_delivered`, `delivered` driven by `sales_order_progress`; line stage columns and `sales_order_stock`; `sales_order_packs` with the four-eyes trigger; `delivery_runs` (DR-00001) and `delivery_run_stops` (scan bytea); `sales_deliveries`; `customer_open_orders_except`.
- Step 2.1: `GET /warehouse/orders/{id}`, `POST /warehouse/orders/{id}/pack`, `POST .../send-back`, `GET /warehouse/board?site_id&date`, `GET /warehouse/ready?site_id`.
- Step 2.2: `GET/POST /delivery-runs`, `GET/PUT /delivery-runs/{id}`, `POST /delivery-runs/{id}/dispatch`, `GET /warehouse/orders/{id}/delivery-note` (Plain hides organization and site).
- Step 2.3: `POST /delivery-runs/{id}/stops/{n}/outcome`, `PUT/GET /delivery-runs/{id}/stops/{n}/scan`; `customer_open_orders` per G11; My Tasks `delivery_run` (G13) as a query, no job.
- Step 2.4: `POST /warehouse/orders/{id}/hand-over` (collect orders only).
- Phase 1 gaps closed: My Tasks `short_pick` notice (G2); cancelling a picked or packed order or line returns the stock to the shelf (ADR 0016 section 6).
- Tests: e2e `delivery.rs` (5: packing four eyes, send back and head override; run dispatch rollback after a cancel, delivered and failed stops, credit until a balance dated on the delivery day, plain delivery note, audit by seq; partial delivery with refused and damaged and refused outright; hand-over and replay; short-pick and open-run notices); `fulfilment.rs` cancel of picked stock now returns it.
- Deviations:
  - Packing needs every staged line counted in one check; a partial pack is not offered.
  - Hand-over is refused once anything of the order was picked (use cancel, or the warehouse flow).
  - The scan PUT takes no Idempotency-Key: it replaces the stop's file in place.
  - A transfer stop's outcome posts nothing; the receiving branch still receives the transfer.

### Phase 3 notes (2026-12-09)
- Step 3.1, Warehouse screens:
  - W1 board at `/warehouse?site&date`: stage tiles, counts by route, orders to pick with a "Make a pick list" action, and the pick lists.
  - W2/W2p pick list at `/warehouse/pick-lists/{id}`: phone-first line cards. The lot is scanned as a text field. "Nothing found" records a short with a reason. A swap reason is asked for when the batch expires later.
  - W3 packing check at `/warehouse/orders/{id}/pack`: counts per line, cartons, send back with a reason, and a head-of-branch override reason.
  - O4: the tracker steps from Picked to Delivered, plus Picked, Dispatched and Delivered columns once anything is picked. It also gets a "Hand over at the counter" button for a confirmed collect order with nothing picked (`inventory.issue.post`), and a delivery-note link.
  - Workspace: the Warehouse tile opens `/warehouse`, the Dispatch tile opens `/dispatch`, and `/m/warehouse` and `/m/dispatch` redirect.
  - My Tasks: `delivery_run` links to the run, and `short_pick` links to the order.
- Step 3.2, Dispatch screens:
  - D1 Ready at `/dispatch?site`: packed orders grouped by route, with a "plan a run" form (date, vehicle, driver).
  - Runs list at `/dispatch/runs?site&status`.
  - D2/D4 run at `/dispatch/runs/{id}`:
    - dispatch, and a per-stop outcome form recorded at a desk (BD-49): delivered, partly delivered per line, or not delivered with a reason;
    - the signed note uploaded as a PDF or JPEG of at most 5 MB, checked in the browser before sending, with a download.
  - D3 delivery note at `/warehouse/orders/{id}/delivery-note`: batch and expiry, a signature box and what follows on back order, no prices. A Plain customer's note leaves out the seller.
- Backend:
  - New endpoint `GET /warehouse/to-pick?site_id`. Without it a warehouse operator could not list the orders to pick, because the sales-order list needs order or pricing permissions and carries prices.
  - Two more e2e tests in `delivery.rs`: scan upload and download (size, type, replace, 404), and board counts by route and by date.
- Mocks: `src/mocks/warehouse.ts` and `src/mocks/dispatch.ts` cover every endpoint. They seed SO-00031 delivered on DR-00001, SO-00032 packed for Neema Mini Mart (Plain), SO-00033 on the road on DR-00002 (overdue), and SO-00034 picked one box short by a synthetic picker.
- Tests:
  - Playwright `warehouse.spec.ts` (2 tests) and `dispatch.spec.ts` (2 tests), each on phone, tablet and desktop.
  - The sales-orders, sales-orders-approval, my-tasks and workspace specs were rerun and pass.
  - Unit tests for the warehouse helpers and the O4 steps.
- Deviations:
  - The O4 steps after Confirmed show no time, because the order carries no pick, pack or dispatch timestamps.
  - A lot that is scanned but not held is looked up among the site's available batches (`/stock/batches`). There is no barcode decoding; the scan is a text field.
  - A planned run's stops are not edited on screen. `PUT /delivery-runs/{id}` is wired in the API layer only.
  - Steps 3.1 and 3.2 share the router, API hooks and mocks, so the screens are one commit. The backend additions are a separate commit.
