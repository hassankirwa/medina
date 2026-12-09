# ADR 0015: Stock reservations

Status: accepted for development (2026-12-08, Hassan with Claude Code). Implements step 1 of the sales slice 2 plan (`plans/pending/sales-orders.md`, Phase 1). Builds on ADR 0012 (stock ledger), ADR 0003 (durable jobs) and ADR 0014 (transfers). Decisions in force: BD-08 (how long stock is held), BD-27 (telesales sell main-warehouse stock).

## Context

A confirmed sales order must keep its stock until it is picked or cancelled, and an order awaiting approval (credit or price exception) must hold its stock for a while without blocking it forever. Two agents confirming at the same moment must never promise the same units, and no other path (an adjustment, a quality hold, a transfer) may take stock that has been promised. Before this step the ledger only knew what is on hand.

## Decisions

### 1. A reservation is a claim, not a movement

Reservations live in their own table, `stock_reservations`, not in the ledger. The ledger stays movements only (ADR 0012): reserving changes no balance and no bucket. A reservation names the selling site, one location, the SKU, one batch, a base quantity, the document line it is for (`source_kind`, `source_id`, `source_line`; `sales_order` now) and its hold (`expires_at`, or none). Its status is `active`, `consumed` (taken in full by its issue), `released` (let go by a person or workflow, with a reason) or `expired` (let go by the expiry job). Only an active reservation holds stock; its open quantity is `base_quantity - consumed_quantity`. A closed reservation is never changed and no reservation is ever deleted.

### 2. What can be reserved

Only the `available` bucket, of batches not expired at the site's local date, at active store locations (never transit). Quarantined, damaged and expired stock is never reserved. A reservation on a batch that has since expired holds nothing (`stock_reserved` and `balance_reserved` leave it out), so the expired stock can be moved to the `expired` bucket; re-allocating such a line is picking's job (slice 3).

### 3. One lock for claiming and taking stock

Every command that claims or takes available stock of a SKU at a site takes the same transaction-scoped advisory lock, `stock_sku:{organization}:{site}:{sku}`:
- reserving (for each SKU, in SKU order), then locking the SKU's available balances at the site in key order (`FOR UPDATE`) and reading what is already claimed on them;
- consuming a reservation;
- every posting with an entry that takes from `available` (`write_entries`: issues, adjustments, bucket moves, transfer dispatch, reversals), in SKU order, before it locks its balance rows.

So a reservation and an issue can never both take the last units, and two reservations are serialized. Positive entries take no lock: adding stock cannot break a claim. Locks are always taken in the same order: every stock lock a command needs first, in SKU order, and only then balance rows, in balance key order (location, SKU, batch), which is the order postings and receipts lock them in. Reserving locks the balances of all its SKUs in one statement in that key order. Receipts take no stock lock, so they never wait for one while holding a row, and no path waits for a stock lock while holding a balance row; these paths therefore do not deadlock each other. (Before 2026-12-09 reserving locked one SKU's balances before the next SKU's stock lock, which a receipt locking rows in key order could turn into a three-way deadlock; found in review.)

Approving the last exception and extending a hold move the reservations' hold and refuse with `HOLD_EXPIRED` unless every unit the order's lines say is reserved is still active. The expiry job does not lock the order, so it can expire the claims between an approver's start and their update; the update then waits for the job, sees fewer active claims, and the command rolls back. Whether a hold has run out is judged on `clock_timestamp()`, not the transaction's start.

### 4. The database re-checks both sides

- Inserting a reservation: `stock_reservations_guard` refuses a transit or inactive location, an expired batch, or a reservation that does not start active and unconsumed; `stock_reservations_within_available` refuses it if the balance's active claims would exceed its `available` quantity.
- Posting: `inventory_entries_reserved` (an `AFTER INSERT` trigger on entries that take from `available`, firing after the balance is updated) refuses an entry that leaves the balance below its active claims (`stock_reserved`, mapped to `STOCK_RESERVED`, 409).
- Updates: only the status, hold, consumed quantity (growing), release fields and version change, and only while active (`stock_reservations_fixed`).

