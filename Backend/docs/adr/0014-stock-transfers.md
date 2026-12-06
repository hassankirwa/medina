# ADR 0014: Main → branch stock transfers with transfer pricing

Status: proposed (2026-12-06, Hassan). Implements BD-20, BD-23, BD-44 and BD-45 for main → branch supply. Depends on ADR 0006 (one owner per step: the sender posts dispatch, the receiver posts receipt), ADR 0012 (stock ledger) and ADR 0007 (the `pricing` setting holds the transfer markup). Built in phase 3 of `plans/pending/branch-pricing.md`.

## Context

Medina is one legal entity (BD-20). The main warehouse supplies branches by internal transfer at cost + 2%. The 2% is an internal charge so each branch's margin can be measured, and it never enters company stock value. A branch's selling minimum is 10% on what it paid, the transfer price (BD-23). Medina runs its own transport, so stock is in transit between dispatch and receipt, and quantities can arrive short or damaged.

## Decisions

1. **Documents.** `transfers` (number per organization, from site, to site, status, requester, approver, dispatcher, receiver with times, version) and `transfer_lines` (SKU, sale unit, requested quantity, then per batch the dispatched, received, damaged and short quantities). This phase builds main → branch only. The schema names both sites, so branch → branch can follow.
2. **Lifecycle.** `draft` → `submitted` → `approved` → `dispatched` → `received`, or `rejected` / `cancelled` before dispatch. Approval needs `transfers.approve` at the supplying site, never by the requester or submitter (four eyes, held in the database too). `transfers.dispatch` posts at the sender; `transfers.receive` posts at the receiver.
3. **Postings.** Dispatch is one posting at the sender. It moves each batch from its stock location into the sender's `transit` location. Receipt is one posting at the receiver. It takes the received quantity out of the sender's transit and puts it into the receiver's store, and the damaged quantity into the receiver's `damaged` bucket. A short quantity stays in transit until a head of main resolves it, either as found (received later) or as lost (an adjustment with a reason). Transit is owned by the sending site, so each posting still touches one site's ledger (ADR 0012). The receipt is a pair of postings, one per site, in one transaction at the hub. This is revisited when branch nodes sync (ADR 0006).
4. **Transfer price.** At dispatch, each line stores the organization average cost per base unit, the transfer markup and the setting version, and the transfer price = cost × (1 + markup) rounded to the cent per sale unit. A line with no cost cannot be dispatched.
5. **Branch cost.** Receipt moves the receiving branch's own moving average (`branch_sku_costs`, with a history table like `sku_costs`) by the transfer value received. Before a branch has one, its cost is the organization average × (1 + transfer markup). Company valuation keeps the organization average (BD-07): the 2% exists only in branch cost and branch margin.
6. **No reservations yet.** Dispatch checks available stock when it posts. Approved transfers will reserve stock when reservations exist (PRD increment 8).

## Consequences

- Branch margins on price screens use the branch's own cost. They can differ between branches for the same SKU.
- Tax treatment of the internal charge is still to be confirmed with the accountant (BD-20). No journal entries are written.
