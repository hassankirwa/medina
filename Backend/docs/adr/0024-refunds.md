# ADR 0024: Refunds to customers

Status: accepted for development (2026-12-27, Hassan with Claude). Implements finance plan `plans/pending/finance-revision.md` section 8 (phase F6). Builds on ADR 0017 (finance sub-ledger), ADR 0019 (balance holds) and ADR 0023 (daily closing). Recorded as BD-71 to BD-73.

## Context

A customer's money on account could be used on orders and invoices, but there was no way to give it back. The only route was reversing the payment, which hides that the money ever arrived and breaks the match with the statement.

## Decisions

### 1. One refund gives back one payment

`customer_refunds` (RFD-year-number) names one credit on the customer's account: a payment, or a credit note's. It carries the amount, the reason and where to send it. The branch is the one that received the money, and the money leaves from there. A customer with money from two payments gets two refunds, so each payment's history stays readable.

Only confirmed money that nothing else holds can be asked for, and never more than was really received (VAT withheld by the customer was not).

### 2. The money is set aside as soon as it is asked for

An open refund counts in `customer_balance_held_on`, the same figure orders use. So no order, invoice, re-allocation or second refund can take the money while the refund waits, and money held for an order cannot be refunded. Refusing or withdrawing the refund frees it.

### 3. Always two people

Whoever has `finance.refund.request` at the branch asks (sales clerks, telesales, heads of branch, finance). Finance prepares it, choosing the account it leaves from. The director approves. Whoever asked or prepared never approves; the service and a database constraint both refuse it, and `balance.approver_must_differ` does not change that.

The setting `cash_refund_limit` in credit control (empty by default) lets the head of branch approve small cash refunds, up to that amount for one customer in a day (`finance.refund.approve_cash`). Someone else still has to have asked. With no limit, every refund goes to the director.

### 4. Unpaid invoices come first

When the customer has unpaid invoices, the screen shows them before the form and offers finance the way to use the money there. Refunding anyway needs a reason, which the director sees with what is still owed.

### 5. Only to a saved, checked number or account

`customer_refund_accounts` keeps the customer's M-Pesa numbers and bank accounts. Someone other than who saved one confirms it with the customer (finance or the director) and writes how. A saved number is never edited: it is retired and saved again. A refund cannot be prepared, approved or sent to one that is unchecked or retired. The way the customer paid is suggested; another way needs a reason.

### 6. Posted when it is sent, never by reversing the payment

Nothing is posted until finance records the M-Pesa code or bank reference, or the counter hands over the cash and writes who took it. Then Dr 1100 Receivables (and any charge to 6200), Cr the account, matched to the original payment. The customer's statement shows the payment and, on its own line, the refund of it.

A statement line with the refund's reference and exact amount (with or without the charge) is matched by itself and gets the status `refund`; the same amount alone is suggested. A refund that failed or came back is returned with a reason: its entry is reversed and the money is on the account again.

A payment with a live refund cannot be reversed, and the match between them cannot be undone by any other route.

### 7. Where it is waiting

My Tasks has the type `refund` for each step: prepare, approve, approve small cash, send, hand over. A sent refund missing from the statement after one working day is an open item in Daily reconciliation. A month closes only when every refund asked for in it is sent or stopped.

## Consequences

- Cash refunds follow the daily closing: they are recorded the day the cash leaves, and never on a closed day.
- Medina does not send the money. Finance sends it from the till or the bank and records the code; phase F7 covers only money coming in.
- A refund larger than one payment is asked for as several.
- Money from before payments were confirmed in Medina counts as confirmed under the same rules as for orders.
