# ADR 0017: Finance sub-ledger

Status: accepted for development (2026-12-08). Implements phase 1 of plan `finance` (`plans/pending/finance.md`). Decided by BD-33 (a sub-ledger for receivables and payables until go-live; a full general ledger later), BD-53 (no stock or cost-of-sales entries), BD-54 (document numbers with the year) and BD-59 (opening invoices imported one by one). Follows the pattern of ADR 0012 (stock ledger).

## Context

Medina must know what each customer owes and what it owes each supplier, invoice by invoice, with every shilling traceable to a document and a person. The accounts themselves (trial balance, profit and loss, VAT returns) stay in the current accounting package until the team has studied Medina's books; the sub-ledger then exports to it (phase 9). Whatever is kept now must be double entry from day one, so the later general ledger grows from it instead of replacing it.

## Decisions

### 1. Tables

| Table | What it holds | Changes |
| --- | --- | --- |
| `finance_accounts` | The short chart: receivables, payables, bank, M-Pesa, one cash account per branch, revenue, tax, expense, equity | Name and active only |
| `finance_journals` | Where an entry is recorded: sales, purchases, bank, M-Pesa, one cash journal per branch, adjustments | Name and active only |
| `finance_periods` | Calendar months: open, closing, closed | Status, with who and why |
| `finance_document_numbers` | The last number per organization, document type and year | Only by `next_finance_number` |
| `finance_entries` | One posted entry: date, journal, branch, source document, who posted and approved; a reversal names the entry it reverses | Never |
| `finance_lines` | Its lines: account, customer or supplier, debit or credit, due date | Never |
| `finance_open_items` | What each receivable or payable line still has due | Only by the database |
| `finance_matches` | A credit line settling a debit line for an amount | Only undone, once, with a reason |

### 2. Posted entries only

The ledger holds posted entries. Drafts, approvals and edits live on the documents that post (invoices, bills, payments, write-offs), each with its own status; a document posts its entry when it is final. So nothing in the ledger is ever "draft", and nothing posted is edited: a mistake is corrected by a reversal (the mirror of the entry, with a reason, at most once) and a new entry.

### 3. The database enforces the rules

As in ADR 0012, the rules are checked by the application for a clear message, and again by the database for any writer:
- a `BEFORE INSERT` trigger numbers the entry (`JE-2026-01390`, gapless per organization and year, under a row lock) and refuses a closed month (`finance_period_closed`);
- lines can be added only in the transaction that inserted their entry;
- a deferred constraint trigger checks at commit that the entry has at least two lines, balances, uses active accounts, names a customer on every receivable line and a supplier on every payable line, and that a reversal mirrors exactly what it reverses (`finance_entries_rules`);
- the poster is never the approver (`finance_entries_second_person`), a document posts once (`finance_entries_source_once`), an entry is reversed once (`finance_entries_reversed_once`);
- posted rows refuse updates and deletes.

### 4. Money

Amounts are whole cents of KES. Postgres keeps plain `numeric` with a check (`scale <= 2`, below 10^12), because `numeric(14,2)` silently rounds 0.005 instead of refusing it. Rust keeps `Money` (a `rust_decimal::Decimal` with 2 places, never negative); JSON carries amounts as strings. No floating point anywhere.

### 5. Balance due and matching

Every receivable or payable line with a partner gets an open item whose `balance_due` starts at its amount. A match (credit line settles debit line) lowers both balances in the same transaction, under row locks taken in a fixed order; the balance can never go below zero (`finance_open_items_within`), and both lines must share account and partner (`finance_matches_same_partner`) and be on opposite sides (`finance_matches_sides`). Undoing a match keeps it as history and restores both balances. An invoice is paid, part paid or not paid from its amount and balance due.

A reversal settles the original's open lines against its own, so both read as settled. An entry with payments matched to it cannot be reversed until they are unmatched (`finance_entries_reversal_unmatched`), so a payment is never left pointing at a cancelled invoice.

