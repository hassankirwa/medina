# ADR 0019: Customer balance holds

Status: accepted for development (2026-12-25, Hassan with Claude). Implements plan `plans/pending/finance-revision.md` F3 (sections 4.2 to 4.6). Builds on ADR 0017 (finance sub-ledger) and ADR 0015 (reservations). Recorded as BD-62.

## Context

A customer's confirmed money on account (F2) could only be used by finance, through a match. Sales staff had to wait for finance before an order could be paid from it. The owner decided (FR1 to FR3, FR7, FR8) that sales staff use it themselves at the sale, one confirmed use at a time, and that money received at another branch needs that branch's Balance approver.

## Decisions

### 1. A hold sets money aside for one order

`customer_balance_holds` names one customer, one sales order, one amount and the credit line it comes from (the payment's or credit note's open item). Its status runs `awaiting_approval` → `held` → `applied`, or ends `released`. `applied_amount` and `released_amount` grow; what is left is `amount − applied − released`. Request fields never change after insert; a finished hold never changes (trigger).

A hold is made only on a confirmed order or one waiting for approval. A draft has no value to hold against.

### 2. The database keeps the money right

- Live holds on a credit line never exceed its balance due: a trigger on the hold, and a trigger on `finance_open_items` when the balance due of a credit line goes down (`customer_balance_holds_within`). Any match that would use held money fails unless that hold is applied in the same transaction. Finance's reallocate therefore fails with `BALANCE_HELD` (rule 4.2.7), with no special code in the matching path.
- Live holds on an order never exceed what is left to invoice, VAT included (`sales_order_uninvoiced_value`).
- The hold's customer matches the credit line and the order; the credit line is on the receivables account.
- Two people holding the same money at the same moment: `create_holds` locks the order, then the source lines in a fixed order, before inserting. One wins; the other gets `NOT_ENOUGH_BALANCE` or `BALANCE_TAKEN`.

### 3. Issue applies the hold in the same transaction

`issue_invoice` calls `apply_on_issue`: for each held hold of the order, up to what the invoice owes, it raises `applied_amount` first and then matches through the existing `match_in`, recording a `customer_balance_hold_uses` row. A part-invoiced order keeps the rest held for the next invoice. After each issue, `fit_customer_balance_holds` trims live holds (newest first) down to what the order still has to invoice, so a hold never outlives its order.

### 4. Cancelling or reducing the order releases at once

A trigger on `sales_orders` (on any version change) runs the same fit: a cancelled order has nothing left to invoice, so every live hold is released with an audit event. Cancelling a line releases the difference.

### 5. Who may do what

- `customers.balance.use` (branch): sales clerk, telesales agent, branch manager, finance officer. Use money on an order or on an unpaid invoice of that branch.
- `customers.balance.approve` (branch): branch manager, director and the new role `balance_approver`, which an admin can give a salesperson. Confirms money received at another branch, and uses such money directly on an invoice.
- `customers.balance.override` (branch): branch manager, director. Allows a hold while the customer has overdue invoices, with a reason; never one's own request (database check).
- The branch's own money is held at once. Money from another branch waits in My Tasks (`balance_hold`) for an approver at the selling branch. A requester who holds the role may confirm their own request as a separate step; the row records `self_approved` and the hold list filters on it. The credit-control setting `balance_approver_must_differ` (default off) refuses that.
- No money entry moves between branches. The receiving branch learns through the holds list filtered by receiving branch and the monthly report `GET /balance-holds/other-branch-report?month=`.

### 6. Reversals and expiry

Reversing a payment with live holds is refused with `PAYMENT_HAS_HOLDS`, naming the orders, unless finance sends `release_holds: true`; a bounced cheque from statement matching always releases. When the order's 4-hour stock hold runs out (`expire_due`), the holds of that order are released with the reason "the order's 4-hour hold ran out".

## Consequences

- Available money = confirmed − held, worked out each time; nothing is stored twice.
- Holding does not change the credit limit check (rule 4.2.10): the check already counts money on account.
- The receiving branch has no approval step and no notification table; a push notice can be added on top of the same list later.
