# ADR 0021: Take payment, payment on delivery and product VAT classes

Status: accepted for development (2026-12-27, Hassan with Claude). Implements plan `plans/pending/finance-revision.md` F4 (section 6, section 10B). Builds on ADR 0019 (balance holds) and the F2 payment checker. Recorded as BD-64 (driver run link, changes BD-49), BD-65 (cash-terms gate) and BD-66 (VAT classes).

## Context

Until F4 a counter sale was paid with several separate steps (record a payment, confirm a code, hold a balance), and nothing stopped goods of a cash customer leaving unpaid. Deliveries to cash customers had no way to show the driver what to collect, or finance what came back. VAT on an invoice line came from the invoicing tax code mapping alone, so an exempt medicine relied on its default code.

## Decisions

### 1. Take payment is one command, all or nothing

`POST /sales-orders/{id}/take-payment` takes, in one transaction: an amount of the customer's confirmed balance, any number of M-Pesa codes (each a waiting receipt of the payment checker), and cash tendered with "keep the change on account" or give it back. The domain `finance::take_payment::split` decides the split; any failing line (unknown or used code, a code received at another branch, too little, balance not free) saves nothing.

- M-Pesa and cash are recorded as customer payments **not allocated** to invoices (`for_order`), and the part the order needs is held for it through balance holds (ADR 0019). The invoice takes held money when issued. Anything above the order's due stays on account.
- Balance comes only from money received at the same branch (other branches' money still goes through the F3 approver) and is refused while the customer has overdue invoices (`OVERDUE_INVOICES`).
- An unknown code counts as a wrong attempt, so the F2 five-wrong-codes stop applies.
- The result is one receipt `PT-<branch>-000001` with its lines; a repeat of the same Idempotency-Key returns it.
- Undo needs a reason, releases the holds (the money stays on the customer's account) and is refused once any goods of the order were handed over or delivered (`HANDED_OVER`).

### 2. Cash-terms customers pay before goods are handed over

A customer on cash terms (no credit) cannot have goods handed over at the counter while the order still has money due, by any route, API included (`NOT_PAID` from the hand-over command, checked in the same transaction). The head of branch (`customers.balance.override` at the branch) may release it early with a reason (`hand_over_early`); releases show on the finance day list as exceptions.

For deliveries the order can be loaded and dispatched unpaid. A stop cannot be marked delivered unless the order is paid, the head allowed delivery on credit with a reason **before the driver left** (`deliver_on_credit`; refused with `DRIVER_LEFT` after dispatch), or the outcome records what the driver **collected** (method cash or M-Pesa, amount, code). A collection is not a payment: the cashier takes the cash in later through Take payment. Each collection keeps what was expected, so a shortage shows on the run's cash summary and the finance day list on the same day.

### 3. Payments waiting list

`GET /payments/waiting` lists receipts the checker has not yet matched, with the branch's open cash-terms orders that still owe money as candidates (exact amount first). One click confirms an exact match (`POST /payments/waiting/{id}/confirm`). When two or more orders owe exactly that amount, the last four characters of the customer code are required (`CUSTOMER_CODE_NEEDED`). Too little leaves the rest due ("KES 500 still to pay"); too much leaves the extra on account. One payment pays one order. Alert levels (new, repeat, escalated to the head of branch) are computed from the receipt's age and two settings, `payments.alert_repeat_minutes` (default 2) and `payments.escalate_minutes` (default 5); no task rows are created.

### 4. The driver's run page

The dispatcher creates a private link per delivery run: `/driver/<token>`, opened without sign-in. Only the SHA-256 of the token is stored; a new link cancels the old one, and it can be cancelled by hand. The page works only while the run is planned or dispatched, then shows nothing. It is read-only: stop order, customer name and place, what to collect or PAID or "on credit". It never shows phones, balances or costs. It refreshes every few seconds, so a confirm at the office shows within 10 seconds.

### 5. Product VAT classes

Each product gets a VAT class (standard, zero-rated, exempt) with an HS code, an optional KRA item code and a reason, proposed by `finance.manage` and approved by `finance.approve`, never by the proposer (database check). One proposal is open per product; approved classes are dated, history is kept.

- Invoicing uses the approved class: exempt and zero-rated lines take the matching tax code, standard lines the standard code. Products without a class keep the old mapping until the organization setting `vat.classes_required` is on; then confirming an order or drafting an invoice with such a product is refused (`PRODUCT_NOT_CLASSIFIED`).
- The go-live check lists `VAT_CLASSES_OFF` and `PRODUCTS_UNCLASSIFIED`.
- Landed cost: a charge may carry its VAT. For goods whose class does not allow VAT recovery (exempt, or no class) the charge's VAT is part of their cost (`unrecoverable_vat`), so exempt goods of 100,000 with 5,000 transport and 800 VAT cost 105,800.
- A monthly report gives sales by VAT class.

## Consequences

- The counter no longer needs separate payment, code and hold steps for an order; the old screens still work for payments not tied to an order.
- Demo or test data that delivers to cash-terms customers must record a collection or a release.
- Not built: checking HS codes against the KRA list (no official list loaded); QR codes for the driver link (the link is shown to copy); a real-time push to the driver page (it polls).