### 6. Permissions

`finance.read` (see the books), `finance.manage` (post, reverse, match), `finance.approve` (the second person), `finance.collections` (customer follow-up) at organization scope; `finance.counter` (take payments at a till) at branch scope. Granted per the design brief: finance officer read, manage and collections; director read and approve; auditor read; branch manager and sales clerk counter; telesales and sales supervisor collections.

## Consequences

- Every later finance document (opening invoices, payments, bills, payment runs, write-offs) posts through `postgres/finance.rs` (`post_in`, `match_in`) inside its own transaction, and inherits numbering, period and rule checks.
- The general ledger, when it comes, adds accounts and journals; it does not replace these tables.
- Stock value and cost of sales are not posted (BD-53); the stock ledger stays the authority for quantities and cost.
- Tax handling (rates, withholding, eTIMS) is open (BD-05): lines carry a tax code only.

## Implementation notes (phase 1, 2026-12-08)

Migrations `20261220000001_finance_ledger.sql`, `20261220000002_finance_matching.sql`, `20261220000003_finance_permissions.sql`. Domain `finance::{money, entry}`; port `ports::finance::FinanceStore`; services `finance::{post_entry, reverse_entry, match_lines, unmatch, get_entry}`; store `postgres/finance.rs`. Audit events `finance.entry_posted`, `finance.entry_reversed` (object `finance_entry`, the reason as reason), `finance.lines_matched`, `finance.lines_unmatched` (object `finance_match`); idempotency scopes `finance.entry.{post,reverse}`, `finance.lines.{match,unmatch}`. Tests: `tests/e2e/tests/finance_schema.rs` (the database rules, any writer) and `finance_store.rs` (the store and its error codes).

## Implementation notes (phase 2, 2026-12-08)

Read API `routes/finance.rs`: entries listed newest first by date and number (index `finance_entries_list_idx`), filtered by journal, status (`reversed` when another entry reversed it, else `posted`), calendar month, branch, account and a search on the entry code and customer or supplier names; an entry's detail carries names, each line's matches (undone ones kept) and links to the entry it reverses or that reversed it. Reversal over HTTP needs `finance.manage` and an `Idempotency-Key`. Tests: `tests/e2e/tests/finance_entries.rs`.

## Implementation notes (phase 3, 2026-12-08)

The account mapping (A3) and tax codes (A4) are governed settings (ADR 0007), keys `finance_accounts` and `finance_tax` (migration `20261220000004_finance_settings.sql` widens `setting_proposals_key_check`; any later migration widening it must keep every key). Finance drafts with `finance.manage`, the director decides with `finance.approve`, never a maker; finance, the director and the auditor read. Every account a value names must be an active Medina account, and tax posts to accounts of kind `tax`. Tax rates are dated: a document uses the rate in force on its own date (`TaxCode::rate_on`), and anything that taxes a document refuses until codes are approved (`TAX_SETTINGS_NOT_APPROVED`). No rate is hard-coded or seeded: the screens start a first proposal from sample values marked "to be confirmed by the accountant" while BD-05 is open. Domain `finance::settings`; service `finance_settings`; routes `routes/finance_settings.rs` (`/settings/finance-accounts`, `/settings/finance-tax`); tests `tests/e2e/tests/finance_settings.rs`.

## Implementation notes (phase 4.1 and 4.2, 2026-12-08)

