# ADR 0012: Stock ledger core

Status: accepted for development (2026-11-25, Braison). Implements the core of increment 3 for the 5 Dec prototype (BD-31). Follows PRD §8 and the Agent Instructions §6–7. Depends on ADR 0006 (site ownership) and ADR 0010 (units and conversions).

## Context

Stock must be correct before anything is sold from it. The PRD's rules: the posted journal is the authority, balances are a projection kept in the same transaction, posted entries are never edited, internal stock is never negative, buckets are mutually exclusive, a retry never posts twice, scope is enforced everywhere. ADR 0006 adds that every stock change belongs to exactly one site and carries a per-site sequence from day one.

For the prototype, stock enters only through goods receiving (increment 7) and is shown in search (BD-31). Valuation (BD-07), reservations, transfers, counts and opening balances (BD-01) are later.

## Decisions

### 1. Tables

| Table | What it holds | Changes |
| --- | --- | --- |
| `batches` | One manufacturer lot of one SKU: lot number as written, a comparison key, expiry, optional manufacture date | Never updated or deleted |
| `inventory_postings` | One posted stock change: site, per-site sequence, kind, source document, reason, who, when; a reversal names the posting it reverses | Never updated or deleted |
| `inventory_entries` | The lines: signed base quantity by SKU, batch, location and bucket, with the entered quantity, unit and conversion snapshot | Never updated or deleted |
| `stock_balances` | Quantity on hand by location, SKU, batch and bucket | Only by the database, from entries |
| `site_posting_sequences` | The last sequence number per site | Only by the posting service |

### 2. The database keeps the balances

An `AFTER INSERT` trigger on `inventory_entries` adds each entry's quantity to its balance row (creating it when missing). Balances refuse direct writes, and `quantity >= 0` is a check constraint (`stock_balances_not_negative`). So:
- a posting and its balances commit together or not at all;
- no code path, script or future worker can change a balance without a ledger entry;
- two concurrent issues against the same balance are serialized by its row lock, and the second one fails the check instead of going negative (`INSUFFICIENT_STOCK`).

The posting service inserts a posting's entries sorted by balance key (location, SKU, batch, bucket), so two postings touching the same balances lock them in the same order and cannot deadlock each other.

### 3. Posting kinds and their rules

