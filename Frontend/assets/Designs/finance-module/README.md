# Finance module designs

Source: Claude Design canvas "Medina Products Module" (https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), finance pages, canvas version 1796714397-ff22, read 2026-12-08.
Briefs: `docs/design-briefs/finance.md` (screens) and `docs/design-briefs/finance-ledger-addendum.md` (double-entry sub-ledger changes). Start with `Artboard-e1xo.dc.html` (finance index: flows, roles, defaults).
Decisions: BD-33 (sub-ledger until go-live, general ledger in the accounting package), BD-53 (no stock or cost-of-sales entries; A2 totals them from stock records), BD-54 (numbers with the year: INV-2026-00231, restarting yearly). BD-05 (tax rates, withholding VAT, eTIMS) is open: every rate on these screens is a sample.

| ID | File | Screen |
| --- | --- | --- |
| INDEX | Artboard-e1xo | Finance screen index, flows, roles, decisions and defaults |
| F0 | F0-Overview | Finance overview tiles |
| F1 | F1-ReadyToInvoice | Delivered orders not yet invoiced → draft invoices → issue |
| F2 | F2-Invoices, F2p (phone) | Invoices list |
| F3 | F3-InvoiceDetail | Posted invoice: lines, VAT, Accounting panel, tax e-invoice block |
| F3d | F3d-InvoiceDraft | Draft invoice (no number yet; Edit, Issue), added by Design |
| F3b | F3b-InvoiceMatches | Invoice with matches (payment + write-off, Unmatch), added by Design |
| F3p | F3p-InvoicePDF | Invoice PDF (A4) |
| F4 | F4a-CreditNotes, F4b-CreditNoteDetail | Credit notes list and detail (approval, apply / on account / refund) |
| F5 | F5-RecordPayment, F5s-RecordPayment-States | Record payment and allocation; over-payment, duplicate reference, withholding certificate |
| F5c | F5c-CounterReceipt, F5cp (phone), F5cr-Receipt80mm | Counter payment and 80 mm receipt |
| F6 | F6-Payments | Payments list, re-allocate, reverse |
| F7 | F7-MpesaMatching | M-Pesa statement import and matching |
| F8 | F8-BankMatching | Bank statement matching and cheques |
| F9 | F9-Statement, F9p (phone), F9r-StatementRun | Customer statement and statement run |
| F9a | F9a-Customer-Account | Customer page Account tab |
| F10 | F10-Ageing, F10b-CreditProfile | Receivables ageing and credit profile (redraw of CR1, CR2) |
| F11 | F11-Collections, F11p (phone) | Collections worklist, promise to pay |
| F12 | F12-WriteOff | Write-off request and approval |
| J1 | J1-JournalEntries | Journal entries list |
| J2 | J2-EntryDetail | Entry detail: lines, matches, reversal links |
| J3 | J3-ManualAdjustment | Manual adjustment (balanced, maker–checker) |
| P1 | P1-Bills | Supplier bills list |
| P2 | P2-EnterMatch | Enter a bill, 3-way match, exceptions |
| P3 | P3-PaymentRun, P3p (phone) | Payment run and approval |
| P4 | P4-SupplierAgeing | Supplier ageing and statement check |
| A1 | A1-Close | Month-end close checklist |
| A2 | A2-JournalExport | Summary journal export |
| A3 | A3-AccountMapping | Medina accounts mapped to the accounting package |
| A4 | A4-TaxSettings | Tax codes and tax e-invoicing connection |
| X1 | X1f-MyTasks-Finance | My Tasks: finance approval types |
| ST | STf-States-Finance | Finance states (closed period, not balanced, duplicate reference…) |

`canvas.json` is the whole canvas layout (all modules). The header logo is `<img src="/_blob/…">`, an image stored on the canvas that does not load from these copies; the app's logo is `Frontend/public/medina-logo.png`.