Supplier bills (designs P1, P2) live in `supplier_bills` and `supplier_bill_lines` (migration `20261220000005_supplier_bills.sql`): a bill takes the lines of one supplier's posted receipts at one site, not reversed and not on another live bill, prefilled with the received quantity at the receipt price. Each line keeps the ordered and received figures it was matched against. A line whose billed quantity or price differs from its receipt needs a decision: accept the supplier's figures (then the bill needs approval by someone with `finance.approve` who is not its maker), pay for what was received, hold or dispute (both with a note; a held or disputed bill does not post). Posting gives the gapless number `BILL-<year>-<n>` (BD-54) and posts a Purchases entry: goods at the receipt price to 5000, any difference to 5100 (Purchase price variance), VAT per tax code to the code's input account, the total to 2100 for the supplier with the due date. Whoever approved a bill does not post it. A cancelled bill releases its receipt lines; a posted one never changes. VAT is worked per line, half away from zero, at the rate in force on the bill date. Domain `finance::bill`; service `supplier_bills`; routes `routes/supplier_bills.rs` (`/finance/bills`, `/finance/bills/unbilled-receipts`, `/finance/bills/{id}`, `/finance/bills/{id}/{submit|approve|reject|cancel|post}`); tests `tests/e2e/tests/supplier_bills.rs`. Screens: the Bills tab (P1, filters in the URL), Enter a bill, and the bill (P2) with the three-way match, decisions, the Accounting panel previewing the entry, and the next step.

## Implementation notes (phase 4.3, 2026-12-08)

Payment runs (designs P3, P3p) live in `payment_runs`, `payment_run_suppliers` and `payment_run_bills` (migration `20261220000006_payment_runs.sql`). Finance proposes posted bills still owed and on no open run, due by a date (all, or those picked), each for its whole balance due, paid from an active bank or M-Pesa journal on a pay date; the run is numbered `PR-<year>-<n>` on proposal. The director approves or sends it back with a reason, never the proposer; finance can cancel it until it is paid, which frees its bills. Marking it paid (never by its approver) posts one entry per supplier (Payables debited for the supplier, the journal's money account credited, source `supplier_payment`, approved by the run's approver), matches it to each bill, and keeps the transfer's reference when finance types one. If a bill no longer owes what the run pays, paying refuses (`RUN_BALANCE_CHANGED`): send the run back and propose again. A paid run's remittance advice is a PDF per supplier (`GET /finance/payment-runs/{id}/suppliers/{supplier_id}/remittance`), drawn with `pdf-writer` in the PDF's built-in Helvetica: no font files or system libraries, and integer layout so the workspace's float ban holds. The screens also offer a printable remittance page. Domain `finance::payment_run`; service `payment_runs`; routes `routes/payment_runs.rs`; PDF `remittance_pdf.rs`; test in `tests/e2e/tests/supplier_bills.rs`.

## Implementation notes (phase 4.4, 2026-12-08)

