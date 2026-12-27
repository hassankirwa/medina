# M-Pesa and bank statement files (plan `finance` phase 6)

Finance imports the paybill's M-Pesa statement and each bank account's statement to match
customer payments (designs F7, F8). No real export was available when phase 6 was built, so
the importer follows the layouts commonly seen in Kenya and is deliberately forgiving. Check it
against a real export from each source at go-live and add any new column names as aliases.

Samples (every name, number and code made up):
`tests/fixtures/statements/mpesa-statement-07-dec-2026.csv` and
`tests/fixtures/statements/kcb-4417-05-07-dec-2026.csv`.

## What the importer accepts

- CSV or Excel (`.csv`, `.xlsx`, `.xls`), up to 10 MiB and 5,000 lines.
- Lines above the table (account holder, short code, period…) are skipped: the header row is
  the first row, among the first 30, that names a reference column and an amount column.
- Column names are compared without case, spaces or punctuation:

| Field | Column names accepted |
|---|---|
| reference (required) | Receipt No., Receipt, Transaction ID, Reference, Ref, Bank Reference, Cheque No. |
| date (required) | Completion Time, Transaction Date, Date, Posting Date, Trans Date, Value Date |
| money in | Paid In, Money In, Credit, Credits, Deposit, Deposits |
| money out | Withdrawn, Money Out, Debit, Debits, Withdrawal, Withdrawals |
| signed amount (instead of in and out) | Amount |
| details | Details, Transaction Details, Description, Narration, Particulars |
| status | Transaction Status, Status |
| other party | Other Party Info, Sender, Party |
| account reference | A/C No., Account Reference, Acc No, Bill Ref Number, BillRefNumber |

- Dates: `2026-12-10`, `2026-12-10 09:14:22`, `10/12/2026` (day first, as Kenyan banks print),
  `10-Dec-2026`, `10 Dec 2026`.
- Amounts: `30,000.00`, `30000`, `(350.00)` and `-350.00` are read; at most 2 places.
- M-Pesa: lines whose status is not `Completed` are left out. The payer's phone and name come
  from "Other Party Info" (`254712000412 - AMINA HASSAN`), else from the details text
  (`Pay Bill from … - NAME Acc. REF`). Masked numbers (`2547XXXXX412`) are kept but never
  matched on.
- A line is imported once: the same reference, date and amount on the same journal is skipped
  as already imported, so overlapping statements are safe.

## Matching on import

1. A customer payment already recorded with the same reference (a code typed in F5) → linked,
   nothing posted again.
2. M-Pesa account reference, or a customer code in a bank line's details, equal to a customer's
   code or legacy code (case, spaces and dashes ignored) → matched: a payment is recorded in the
   statement's journal and allocated oldest invoice first.
3. The payer's phone equal to one of a customer's contacts, or a customer's name in the bank
   details → suggested; finance confirms it.
4. A money-out bank line naming a cheque (`CHQ 004512 …`) that matches a cheque payment →
   suggested as bounced; confirming reverses the payment.
5. A line carrying the reference of a recorded transfer between Medina's own accounts (exactly,
   or at least six characters of it inside the details) and its exact amount → status
   `transfer`, never a payment (ADR 0023). For a transfer out, the amount includes its charge. A
   line with only the same amount is suggested on the transfer; finance confirms it.
6. A money-out line carrying a sent refund's M-Pesa code or bank reference and its exact amount,
   with or without the charge → status `refund` (ADR 0024). A line with only the same amount is
   suggested on the refund; finance confirms it.
7. Anything else stays unmatched: finance matches it to a customer by hand or sets it aside
   (charges) with a reason.