| Kind | Entries | Permission (at the posting's site) | Used by |
| --- | --- | --- | --- |
| `receipt` | All positive, into `available` or `quarantine` | `inventory.receive.post` | Goods receiving (increment 7) |
| `issue` | All negative, from `available`, batch not expired | `inventory.issue.post` | Sales dispatch (increment 6) |
| `bucket_move` | Per location, SKU and batch the entries sum to zero; nothing enters `available` from an expired batch | `inventory.quality.release` | Quality release and blocking (increment 7) |
| `adjustment` | Any sign; a reason is required | `inventory.adjust.post` | Corrections, until counts (increment 8) |
| `reversal` | Exactly the negation of one earlier posting at the same site; a reason is required; a posting is reversed at most once, and a reversal is never reversed | `inventory.adjust.post` | Correcting a posting |

These rules are checked by the posting service, and again by a deferred constraint trigger when the transaction commits, so a posting that breaks them cannot be committed by any path.

Opening balances (BD-01) and transfers (increment 8) are not posting kinds yet; they will be added by later migrations.

### 4. Source documents and retries

Every posting names its source document (`source_type`, `source_id`), unique per organization: the same document can never be posted twice, whatever the caller does. A request may also carry an `Idempotency-Key` (the increment 1 table): a retry with the same key and body returns the original posting; a different body returns `IDEMPOTENCY_CONFLICT`. A reversal's source is the reversed posting, which makes "reversed at most once" a unique constraint.

### 5. Site ownership (ADR 0006)

A posting belongs to one site (`branch_id`). Every entry's location must belong to that site; this is a composite foreign key `(organization_id, branch_id, location_id)`, not only an application filter. Each posting gets the next number of its site's sequence (`site_seq`), assigned in the posting's transaction, so a site's postings have a gap-free total order for sync. All sites are hosted at the hub for now; when a site moves to its own node, the hub stops accepting its postings (ADR 0006 handover), which is a later change.

### 6. Units and conversion

An entry stores what was entered (whole quantity, unit code, the `sku_uoms` version used or none for the base unit) and the factor used (`numerator / denominator`). A check constraint holds `|quantity| × denominator = entered_quantity × numerator`, so the base quantity can never disagree with what was entered. Only approved unit versions are used; the conversion must be exact (ADR 0010).

### 7. Batches and expiry (BD-09 still open: development default)

- A batch is one lot of one SKU. The lot number is kept as written; its key (trimmed, upper case, runs of spaces as one) is unique per SKU: " ab  123" and "AB 123" are the same lot, "AB 123" and "AB123" are not (nothing is guessed about what a printed lot meant).
- Expiry is required, with a precision: `day` (a full date) or `month` (month and year only, as many packs print it). A month-only expiry is stored as the **first** day of that month: the conservative reading, so stock is never treated as usable after it might have expired. The original precision is kept.
- A batch is usable while the site's local date (branch time zone) is **before** its expiry date. Availability excludes expired batches immediately, even if their stock has not been moved to the `expired` bucket yet.
- The same lot arriving with a different expiry is refused (`BATCH_MISMATCH`), never silently merged.

These are development defaults until BD-09 is decided.

### 8. Not in the core

- **Cost.** No cost fields: valuation is excluded from the prototype (BD-31) and the costing method is open (BD-07). A later migration adds cost layers; nothing here claims a value.
- **Reservations**, available-to-promise minus reservations (increment 5).
- **Transfers and transit** (increment 8), **counts** (increment 8), **opening balances** (BD-01).

## Consequences

- Stock correctness is held by the database (triggers and constraints), with the posting service giving clear errors first.
- Every later workflow (receiving, dispatch, transfers, counts) posts through the same service and inherits these guarantees.
- The site sequence serializes postings within one site. At Medina's volumes this is acceptable, and it is the order sync needs.

## Implementation notes (step 3.2, 2026-11-25)

- **One service.** `medina_application::inventory::post_stock` checks the kind's permission at the posting's site (receipt `inventory.receive.post`, issue `inventory.issue.post`, bucket move `inventory.quality.release`, adjustment and reversal `inventory.adjust.post`) and the request's fields; `reverse_posting` needs a reason and `inventory.adjust.post` at the reversed posting's site, and a posting the caller cannot read is not found. Only a signed-in person posts (the operator CLI cannot).
- **Order inside the transaction:** claim the idempotency key; lock the source document (advisory lock on organization, kind and id); read and check site, locations (active, of the site, not transit), SKUs (approved to add stock), units and batches; check the lines and expiry; insert the posting; lock the balances it takes from, in key order, and check them; insert the entries in key order (the trigger updates balances); audit; store the result.
- **Units:** a receipt converts with a purchase unit and an issue with a sale unit (approved `sku_uoms`, break-pack off, BD-03). An adjustment, a bucket move or a reversal may use any approved unit or the base unit itself (factor 1/1, no unit version). A reversal copies the original entries' unit, version and factor.
- **Lots:** a line names a recorded batch by id, or a lot as printed with its expiry. Only a line that adds stock may name a lot not recorded yet; the batch is recorded in the posting's transaction (two first receipts at once record one batch).
- **The same document again:** if its kind, site and balance changes are the same as the posting already made, that posting is returned; otherwise `SOURCE_ALREADY_POSTED`, and nothing is recorded. This is what makes a workflow's retry safe without an idempotency key.
- **Errors** (409 unless noted): `INSUFFICIENT_STOCK`, `BATCH_EXPIRED`, `BATCH_MISMATCH`, `UNVERIFIED_SKU`, `SOURCE_ALREADY_POSTED`, `ALREADY_REVERSED`, each naming the line; a unit that cannot be used is `INVALID_UOM` and an inexact quantity `QUANTITY_PRECISION` (422). Reversing a reversal is refused: post an adjustment instead.

## Implementation notes (step 3.3, 2026-11-26)

- **Routes** (tag `stock`). Per site: `GET /branches/{id}/stock/balances` (filters `sku_id`, `location_id`, `bucket`, `include_empty`; ordered by SKU, location, batch and bucket with an opaque cursor), `GET /branches/{id}/stock/postings` (newest first by site number; filter `kind`; page with `before`), `GET /branches/{id}/stock/reconciliation`, `POST /branches/{id}/stock/adjustments`. Per posting: `GET /stock/postings/{id}` (with its lines and the reversal that undid it, if any) and `POST /stock/postings/{id}/reverse`.
- **Reading** needs `inventory.stock.read` at the site; a site outside the caller's branches is not found. Lot numbers and expiry dates are shown only with `inventory.batch.read` (a sales clerk sees the batch id and whether it can be sold, not the lot). A balance says `expired` (judged at the site's local date) and `usable` (`available` and not expired).
- **Adjustments** need `inventory.adjust.post` at the site, a reason and an `Idempotency-Key`. Each request is its own source document (`stock_adjustment`, a new id), so the key is what makes a retry safe: the same key and body return the same posting, a different body is `IDEMPOTENCY_CONFLICT`. A line names a recorded batch by `batch_id`, or a lot as printed (`lot_number`, `expiry`, optional `manufactured_on`) when it adds stock.
- **Reversals** need a reason and an `Idempotency-Key`; reversing a reversal is `INVALID_STATE`, a second reversal `ALREADY_REVERSED`.
- **Reconciliation** lists the site's balances that differ from the sum of their entries (`stock_ledger_differences`, filtered to the site's locations); `balanced` is true when there are none. The ledger sum is a decimal string, as it is not bounded like a balance.
- Receipts, issues and bucket moves have no route of their own: their workflows (goods receiving, dispatch, quality release) post them.