The service gives the clear error first (`STOCK_RESERVED` naming the line, available and reserved quantities); the triggers are the last word for any writer.

### 5. First expiry, first out

`allocate_fefo` (domain) takes a line's base quantity from the candidates whose batch expires first, then by location code, location and batch, never more than each balance's free stock (available less claimed). Lines of one request allocate in turn against the same stock. A line short of free stock is reserved in part; the shortfall is returned (the order decides: backorder or cancel). Nothing is reserved "on its own" when stock arrives (BD-57: staff allocate backorders).

### 6. Holds and expiry (BD-08)

A confirmed order holds until released (`expires_at` null). An order awaiting approval holds for `AWAITING_APPROVAL_HOLD` (4 hours), extendable; a timed hold may end at most 14 days ahead. Each timed hold enqueues a durable job (`inventory.reservations.expire`, `run_after` = the hold's end, deduplicated per source and time). The handler marks every active reservation whose hold has ended as `expired` (one statement; a concurrent extension is waited for and re-checked), audits one event per source as the service actor `medina-worker: reservation expiry`, and succeeds when nothing is due, so retries and duplicate runs are safe. An extension enqueues another run; the earlier run then finds nothing due.

### 7. Available to promise

`available_to_promise = sellable - reserved`, where sellable is the `available` bucket of unexpired batches. Every stock read shows both: search (`SkuStockDto.reserved`, `available_to_promise`; the product's `available_to_promise`), the stock by branch panel and batches (`BucketQuantitiesDto.reserved`, `available_to_promise`), the balances list (`BalanceDto.reserved`, `available_to_promise`), the products list (`reserved`, `available_to_promise` per product and SKU) and the transfer pick list (free stock only, with `reserved`). The product and SKU stock status (out of stock, below reorder) is judged on available to promise.

### 8. Permissions

Reserving, releasing and changing a hold need `sales.order.confirm` at the selling site; consuming needs `inventory.pick` (amended 2026-12-09, below); reading availability needs `inventory.stock.read`. There is no reservation API of its own: sales orders (Phase 2) reserve, release and extend inside their own commands through `reserve_in`, `release_in`, `extend_in`, and picking (slice 3) consumes through `consume_in` in the same transaction as its posting.

## Amendment 2026-12-09: consumed at pick, stock moves to staging (sales slice 3)

This ADR assumed the stock is issued at pick. Plan `sales-delivery` (decision G1) moves the issue to delivery; ADR 0016 has the posting kinds. For reservations:

- **Consumed at pick.** A pick consumes the line's reservation on the batch picked (`consume_in`) and posts a `sales_pick` that moves the stock from the shelf into the site's DISPATCH staging location, in one transaction under the SKU's stock lock. Whatever the line still holds after the pick (a short pick, or a swap to another batch) is released in the same transaction with the reason "Picked on PL-x". A picked line holds nothing; its stock is in staging, owned by the order.
- **Staging and transit are not sellable.** `location_sellable(location)` is false for `transit` and `dispatch` locations. Candidates for reserving, the `stock_reservations_guard` (a new `stock_reservations_not_staged` trigger refuses a claim at staging), the free-stock reads of sales orders, and every available figure (search, stock by branch, products list, balances' available to promise) leave both out. This settles the last consequence below: transit stock no longer shows as free.
- **Swaps.** A picker may take a different batch than the one held. Stock claimed by another order is protected by the ledger check (`STOCK_RESERVED`); a batch expiring later than the one held needs a swap reason (G3).

## Consequences

- Stock promised to a customer cannot be adjusted away, quarantined, transferred or issued to someone else until the order lets it go.
- Every available-reducing posting pays one advisory lock and one indexed sum per entry; receipts pay nothing.
- Stock in a supplying site's transit location still counts in that site's `available` in search (unchanged from ADR 0014); it is never reserved, so available to promise can show it as free until it is received. Separating transit from sellable stock is left for the dispatch slice. (Settled 2026-12-09: transit and staging are left out of every available figure; see the amendment.)
