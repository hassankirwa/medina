# Stock planning design: branch buffers, restocking and central purchasing

Status: accepted by the product owner (2026-11-16). Decision record: [ADR 0008](adr/0008-replenishment-planning.md).
Inputs: [planning notes](../../KB/Medina_Replenishment_Planning_Notes.md) (Sam's current rules and the proposed structure), Agent Instructions §13, PRD increments 9–10, [ADR 0006](adr/0006-branch-offline-lan-operation.md) (sites and sync), [ADR 0007](adr/0007-governed-settings-and-approvals.md) (settings and approvals).

All figures in this document are illustrative. Real values are governed settings approved by Medina.

---

## 1. How stock flows

```
Suppliers ──purchase orders──▶ MAIN WAREHOUSE ──transfers on routes──▶ BRANCHES ──sales──▶ customers
                                    │                                       │
                                    └──── direct customer sales             └──── requests stock from main
```

- **Branches** never buy from suppliers. They request stock from main.
- **Main** supplies branches from its own stock and buys from suppliers for the whole network.
- **Planning runs at the cloud hub** over data synced from every site. A site whose sync is behind gets its suggestions marked *stale*.
- **The system only proposes.** People approve, and approval creates a draft transfer or purchase order. Nothing is dispatched, ordered or sent to a supplier automatically.

## 2. The three numbers: per product, per site

Every exact product (brand, strength, form and pack kept distinct) at every site, main included, has:

| Number | Meaning | Formula |
| --- | --- | --- |
| **Average daily sales (ADS)** | How fast it really sells to customers | see §3 |
| **Minimum** (reorder point) | Below this, stock may run out before a delivery can arrive | `ADS × (lead time days + safety days)` |
| **Maximum** (target) | Fill up to this when restocking | `ADS × (lead time days + review interval days + safety days)` |

| Term | Branch | Main warehouse |
| --- | --- | --- |
| Lead time | Request → goods on the branch shelf (transfer lead time, per route) | Purchase order → goods released for sale (per supplier) |
| Review interval | Days between scheduled deliveries on the branch's route (e.g. Mon/Thu ≈ 3.5 days) | Purchasing cycle (e.g. weekly = 7 days) |
| Safety days | **The buffer.** Days of extra cover for demand or delivery variation, set per product group (§7) | Same idea, larger, because supplier lead times vary more |

All quantities are in the product's **base unit**, displayed in packs, and rounded per §6. The numbers are recalculated **weekly** and stored as a dated, explainable record. They are never silently overwritten.

## 3. Measuring real demand (ADS)

```
ADS = (customer sales − customer returns over the window) ÷ in-stock days in the window
```

- **Window:** 60 days by default (setting; 30/60/90 offered).
- **Only customer sales count.** Transfers between sites are **never** demand; counting them would count the same stock twice.
- **Out-of-stock days are excluded.** A day when the product had no available stock at that site doesn't count, so stockouts don't drag the figure down. These days come from the stock ledger history (increment 3).
- **Lost demand is recorded.** Staff record "customer asked, we didn't have it" from increment 5. It is shown beside ADS and flags the product as *demand possibly understated*. It is not added to ADS automatically until the data proves reliable.
- **Exceptional orders are excluded.** A one-off bulk order flagged by staff (or above a size threshold, as a setting) is removed so it doesn't inflate recurring demand.
- **Too little history** (fewer than 14 in-stock days in the window, or a new product or branch): use a **manually approved** minimum and maximum until enough history exists.
- **History from the current system (BD-30).** Medina has run on its current system for about 10 years. Planning will import its dated transaction history rather than the summary report:
  - **Sales lines** (date, branch, item code, quantity, unit, customer) → ADS per site, out-of-stock patterns, and **seasonality** across years.
  - **Customer returns** → net demand.
  - **Transfers** (request, dispatch and receipt dates) → **transfer lead times** per route, which replace the BD-10 estimates. Transfers are kept separate so they never count as demand.
  - **Purchase orders and receipts** (order date, receipt date, quantity, supplier) → **supplier lead times** and their variability, which replace the BD-11 estimates, and supplier reliability.
  - **Stock balances over time** where available → out-of-stock days. Where not available, stockouts are inferred from runs of zero sales on normally moving items and flagged as inferred.

  History is loaded through the same staging-and-review pipeline as the catalogue import (increment 2): raw rows kept with provenance, item codes mapped to approved SKUs and units, and unmapped or ambiguous rows queued for review, never guessed. ADS uses the recent window (default 60 days, tested against 90/180/365); older years drive seasonal adjustments only. The summary profit-analysis report is superseded for planning; **missing sales are never treated as zero**.

## 4. Branch restocking

### 4.1 Stock position (what the branch effectively has)

```
branch position = available-to-promise + confirmed incoming transfers − unreserved approved backorders
```

- **Available-to-promise** = sellable stock minus active reservations. Reservations are already subtracted here, so they must **not** be subtracted again.
- **Not counted:** quarantined, damaged and expired stock, and batches past the usable-expiry cutoff (§8).
- **Incoming transfers:** approved or dispatched to this branch and due before the next review; each counted once.

### 4.2 Scheduled restock (normal case)

On each **route-planning day** (e.g. the day before the Monday and Thursday runs), for every product at the branch:

```
requirement = maximum − branch position
if requirement ≥ one dispatch pack → suggest it (rounded per §6); otherwise suggest nothing
```

### 4.3 Urgent restock (between routes)

Checked **daily**:

```
if branch position < minimum → URGENT: add to the next vehicle or request a special run
```

### 4.4 The branch request

1. **Suggestion:** the system prepares the list, with an explanation per line (§10).
2. **Review:** the branch manager or planner reviews and adjusts it, with a reason when changing a quantity, then submits it to main as a **branch request**.
3. **Approval at main:** main approves and allocates (§5.4). Approved quantities reserve main's stock.
4. **Dispatch:** main picks and dispatches, recording batch and expiry. Stock moves to **in transit**.
5. **Receipt:** the branch confirms what arrived. Shortages and damage are recorded as discrepancies. Stock becomes available at the branch **only after receipt**.

Requested, approved, dispatched and received quantities stay separate on every line.

## 5. Main warehouse purchasing

### 5.1 Main's demand

```
main ADS = Σ (ADS of every branch for this product) + main's own direct customer ADS
```

Main's demand is the **forecast of what branches will pull** plus its direct sales. Historical transfers to branches are not added again; that would count branch demand twice.

### 5.2 Main's stock position

```
main position = main available-to-promise + confirmed supplier orders due within the horizon − unreserved approved backorders
```

Approved branch transfers already reserve main stock, so they are inside available-to-promise and are not subtracted again.

### 5.3 Purchase suggestion (weekly, or per supplier cycle)

```
requirement = main maximum − main position
if requirement > 0 → suggest a purchase, rounded up to the supplier's pack and minimum order (§6)
```

The suggestion names the preferred supplier, the lead time used, and the **latest order date**: the last day an order still arrives before main would fall below its minimum.

### 5.4 Allocation when main is short

If approved branch needs exceed main's available stock:

1. **Fewest days of cover first:** allocate to the branch whose stock would last the fewest days.
2. **Ties:** broken by route order, then branch code (deterministic).
3. **Remainder:** the unmet quantity stays visible as a **shortage** on the branch request and feeds the purchasing plan.

The priority rule is a governed setting.

### 5.5 Weekly projection (looking ahead)

For each product, main sees the next 8 weeks:

| Week | Opening | + Supplier receipts due | − Branch dispatches expected | − Direct sales expected | = Closing | Action |
| --- | --- | --- | --- | --- | --- | --- |

A week whose closing stock falls below main's minimum shows the shortage and the latest order date, even if today's stock looks fine.

### 5.6 Before buying or returning, check transfers

Order of actions for any product:
1. **Excess at one branch, need at another:** suggest a **branch-to-branch transfer** (via main or direct, as the route allows).
2. **Need across the business:** suggest a **purchase**.
3. **Excess across the business:** suggest a **supplier return review**, subject to return terms (BD-11).

## 6. Rounding to packs

- **Base units:** quantities are calculated in base units and converted to the dispatch or purchase unit (pack, carton) using the approved conversion.
- **Transfers:** round to the nearest whole dispatch pack, never above `maximum + one pack`. Lines below one pack are dropped.
- **Purchases:** round **up** to the supplier's pack multiple and minimum order quantity.
- **Visible:** the unrounded requirement is always shown beside the rounded quantity.

## 7. Buffers and starting values (governed settings)

Products get a **planning group** (initially set by hand; later suggested from sales value and frequency). Starting values to tune:

| Planning group | Branch safety days | Branch max cover | Main safety days | Main max cover |
| --- | --- | --- | --- | --- |
| **Must never run out** (fast movers, essentials) | 5–7 | ~14 days | 7–10 | ~30 days |
| **Normal** | 3–5 | ~14 days | 7 | ~30 days |
| **Slow movers** | must-stock minimum only | 1–2 packs | 14 | ~45 days |

- **Must-stock floor:** an item on a branch's must-stock list has a minimum of at least one pack, whatever its sales.
- **Slow movers** are held centrally and sent to branches on request rather than kept at every branch.
- **Overrides:** any value can be overridden per product, branch or route. Every change is a change request with a comment and approval (ADR 0007), and each run records the policy versions it used.

**Sam's current rule maps onto this.** "Buy when below a week of cover, fill to a month" is a main-warehouse policy of minimum ≈ 7 days and maximum ≈ 30 days, without lead time or incoming stock. It becomes the initial **main** setting. Branches use smaller covers because they are restocked twice a week.

## 8. Medicine-specific rules

- **Expiry cap:** never send a branch more of a batch than it can sell before the batch's usable cutoff:
  `max for batch = ADS × (days until expiry − minimum remaining shelf days)`.
  Minimum remaining shelf life is a setting (BD-09).
- **Earliest expiry first (FEFO):** allocation picks earlier-expiring eligible batches first, and short-dated stock is flagged for review.
- **Exact items only:** brand, strength, dosage form, release type and pack are planned separately. Related products may be shown as suggestions, never substituted.
- **Blocked stock** (quarantine, damaged, expired) is excluded from every position.

## 9. One action per product

Each run gives every product at every site exactly one primary action:

| Action | When |
| --- | --- |
| **Restock (urgent)** | Position below minimum |
| **Restock** | Route day and requirement ≥ one pack |
| **Buy** (main) | Main position below maximum after transfers considered |
| **Hold** | Enough cover; show days of cover |
| **Review transfer** | Excess here, need elsewhere |
| **Review supplier return** | Excess across the business beyond the excess threshold |
| **Review non-moving** | Stock held, no sales in the window |
| **Review data** | Missing or unmatched sales, unknown units, sync stale |

**Excess thresholds:** review when cover exceeds **3, 6 or 12 months**, kept from Sam's rule as settings. A negative order quantity never appears; excess is reported as excess.

## 10. Every suggestion explains itself

Each line stores and displays its inputs, so a planner can check the arithmetic:

> **Send 14 packs to Mombasa (Paracetamol 500 mg, 100s).** Sells 4 packs/day (60-day window, 2 out-of-stock days excluded). Maximum 32 = 4 × (1 lead + 4 review + 3 safety). Position 18 (18 available, 0 in transit). 32 − 18 = 14.

> **Buy 200 packs from Supplier X by 20 Nov.** Network demand 20 packs/day (branches 16 + direct 4). Maximum 380 = 20 × (5 lead + 7 review + 7 safety). Position 210 (150 available + 100 on order − 40 backorders). Requirement 170, rounded up to cartons of 50.

## 11. Screens

| Screen | Users | Shows |
| --- | --- | --- |
| **Branch replenishment** | Branch managers, planners | Per product: ADS, days of cover, minimum, maximum, position, incoming, suggested quantity, next route date, urgent flags, lost-demand flags |
| **Warehouse allocation and dispatch** | Warehouse, transport | Approved branch requests, available batches (FEFO), shortages, allocations by route, dispatch status |
| **Central purchasing plan** | Procurement, management | Network demand, weekly projection, open POs, supplier lead times, suggested purchases, latest order dates, cost |
| **Planning settings** | Authorized roles | Groups, safety days, covers, thresholds and overrides, all via change requests (ADR 0007) |

## 12. Data the system must collect (and from when)

| Data | Needed for | Collected from |
| --- | --- | --- |
| Customer sales and returns with dates, per site | ADS | Increment 3 ledger and increment 5 sales |
| Daily available-stock history per site | Out-of-stock days | Increment 3 ledger |
| "Asked for, not available" records | Lost demand | Increment 5 (telesales and branch sales) |
| Exceptional-order flag | Clean ADS | Increment 5 |
| Route schedules and transfer lead times | Branch lead time and review | Settings (BD-10) |
| Supplier lead times, packs, minimum orders, return terms | Main purchasing | Increment 7 (BD-11) |
| Planning groups, safety days, covers, thresholds | Minimum and maximum | Settings (BD-29) |

## 13. Rollout in three stages

1. **Days-of-cover by planning group** (§7 defaults), with ADS, lead times and seasonality calculated from the imported 10-year history (BD-30). Until that extract is loaded and mapped, the BD-10/BD-11 estimates and §7 defaults apply.
2. **Automatic minimum and maximum per product and site** from ADS (§3). Planners approve suggestions; the system measures forecast versus actual sales.
3. **Variability-based buffers** (safety stock from demand and lead-time variation for a chosen service level), plus documented seasonal adjustments. The imported history may support this early. Each buffer is back-tested against past years before approval.

**Measured per site, monthly:** out-of-stock days, average days of cover, urgent restocks, expiry write-offs, and forecast error. Settings are tuned from these numbers, through change requests.

## 14. Inputs still needed from Medina

| # | Input | Decision |
| --- | --- | --- |
| 1 | Delivery days per branch and transfer lead time (estimates now; measured from history later) | BD-10 |
| 2 | Supplier lead times, minimum orders, return terms (estimates now; measured from history later) | BD-11 |
| 2a | Historical extract from the current system (~10 years) | BD-30 |
| 3 | Must-never-run-out list and planning groups | BD-29 |
| 4 | Starting buffers and covers (or accept §7) | BD-29 |
| 5 | Sales period of the legacy report; reason for 455 unmatched codes | BD-28 |
| 6 | Minimum remaining shelf life for dispatch and sale | BD-09 |

## 15. What planning takes from the catalogue (increment 2)

Decided 2026-11-18 in [ADR 0009](adr/0009-catalogue-identity-and-approval.md); built in increment 2 ([plan](braison/increment_2_plan.md)).

- **Planning unit = one approved SKU.** "Exact product" in §2 and §8 means one approved SKU. Draft or in-review SKUs never get a minimum, maximum or suggestion. An inactive SKU keeps its history but gets no new suggestion.
- **Stable base unit.** A SKU's base unit is frozen once it is approved, so ADS, minimum and maximum (§2) keep their meaning over time.
- **Versioned conversions.** Pack rounding (§6) uses the approved conversion in force at run time, and each run records the conversion version it used, like the policy versions in §7. A later pack change does not alter old runs.
- **No merged items.** Duplicate descriptions are flagged and resolved by a person, never merged, so two legacy codes are only planned as one item after a reviewed mapping says so.
- **Devices plan the same way.** Devices and other non-medicines are SKUs with their own attributes and follow the same rules; the expiry cap (§8) applies only when they have batch expiry.
- **Legacy history goes through the import mappings.** History (§3) is joined to SKUs through the reviewed legacy code mappings from increment 2d, including the approved source unit. An unmapped code or an unapproved unit gives "review data" (§9), never zero demand.
