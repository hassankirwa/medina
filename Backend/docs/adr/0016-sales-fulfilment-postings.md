# ADR 0016: Sales fulfilment postings and dispatch staging

Status: accepted for development (2026-12-09, Hassan with Claude Code). Implements Phases 1 and 2 of the sales slice 3 plan (`plans/pending/sales-delivery.md`, decisions G1 to G13; phase 2 sections 6 to 11 added the same day). Builds on ADR 0012 (stock ledger), ADR 0014 (transfers and transit) and ADR 0015 (reservations, amended the same day).

## Context

Picking, packing, dispatch and delivery of sales orders all move stock. A customer is not billed until the goods are delivered, and goods can come back from the van. Stock must stay on the books until delivery. While it is picked, packed or on the road, it must not be counted as stock that can be sold.

## Decisions

### 1. Stock leaves the ledger at delivery (G1)

Each step that moves stock has its own posting kind. Each posting is at the selling site:

| Kind | Step | Entries |
|---|---|---|
| `sales_pick` | Pick | Negative entries take `available` stock from a store location. Positive entries put the same quantity into the site's DISPATCH staging, as `available`. |
| `sales_dispatch` | Dispatch (phase 2) | Moves `available` stock from staging into the site's transit location. |
| `sales_delivery` | Delivery (phase 2) | Issues `available` stock from transit. This is the only step where stock leaves the ledger. |
| `delivery_return` | Return from the road (phase 2) | Takes stock out of transit and puts it back in staging as `available`, or in a store location as `quarantine`, `damaged` or `expired`. |
| `pick_return` | Picked stock cancelled (phase 2) | Takes `available` stock out of staging and puts it back in a store location as `available` (or `expired` when the batch has expired). |

Pick, dispatch and return keep the quantity of each SKU and batch. The deferred trigger `inventory_postings_rules` holds these rules for any writer. It also holds that no receipt, issue, bucket move or transfer posting touches a staging location; only fulfilment postings and adjustments do. None of these kinds can be reversed: they are settled through their order (picking, cancelling, returns), as transfer postings are through their transfer. The posting service gives each kind its permission: `sales_pick` and `pick_return` need `inventory.pick`; the other three need `inventory.dispatch.post`.

### 2. One DISPATCH staging location per site

`location_type` gains `dispatch`. Each site has at most one dispatch location (unique index `locations_one_dispatch_per_site`). The first pick at a site creates it as `{BRANCH}.DISPATCH`, "Dispatch staging", in the same way transit is created on the first transfer. Goods are never received there, it is not a transfer receiving location, and nothing is reserved there.

### 3. Staging and transit are not sellable

`location_sellable(location)` is false for `transit` and `dispatch`. Every figure for available stock and available to promise leaves both out: search, stock by branch, products, balances, and the free stock that orders reserve from. Staged and transit stock still counts in on hand. It also still counts in the branch's stock value for cost averaging.

### 4. Pick lists

A pick list (`PL-00001`, numbered per organization) is for one site. It covers one to 50 confirmed orders of that site. It takes each order line that still has stock reserved and is not already on an open list. Lines are sorted by the first location they are held at, then by order. Creating a list sets each order to `picking`.

Each list line is settled once, as `picked` or `short`:

- **Picking.** The picker records one or more takes (location, batch, quantity in the order unit). In one transaction, the pick:
  - consumes the line's claims on those batches;
  - releases the rest of what the line holds;
  - posts one `sales_pick`;
  - updates the order line's `picked_quantity`.
- **A short pick (G2)** follows the order line's "if short". A backorder keeps the shortfall as backordered. A cancel cancels it with the reason "Short at picking (…)". The picker gives a reason from a fixed list (`not_found`, `damaged`, `expired`, `count_short`, `other`), with a note required for `other`.
- **A swap (G3)** is a take from a batch the line does not hold. If any swapped batch expires later than the earliest batch held, the pick needs a swap reason. Stock that another order holds is refused by the ledger with `STOCK_RESERVED`.

An open list changes only as its lines are picked: its version goes up with each pick, and it completes when its last line is settled.

### 5. Orders while picking

An order line on an open list cannot be allocated or cancelled until its pick is recorded. Each order line keeps how much of what was picked is staged, packed, in transit and delivered (staged + packed + in transit + delivered = picked), and `sales_order_stock` keeps the same per batch and per store location it was picked from, in base units. After confirmation the order's status follows its lines (`sales_order_progress`): `dispatched` while anything is on the road, else `packed`, else `picking`, else `confirmed` (or `partly_delivered` once something was delivered and more is still to send), and finally `delivered` (something delivered, nothing left) or `cancelled` (nothing delivered, nothing left). Phase 1's rule that a picked order could not be cancelled is replaced by section 6.

### 6. Cancelling picked stock (implementation choice, 2026-12-09)

