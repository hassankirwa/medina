# ADR 0023: Daily closing and reconciliation

Status: accepted for development (2026-12-27, Hassan with Claude). Implements finance plan `plans/pending/finance-revision.md` section 7 (phase F5). Builds on ADR 0017 (finance sub-ledger), the statement matching of finance phase 6, F1 (payment accounts per branch) and ADR 0021 (take payment). Recorded as BD-68 to BD-70.

## Context

Each branch has a cash till, an M-Pesa till and a Gulf account. Nobody compared what was counted with what Medina expected, cash taken to the bank left no trace until a statement was imported, and till money moved to Gulf looked like new money in.

## Decisions

### 1. A branch day, counted blind

`branch_days` holds one row per branch and day: counted, closed or reopened. Whoever has `finance.counter` or the new `finance.till.close` at the branch enters what is in the till. The API does not return the expected amount until a count is saved. Every count is kept in `branch_day_counts`; counting again needs a reason and clears the old reason for a difference.

Expected cash comes only from the ledger: opening + received − given back − banked + other (suppliers paid in cash, adjustments).

### 2. Closing approves the difference

A difference needs a written reason, and the person who closes must not be the person who counted (checked in the service and by a database constraint). Closing needs `finance.till.close` at the branch (branch managers) or `finance.approve` (director). The difference is posted between the branch's cash account and `6910` Cash differences.

The till must agree with its imported statement or, before that is in, with the total its phone shows; otherwise an explanation is needed. Gulf is compared only once its statement is in, because bank statements arrive later; until then finance's page carries it.

Days close in order. After closing, a database trigger refuses any cash entry dated on or before the closed day, by any route (`DAY_CLOSED`). Only the latest closed day reopens, with a reason; its difference is reversed. Counting and closing hold one lock per branch that cash postings share, so figures cannot move underneath them.

### 3. Money between Medina's own accounts is one record

`money_transfers` (TRF-year-number) covers cash banked by a branch, with its deposit slip number, and till or bank money moved by finance. The money goes to `1050` Money in transit when recorded and arrives when a statement line shows it, on that line's date. A charge goes to the existing Bank charges account. Statement lines matched to it have the new status `transfer`, so they are never a payment, a sale, or money in for the day.

A line is matched by itself only when it carries the transfer's reference (exactly, or at least six characters inside its details), the exact amount, and there is no second candidate. A line with only the same amount is suggested, because a customer may have paid the same amount; finance confirms it.

### 4. One page for finance, each exception explained once

`GET /finance/reconciliation` shows every branch for a day, and the open items up to it: money in with no customer, a different amount, a payment not on the statement after one working day, one code for two customers, money in transit after two working days, goods released before payment and still owed, delivered and paid but not invoiced, and cash still with a driver. Finance explains an item once with a reason and it stays visible. Money with no customer is not explained: it is matched or set aside.

Items are computed from the records, not stored, so an item disappears when its cause is fixed. No new task type was added.

### 5. Month end

Three checks are added to the month-end list: every trading day closed, every open item explained, and each till and Gulf account agreeing with its statement's closing balance. Finance types the closing balance; a difference needs an explanation, which stops counting if the ledger changes later. A trading day is one on which cash moved, or a payment was taken and recorded the same day.

### 6. A start date

`daily_close.start_date` (organization setting) is the first day asked for. Existing organizations start on the day of the migration, so earlier months are not blocked.

## Consequences

- Working days are Monday to Friday. Public holidays are not known, so an item may show as late a day early after one.
- Cash already in a till on the start date shows as a difference unless finance first posts an opening adjustment.
- Accounts `1050` and `6910` are new; the accountant may map them elsewhere (plan question 6).
- Closing balances are typed, not read from the files, until real till and Gulf statements confirm their layout.
- Bank charges with no transfer are still set aside and posted by a manual adjustment.