Supplier ageing and the statement check (design P4) are reads, with no table of their own: `GET /finance/payables/ageing?as_of` sums each supplier's open items on accounts of kind `payable` by days past their due date on `as_of` (not due, 1-30, 31-60, 61-90, over 90; default today in East Africa Time); a payment not yet matched to a bill is shown as `unallocated` and lowers the balance. `GET /finance/payables/suppliers/{id}/statement-check?statement_balance` lists the supplier's open items, oldest first, with Medina's balance and, when the supplier's own balance is given (may be negative, at most 2 places), the difference (statement less Medina's). Finance, the director and the auditor read both (`finance.read`). My Tasks gains two types decided with `finance.approve`: `supplier_bill` (a bill awaiting approval; its makers are whoever created, last edited or submitted it) and `payment_run` (a run awaiting approval; its maker is the proposer; the title is the run's code). The screens: Payment runs (list, propose, the run with the director's decision laid out for a phone, mark paid with a reference per supplier, remittance PDF and printable page) and Supplier ageing, under the Bills tab. Schema names in the OpenAPI document must be unique; the test `schema_names_are_unique` (in `openapi.rs`) now fails when two `ToSchema` types share a name, which utoipa would otherwise merge silently.

## Implementation notes (phase 5.1, 2026-12-09)

Opening invoices (BD-59; designs F9a, F10) come in from a file: `opening_invoice_imports` keeps each checked file whole (columns, every row with its errors and checked figures, the total of the ok rows) and `opening_invoices` each invoice brought in, the source of its entry (migration `20261220000007_opening_invoices.sql`). The old system's export columns are not known yet (BD-30), so the file follows Medina's own template (`GET /finance/opening-imports/template`: customer code, invoice number, invoice date, due date, amount owed, branch code) and also reads common other names for each column. Finance checks a file (`POST /finance/opening-imports?file_name`, `finance.manage`): the customer by Medina code or old code, the invoice number (at most 50 characters, once in the file, not already brought in; case and spaces ignored), the invoice date (not after today), the due date (blank: the invoice date plus the customer's payment terms; never before the invoice date), the amount owed (whole cents, above zero) and the branch (blank: the customer's home branch). The director approves it or sends it back with a reason (`finance.approve`), never whoever checked it; finance applies it, never whoever approved it (both also a check on the table). Applying posts one entry per ok row, dated the invoice's date, in the Adjustments journal, approved by the file's approver: Receivables debited for the customer with the due date, Opening balances (3900) credited (source `opening_invoice`). A file is applied once (`FILE_ALREADY_IMPORTED`, a unique index on its SHA-256 among applied files) and an old invoice number once (`INVOICE_ALREADY_IMPORTED`, checked before applying and a unique index behind it); a file whose invoices are all in already has nothing to approve (`NOTHING_TO_APPLY`). Files are never deleted; an applied or sent back file never changes. Service `opening_invoices`; store `postgres/opening_invoices.rs`; routes `routes/opening_invoices.rs`; tests `tests/e2e/tests/opening_invoices.rs`.

## Implementation notes (phase 5.2, 2026-12-09)

Customer payments (designs F5, F5s, F5c, F6) live in `customer_payments` (migration `20261220000008_customer_payments.sql`), numbered `RCP-<year>-<n>` when recorded. A payment has a method (`mpesa`, `bank_transfer`, `cash`, `cheque`), a reference (the M-Pesa code, the bank's reference or the cheque number; cash has none), optionally who paid, the cheque's bank and date, and a withholding VAT certificate (number, date, amount). Recording posts one entry in the method's journal (M-Pesa; Bank for transfers and cheques; cash into the branch's till), source `customer_payment`: the journal's money account debited, VAT withheld (1150) debited for the certificate, Receivables (1100) credited for the customer with both. The allocation is matches between that credit and the customer's open invoices: the ones finance names, else oldest first (due date, then date); what is not matched stays on account and shows as the payment's `on_account`. A reference recorded before is refused (`DUPLICATE_REFERENCE`, naming the earlier receipt) unless the caller confirms it is a different payment. Re-allocating undoes the live matches and matches again; reversing (with a reason) undoes them, so the invoices owe again, and posts the mirror entry. A payment as recorded never changes: only its reversal is written to it. Finance records, re-allocates and reverses (`finance.manage`); counter staff record at their branch (`finance.counter`): today only, no certificate, always oldest first, and they read their branches' payments only. Status is worked out, not stored: allocated, part allocated, on account, reversed. Walk-in cash at the counter (no customer) and "put the customer on hold" when reversing wait for counter sales and credit control (phases 7 and 8). The ledger's reverse and unmatch now run inside a caller's transaction too (`reverse_in`, `unmatch_in`). Service `customer_payments`; store `postgres/customer_payments.rs`; routes `routes/customer_payments.rs` (`/finance/payments`, `/finance/payments/by-reference`, `/finance/payments/{id}/reallocate`, `/finance/payments/{id}/reverse`, `/finance/customers/{id}/open-invoices`); tests `tests/e2e/tests/customer_payments.rs`.

## Integration with the sales stack (2026-12-10)

Credit with the ledger (integration of the sales stack and finance, 2026-12-10, migration `20261220000011_open_orders_ledger.sql`): used = balance (from the ledger for a customer with receivable entries, else the latest recorded balance) + `customer_open_orders`. For a ledger customer no recorded balance covers a delivery, so delivered value stays in open orders until it is invoiced; finance phase 7 (invoices from deliveries) replaces this with the invoice. Recorded customers keep G11.