Cancelling an order, or a line, puts its staged and packed units back on the shelf they were picked from with one `pick_return` posting (an expired batch to that location's `expired` bucket). The line's picked quantity goes down and its cancelled quantity up by those units. Units in transit cannot be cancelled: the whole order is refused until the stop's outcome is recorded; a line cancel leaves them alone. An order with something delivered is `delivered` once nothing is left. Chosen over "stays staged for a re-pick" because staged stock that belongs to no order would be unsellable and unowned.

### 7. Packing check (G4)

Picked (staged) units are counted line by line by someone who did not pick any of them since the order's last check; every count must equal what is staged, else the check is refused and the packer sends it back with a reason (recorded, nothing moves). A passed check records cartons and a note and turns staged units into packed. `sales_order_packs` is append-only and its trigger refuses a packer who picked, unless a head of branch (`sales.order.approve_exception` at the site) gives an override reason; the API checks the same first. Packing needs `inventory.pick` (or the head's right). Nothing is posted: packed stock stays in staging.

### 8. Delivery runs and dispatch (G5, G6)

A run (`DR-00001`) at one site has a route (optional), a date, vehicle and driver as free text, a note and 1 to 200 ordered stops. A stop is a delivery order with packed units, or a transfer from the site already dispatched by its own command (the run records it; the branch still receives it). An order or transfer waits on at most one run's pending stop. A planned run can be replaced whole at its version. Dispatch locks the run, its orders in id order, then each SKU's stock in SKU order, re-checks every stop, and posts one `sales_dispatch` per order stop (all of the order's packed units, staging to transit); any stop no longer valid refuses the whole dispatch and nothing is posted.

### 9. Proof of delivery (G7, G8, G11, G12)

Each stop's outcome is recorded once, after the driver is back, by `inventory.dispatch.post` at the site:

- **delivered**: everything on the road for the order is issued from transit (`sales_delivery`, source the stop);
- **partly delivered** (received by and a reason): per line, units delivered, refused and damaged; the rest comes back;
- **failed** (closed, refused, wrong address, other with a reason): nothing delivered; everything comes back, or for `refused` everything is refused.

Returned units go back to staging as packed, so the order is Ready again for sales to re-send or cancel. Refused and damaged units go to quarantine at the location they were picked from, for a quality decision (G8), and leave the order (cancelled with "Refused at delivery" or "Damaged at delivery"); a batch that expired on the road goes to `expired` there and leaves the order too. One `delivery_return` posting per stop carries all of it. Batches are split per line by earliest expiry. Delivered quantities are written to `sales_deliveries` with the delivery date; `customer_open_orders` counts delivered value until a customer balance dated on or after that date is recorded (G11). The signed note or a photo (JPEG or PDF, 5 MiB) is kept on the stop in Postgres (G12). The run completes with its last outcome. A transfer stop is delivered or failed; nothing posts (the branch receives).

### 10. Counter hand-over (G10)

A collect order with stock held and nothing picked is handed over by `inventory.issue.post` at the site (sales clerks hold it): the held claims are consumed and the stock goes shelf → staging → transit → out in one transaction (`sales_pick`, `sales_dispatch`, `sales_delivery`, sources `hand_over_*`), so the ledger rules and units stay those of a delivery. The lines are delivered with the site's date.

### 11. Notices in My Tasks (G2, G13)

Two task types read from the tables, with nothing to decide: `short_pick` (order lines picked short in the last three days, for `pricing.override` at the selling site: sales supervisors and heads of branch) and `delivery_run` (runs dispatched over 24 hours ago with a stop still pending, for `sales.order.approve_exception` at the run's site: the head of branch). No job is needed.

### 12. Review fixes (implementation choices, 2026-12-09)
- **Packed collect orders:** a collect order the warehouse picked and packed is handed over
  from staging (staging → transit → out, the same three kinds as the counter hand-over). Staged
  but unchecked units wait for the packing check.
- **Cancelled orders and planned runs:** cancelling an order's last packed units deletes its
  pending stop from a planned run (audited as `delivery.run.stop_removed`). The run row is not
  locked or re-versioned, keeping the lock order run → orders; dispatch re-reads its stops under
  its own lock and refuses a run with no stops. A planned run can be cancelled with a reason
  (`cancelled`, migrations `20261212000010`/`11`), releasing its stops.
- **Delivery date:** an outcome's `delivered_on` is never before the site-local date the run
  left, so a backdated delivery cannot fall under an older balance (G11).
- **Idempotency:** the outcome use case checks the run's state only after the key is claimed, so
  a retried last outcome replays.
- **Packing override in the database:** `guard_sales_order_pack` (migration `20261212000012`)
  honours an override reason only from an active member holding
  `sales.order.approve_exception` with the order's site granted.
- **Lists:** pick lists and runs are filtered to readable sites in SQL before the limit;
  orders to pick include dispatched orders with newly reserved lines.

## Consequences

- Stock on hand is the shelf plus staging plus transit. Stock available to sell is the shelf only.
- Phase 2 added packing, dispatch, delivery and returns on the posting kinds above; the only rule changes are the new `pick_return` kind and `expired` as a return bucket.
- Staged stock still counts in branch cost averaging. This is correct, because it is still the branch's stock.

## Integration with the sales stack (2026-12-10)

Credit with the ledger (integration of the sales stack and finance, 2026-12-10, migration `20261220000011_open_orders_ledger.sql`): used = balance (from the ledger for a customer with receivable entries, else the latest recorded balance) + `customer_open_orders`. For a ledger customer no recorded balance covers a delivery, so delivered value stays in open orders until it is invoiced; finance phase 7 (invoices from deliveries) replaces this with the invoice. Recorded customers keep G11.