## Implementation notes (step 3.4, 2026-11-26)

- Product search (`GET /catalogue/search`) takes an optional `branch_id`. Each SKU then carries `available` (what can be sold now: the `available` bucket of batches not expired at the branch's local date, so expired stock drops out the day it expires, before anyone moves it) and `on_hand` (every bucket), and each product the sum of its SKUs' `available`. A SKU without stock there shows zero, which is true now that stock is tracked; without `branch_id` stock is null.
- Needs `inventory.stock.read` at the branch as well as `catalogue.read`; a branch outside the caller's branches is not found. Lot detail is not shown in search.

## Implementation notes (products module phase 1, 2026-12-05)

- **Reorder rules** (`reorder_rules`): per SKU per branch, `reorder_at` and `max` in base units, `max > reorder_at`. Read with `inventory.stock.read` at the branch; set and removed with the new branch-scoped `inventory.rules.manage` (head of branch, director; the super administrator through the BD-40 trigger), with `expected_version` and an `Idempotency-Key`. A rule is configuration, not a posting: it never changes stock.
- **Status**: sellable stock (`available`, batch not expired at the branch's local date) of zero is `out_of_stock`; at or below `reorder_at` is `below_reorder`; otherwise `in_stock`. A product rolls its approved SKUs up over the branches read (`no_sku` without one).
- **Reads across branches** (`GET /skus/{id}/stock`, `/skus/{id}/movements`, `/stock/batches`, `/products`, `/products/overview`): every branch where the caller holds `inventory.stock.read`, or the one `branch_id` asked for (not found outside the caller's branches). Lot numbers and expiry dates need `inventory.batch.read` too; the batch list needs it at every branch it shows. Expiry windows are judged at each branch's local date: expired (0 or fewer days left), 1-30 days, 31-90 days. No value at cost: valuation waits for pricing and BD-07.

## Implementation notes (pricing phase 2, 2026-12-06)

- §8's "no cost fields" ends for goods receipts (BD-07 decided). The ledger itself still holds no cost: entries carry quantities only. Each SKU's moving weighted-average cost lives beside it (`sku_costs`, `sku_cost_changes`), moved inside the goods receipt's posting transaction (ADR 0013 notes) and inside the reversal of such a posting: `reverse` sees a source of kind `goods_receipt` and takes that receipt's value back out of the SKUs' averages in the same transaction.
- Other postings (adjustments, bucket moves, issues) change quantities and never the average: stock leaves at the average. An adjustment that adds stock is in effect valued at the current average (before any receipt, at the first receipt's cost), since the next receipt averages over everything on hand (see the data dictionary). Valuing adjustments, write-offs and counts waits for those workflows.
