# ADR 0018: Stock counts (stock take)

Status: accepted for development (2026-12-15, Hassan with Claude Code). Implements plan `plans/pending/stock-take.md` phases 1, 2.1, 3.1, 4.1 and 4b (backend). Builds on ADR 0012 (stock ledger), ADR 0014 (transfers), ADR 0015 (reservations), ADR 0016 (sales postings), ADR 0017 (finance sub-ledger) and ADR 0006 (branch-owned documents). Amends BD-53 for counts only.

## Context

Branches count their shelves and today fix the differences by manual adjustments, which show nothing about who counted, what was expected or who agreed. The plan's gates decided: blind counting, four-eyes approval of every count, a recount loop, refusal to cut into reserved stock, an optional freeze, and a finance entry for the value of the differences.

## Decisions

### 1. A count is a document of the branch

`stock_counts` (status `counting` → `submitted` → `posted`, or `cancelled`; `submitted` → `counting` on a recount) belongs to one site and is numbered per branch, `SC-<branch code>-000001` (`stock_count_numbers`, ADR 0006 shape so a branch node can own it later). Every step is decided at the branch. The count's `version` changes only on steps; each line has its own `version`, so counters save lines in parallel without conflicting.

### 2. Scope and the sheet

A count covers either the whole site (`all_locations`: every active location except `transit` and `dispatch` staging, resolved at start) or chosen locations, and either every SKU (`all_skus`) or chosen SKUs, products or categories (resolved to SKUs at start, at most 2,000). Staging is never counted (422 on `location_ids[i]`). The sheet is one line per balance with a quantity above zero in scope (location, SKU, batch, bucket), at most 20,000 lines (`COUNT_TOO_LARGE`). Stock not on the sheet is added as a found line (`on_sheet` false): an existing lot is resolved to its batch (an expiry mismatch is refused), a new lot is created when the count posts; an expired batch is counted in the `expired` bucket; a second line for the same balance is `COUNT_LINE_EXISTS`.

Only one open count (counting or submitted) may cover a location + SKU (`COUNT_SCOPE_OPEN`), checked by the service and by a deferred trigger under the advisory lock `stock_count_site:{org}:{branch}`.

### 3. Blind counting, expected snapshot per save

Each save records the counted base quantity (entered in the base unit or an approved pack unit; 0 means none found) and snapshots the balance at that moment (`expected_base`, `balance_posting_id`). People with only `inventory.count.post` never see expected, variance, current balance, reserved or value; the review (count.approve) sees them, with `moved_since_counted` when the balance has moved since the save. Every save is kept in `stock_count_line_counts` (append-only), across recount rounds.

### 4. Submit, recount, approve, cancel

- Submit (count.post) is refused with `COUNT_INCOMPLETE` while any line of the current round is uncounted.
- Recount (count.approve) sends chosen lines back blind (round + 1); the count returns to `counting`. The previous counter is shown so the app can warn when the same person recounts; it never blocks.
- Approve (count.approve) needs a reason for every line with a variance (one overall reason, overridable per line). Four eyes: anyone who counted any line or submitted is refused (`SELF_APPROVAL`, also enforced by the database, `stock_counts_four_eyes`). Starting a count does not exclude the starter.
- Cancel and lift-freeze need count.approve and a reason; cancel has no four-eyes rule (it posts nothing).

### 5. Posting

Approval posts the variances (counted − expected at save, per line) under the stock locks, refusing `RESERVED_SHORTFALL` (listing lines and `SO-` orders) when a loss would leave less available than is reserved. Variances post as ledger kind `count` (new value of `posting_kind`) in chunks of at most 500 lines (`MAX_LINES` unchanged), each with its own source id (`stock_count` / a new uuid, so the ledger's one-posting-per-source rule holds) and linked to the count by `stock_count_postings`. Postings show the count as `document {kind: "stock_count", id, reference}` in Movements. A count posting is never reversed (the service and `check_inventory_posting` refuse it): a new count corrects it. Its permission is `inventory.count.approve`.

### 6. Freeze

Chosen at start (`freeze`, default true). While a frozen count is open, every posting except `count` that changes a frozen location + SKU is refused `STOCK_FROZEN` (409, naming the count), checked in the shared posting path (`post_in`, used by receipts, adjustments, transfers, picks, deliveries, returns, reversals) and by the trigger `inventory_entries_frozen` (`stock_count_frozen(org, location, sku)`). New reservations are allowed (gate 2 D). The freeze ends at approve or cancel, or early by lift-freeze with a reason (`freeze_lifted_*`).

### 7. Finance entry (BD-53 exception)

In the same transaction as the postings, approval posts one Stock-journal entry (`STK`, kind adjustment, source `stock_count` / count id, dated today in EAT) at weighted-average cost (branch cost, else the organization's): losses Dr 5150 Stock count differences / Cr 1200 Inventory, gains Dr 1200 / Cr 5150, kept gross. No entry when the value is zero; a line without a known cost counts as zero. Account 5150 (5100 is Purchase price variance), 1200 and journal STK are seeded for every organization; missing ones refuse approval with `STOCK_COUNT_ACCOUNTS`. A closed period refuses with `PERIOD_CLOSED`. The A2 summary carries the entry like any other; month end lists counts (`stock_counts`, information only).

### 8. Permissions and tasks

Start: count.post or count.approve at the site. Count and submit: count.post. Recount, approve, cancel, lift-freeze: count.approve. Reading needs either; another branch's count is 404. Submitted counts appear in My Tasks as `stock_count` for count.approve holders at the site (the counters and submitter see it as their own); Done shows approved (posted) or rejected (cancelled).

## Consequences

- Movements distinguish counts from manual adjustments, and every variance has a counter, a reviewer and a reason.
- A wrong count can only be fixed by another count.
- The UI (plan steps 2.2, 3.2, 4.2) and the branch node are separate work.
