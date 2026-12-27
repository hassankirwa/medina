# ADR 0022: Put-away and refill

Status: accepted for development (2026-12-27, Hassan with Claude). Implements warehouse plan `docs/warehouse/plan.md` Phase 5 (sections 11.1 steps 4 and 5, 11.5). Builds on ADR 0020 (receiving, quarantine and QA) and the Phase 2 and 3 bins, product handling and bin moves. Recorded as BD-67.

## Context

After Phase 4, released stock waits in the receiving, quarantine, hold or staging zone. Nothing told staff where it belongs, and nothing stopped a controlled or cold-chain product from going onto an ordinary shelf. Pick bins had no minimum, so nobody knew when to bring stock down from bulk.

## Decisions

### 1. Storage rules live in the database

Plan 11.5 rules 2 and 3 are checked on every posting that puts stock on a shelf (receipts, bin moves, transfer receipts, pick and delivery returns), by any route, including Scan and do and direct writers:

- A **storage zone** is bulk, pick, controlled or cold. Other zones (receiving, quarantine, staging, dispatch, the lift, packing) are working areas and take any product their stock status allows (ADR 0020).
- Cold-chain products (the profile's flag) are stored only in the cold zone, and the cold zone stores only cold-chain products.
- Controlled products are stored only in the controlled zone, and the controlled zone stores only controlled products. A product that is both goes to the cold zone.
- A product whose maximum temperature is below the zone's maximum, or whose minimum is above the cold zone's minimum, is refused. Zone limits are the organization's storage settings (`storage.ambient_max_c`, `storage.cold_min_c`, `storage.cold_max_c`); nothing is hard-coded.
- A bin marked `single_sku` never holds two SKUs.

The function `storage_refusal(org, sku, location)` gives the reason. The ledger service checks it before posting (`STORAGE_RULE`), and a deferred constraint trigger checks it again at commit.

### 2. Put-away suggests, staff decide within the rules

`POST /branches/{id}/put-away/suggestions` names the zone type (cold, controlled, bulk for whole cases, pick for part cases, or a dispatch lane) and up to five bins:

- Rule 4: no bin within two bays and one level of a bin holding a look-alike (same look-alike group) of another SKU, in the same zone and aisle.
- Rule 5: a bin already holding the SKU first, then empty bins; fast sellers in single-product bins by walking order (nearest the lift), slow movers in shared bins; lower levels first. Medina has no weights, so "heavy goods low" is "low levels first" for everything.
- A product the pharmacist has not yet marked controlled or not is not suggested (`CONTROLLED_UNKNOWN`).

`POST /branches/{id}/put-away` moves the stock with a bin move (source `put_away`). Staff may scan any bin that passes rules 1 to 3 (rule 6). Only released stock moves (`NOT_RELEASED`).

### 3. Straight to dispatch

A whole received pallet or case may go from staging straight to a dispatch lane bin, without a bulk bin. Its contents move in one bin move and the handling unit's location follows. Loose stock never goes straight to a lane (`WHOLE_UNIT_ONLY`); a pallet already moved is refused (`UNIT_NOT_HERE`).

### 4. Minimum and maximum per pick bin; one refill task per bin

`pick_bin_settings` holds, per pick, controlled or cold bin, its SKU and a minimum and maximum in base units, set by `warehouse.bins.manage`. A deferred trigger on every posting that takes stock from such a bin raises a refill task when what is left is below the minimum. A unique index allows **one open refill task per bin**, so many picks make one task. Saving a setting raises the task at once if the bin is already low; changing the SKU cancels the old open task.

### 5. Refill: earliest lot first, through the lift

`warehouse_tasks` (kind `refill`, status open → in_lift → done, or cancelled with a reason) lists where the stock can come from, earliest expiry first. Taking a later lot needs a reason (`LOT_ORDER`), which is kept on the task. When the source and the pick bin are in different halls and the site has a goods lift (an active transfer-zone bin), the refill moves to the lift first (`in_lift`) and is placed from there; otherwise it goes straight to the pick bin. Each move is a bin move (source `refill`).

### 6. Permissions

No new permissions. Moving stock, putting away and refilling need `warehouse.stock.move` at the site; setting minimums needs `warehouse.bins.manage` (plan 13: supervisor and admin).

## Consequences

- Existing stock that breaks a rule is not moved or flagged; the rules apply to new postings into a bin. Counts are not refused, because they record what is physically there.
- Look-alike spacing and walking order are suggestions only.
- Not built in Phase 5: tasks for put-away itself (the put-away list is computed from stock), count tasks when a bin is full (Phase 8), and heavy-goods ranking (no weights).
