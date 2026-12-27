# ADR 0020: Receiving, quarantine and QA

Status: accepted for development (2026-12-27, Hassan with Claude). Implements warehouse plan `docs/warehouse/plan.md` Phase 4 (sections 8, 11.1 steps 1 to 3, 11.6, 13). Builds on ADR 0013 (goods receipts and quality release), D19 (buckets carry quality state) and Phase 3 (products and scanning). Recorded as BD-63.

## Context

Before Phase 4 a goods receipt posted into quarantine and one verifier, who had not posted it, released or held it. Plan section 13 asks for two people on a release, a QA checklist, a temperature result on cold deliveries, pallets by SSCC, and receiving exceptions. Section 8 lists which stock status changes are allowed. Sites move to the new flow one at a time, behind the `receiving_qa` flag (plan 14, 15).

## Decisions

### 1. Stock statuses and their changes live in the database

Migration `20261226000011` adds the buckets `on_hold`, `returned`, `rejected`, `recalled` and `suspected_fake`, and the quality outcome `reject`. The table `stock_status_transitions` holds the pairs plan section 8 allows. `check_inventory_posting()` now also refuses, for every writer:

- a bucket move whose pair is not in the table;
- stock leaving `quarantine` or `on_hold` for `available` or `rejected` without a `quality_decisions` row naming that posting. Every other route (generic stock posting, reversal, bin move, transfer, sale) is refused;
- a receipt or bin move that puts a status into a zone that does not hold it (`zone_holds`). For example, quarantined stock never enters a pick face; legacy `unsorted` locations hold anything.

The posting service checks the same three rules first and answers `STATUS_CHANGE_NOT_ALLOWED`, `QA_DECISION_REQUIRED` and `ZONE_STATUS`. Reservations only take `available` stock, so quarantined stock is never reserved.

### 2. Two people release or reject; one person may hold

At a site with `receiving_qa` on:

- a release or rejection is a `quality_review`: one person with `inventory.quality.release` signs it with the checklist (no damage, paperwork, supplier licence, recall check), and for a cold-chain product a logger result. A second person with the new permission `inventory.quality.confirm` (quality officer, receiving verifier, branch manager) confirms or refuses it, with a reason for a refusal. The signer may withdraw it while it waits. Confirming posts the decision.
- The one-step decision endpoint refuses a release or rejection with `SECOND_PERSON_REQUIRED`. A hold (to `on_hold`, `damaged` or `expired`) stays one person's act, because it only makes stock less usable.
- The database enforces this: the signer, and whoever drafted or posted the receipt, never confirms (`quality_reviews_two_people`, `quality_decisions_two_people`); a release passes every check (`quality_reviews_checklist`); a cold-chain line is released only with logger `pass` (`quality_reviews_cold_logger`); one waiting review per line and source bucket.

At every site, flag or not, whoever drafted or posted a receipt never decides on it. Before Phase 4 only the poster was refused.

### 3. Scanning a delivery, pallets and mixed lots

`POST /goods-receipts/{id}/scans` works on a draft, only where the flag is on (`RECEIVING_QA_OFF` elsewhere; the receipt is typed by hand there). An SSCC opens a pallet (`handling_units`) or finds it on this receipt; an SSCC already used on another receipt is refused. A GS1 code with GTIN, lot and expiry adds the cases to the draft line of that order line and lot, or starts a new line. A mixed-lot pallet therefore becomes one line, and one batch, per lot, and one pallet content row per lot. Unknown products, products not on the order and cases beyond what the order still waits for are refused and recorded as receiving exceptions; the goods never enter the ledger, and buying decides. Expired cases are refused. Every scan is in `scan_events` with action `receive`.

On posting, open pallets become `received` at the receipt's location, and the posting refuses a pallet that holds more of a lot than the receipt lines (`PALLET_CONTENTS_MISMATCH`). Where the flag is on, the receipt's location must be a receiving, quarantine, cold or hold zone.

### 4. Controlled deliveries are counted twice

At a flagged site a receipt with a controlled product (Phase 3 `is_controlled`) posts only after a second person, neither its drafter nor its poster, has counted the draft at its current version (`goods_receipt_witnesses`). Any edit after the count needs a new count. Otherwise the post is refused with `CONTROLLED_COUNT_NEEDED`; a database trigger checks the same.

### 5. Receiving exceptions (plan 11.6)

`receiving_exceptions` records unknown items, items not on the order, over-deliveries (from scans), short expiry (on posting), and damage or temperature problems (reported by hand with a note and a photo reference). Buying (`procurement.po.draft`) resolves any of them: return to supplier, accept, order amended or destroy. QA may resolve damage and temperature problems. A short-dated lot (less shelf life than the largest `expiry.warn_days`) is accepted or returned only; until it is accepted, its release is refused (`SHORT_EXPIRY_OPEN`). The photo itself is not stored; Medina keeps where it is.

### 6. My Tasks

A waiting review is a `quality_review` task for holders of `inventory.quality.confirm` at the site, never for its signer or the receipt's drafter or poster.

## Consequences

- Legacy sites keep the one-step release and hold, with the stricter drafter rule.
- Tests that moved stock from available to quarantine by a generic posting now use `on_hold`; plan section 8 has no such change.
- Not built here: the temperature log itself (Phase 9, `temperature` flag); recall and suspected-fake handling beyond the buckets (Phase 8); put-away from the receiving zone (Phase 5). Mock mode does not simulate scans.
