# ADR 0016: Sales fulfilment postings and dispatch staging

Status: accepted for development (2026-12-09, Hassan with Claude Code). Implements Phase 1 of the sales slice 3 plan (`plans/pending/sales-delivery.md`, decisions G1 to G3). Builds on ADR 0012 (stock ledger), ADR 0014 (transfers and transit) and ADR 0015 (reservations, amended the same day).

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
| `delivery_return` | Return from the road (phase 2) | Takes stock out of transit and puts it back in staging as `available`, or in a store location as `quarantine` or `damaged`. |

Pick, dispatch and return keep the quantity of each SKU and batch. The deferred trigger `inventory_postings_rules` holds these rules for any writer. It also holds that no receipt, issue, bucket move or transfer posting touches a staging location; only fulfilment postings and adjustments do. None of the four kinds can be reversed: they are settled through their order (picking, cancelling, returns), as transfer postings are through their transfer. The posting service gives each kind its permission: `sales_pick` needs `inventory.pick`, the other three need `inventory.dispatch.post`.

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

An order line on an open list cannot be allocated or cancelled. Once any of its stock is picked, the order cannot be cancelled as a whole, because the picked stock is in staging and returning it is phase 2. A line that was never picked can still be cancelled.

## Consequences

- Stock on hand is the shelf plus staging plus transit. Stock available to sell is the shelf only.
- Phase 2 adds packing, dispatch, delivery and returns on the posting kinds above, with no change to the ledger rules.
- Staged stock still counts in branch cost averaging. This is correct, because it is still the branch's stock.
