# Finance module: deferred, and what waits for it

Decided 2026-12-07 (BD-48): invoices, payments and the finance module are built **after** the sales module (customers, orders, warehouse, dispatch). This page lists what the sales screens do in the meantime and what switches on once finance exists, so nothing is forgotten.

The accounting boundary is decided (BD-33, 2026-12-07): Medina keeps a double-entry sub-ledger for receivables and payables until go-live, the general ledger stays in the accounting package (summary journals), and a full general ledger in Medina is a later phase. Tax (BD-05) is still open and is decided before this module starts.

## Until finance exists

| Need | Interim approach |
| --- | --- |
| Customer balance for credit checks | Finance uploads a balance file (Excel/CSV from the current system: customer code, balance, overdue by age band 1–30 / 31–60 / 61–90 / 90+, as-of date) or types a customer's balance on the customer's credit tab. Each record keeps who, when and the source. |
| Credit used | Latest recorded balance + confirmed orders not yet invoiced (treated as "not yet invoiced" until delivery, since there are no invoices). |
| Ageing on credit control (CR1, CR2) | Shows the uploaded or entered age bands with their as-of date. |
| Tax on orders | Totals show a "VAT · if configured" row; no rate is assumed (BD-05). |
| Statements, payments, M-Pesa | Not in Medina. The customer screens show the balance only. |

## Waiting for the finance module

| Item | Depends on | Design |
| --- | --- | --- |
| Customer invoices from delivered orders, credit notes from returns | Invoices | — |
| Balance kept by Medina from invoices and payments (replaces upload and manual entry) | Invoices, payments | CR1, CR2 |
| Average days to pay, late-payment count, last payment | Payments | CR2 "Payment behaviour" |
| Suggested credit limit from purchases and payment record | Payments | CR2 "Suggested limit" |
| Auto-hold when an invoice is more than 60 days overdue | Invoices | CR2 "Auto-hold rules" |
| Payment allocation and M-Pesa reconciliation | Payments | Workspace tile "Payments" (later) |
| Customer statements, supplier balances | Invoices, supplier bills | Workspace tile "Accounts & Finance" (later) |
| Supplier invoice matching against PO and receipt | Supplier bills | Procurement receiving |
| Accounting entries for the 2% internal transfer charge | Accounting boundary (BD-33), tax (BD-05) | — |
| Customer discount tiers based on 12-month purchases and payment record (if BD-47 is reopened) | Invoices, payments | DC1, DC2 |
