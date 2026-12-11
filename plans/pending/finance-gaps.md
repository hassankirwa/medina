# Finance gaps after credit control (G1–G6)

Source: the six gaps left by finance phases 5–8 (`plans/pending/finance.md`), listed to the user on
2026-12-10 and approved for build ("do this then": merge the stack, then these gaps).
Branch: `finance-gaps`, from `finance-credit-control` (PR #24).
Standing instruction (2026-12-10): best-practice defaults now, every choice a governed setting the user
can change at go-live.

## Steps

### G1: Collectors list (Size: S)
- Acceptance: `GET /finance/collectors` lists the organization's active users holding
  `finance.collections` (id, name), gated like the collections worklist; the assign menu uses it.
- Verification: `./scripts/check.sh` (API test), `npm run check`, `e2e/finance-collections.spec.ts`.
- Blocked by: none.

### G2: Statement run (F9r) (Size: M)
- Acceptance: finance creates a run from filters (branch, with a balance or overdue only, as-of date);
  the run keeps one row per customer with its closing balance and status (to send / sent); each row opens
  the statement, prints, and has email (mailto) and WhatsApp links to the accounts contact; "Mark sent" per
  customer is audited; a printable pack prints one A4 statement per customer.
- Verification: API test `statement_runs.rs`, `e2e/finance-statements.spec.ts`.
- Blocked by: none.

### G3: Split one statement line across customers (Size: M)
- Acceptance: a bank or M-Pesa line can be matched to several customers with amounts that add up exactly
  to the line; one customer payment per customer (oldest first), all in one transaction; the line is
  matched and links to every payment; a retry with the same key returns the same result; reversing one of
  the payments puts the line back to unmatched and unlinks the others' line link (the other payments stay).
- Verification: API test in `statement_matching.rs`, `e2e/finance-matching.spec.ts`.
- Blocked by: none.

### G4: VAT bad-debt relief on write-offs (Size: L → backend + screens commits)
- Acceptance: on a posted write-off, finance requests relief for the VAT in what was written off, on one
  of two grounds: the invoice is older than `relief_years` (default 3) or the customer is insolvent (with
  evidence). The director approves (never the requester), which posts in ADJ Dr 2215 VAT bad-debt relief
  / Cr 6100 Bad debts. KRA's answer is recorded: refunded (Dr bank / Cr 2215) or rejected (the relief
  entry is reversed). A write-off with a live claim can't be reversed. My Tasks and a blocking month-end
  check for claims waiting for the director.
- Verification: API test `vat_relief.rs`, unit tests for the VAT share, `e2e/finance-write-offs.spec.ts`.
- Blocked by: none.

### G5: Logo on the invoice PDF (Size: S)
- Acceptance: the branded invoice PDF draws the organization documents logo (PNG or JPEG) in its header;
  the plain style never does.
- Verification: unit tests on the PDF bytes (image XObject present for branded, absent for plain).
- Blocked by: none.

### G6: Cheque register reversal kind (Size: XS)
- Acceptance: the cheque register exposes the payment's reversal kind and shows "Bounced" only for
  `bounced`, "Reversed (entered in error)" otherwise.
- Verification: API test, `e2e/finance-matching.spec.ts`.
- Blocked by: none.

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Collectors | Active users holding `finance.collections` in the organization | Same permission the worklist and collection calls use |
| Statement sending | Links (mailto, WhatsApp) and "Mark sent"; no email service | Best-practice default, changeable at go-live: no provider or credentials exist yet |
| Split allocations | Exact sum to the line, at least two customers, oldest-first per customer | A split that leaves money unassigned is a set-aside, not a match |
| Reversing one split payment | Line goes back to unmatched; the other payments stay | A line is matched only when all its money is accounted for; re-match the rest by hand |
| VAT relief grounds | Older than `relief_years` (default 3, from the invoice date) or insolvency with evidence, as alternatives | Best-practice default, governed setting, changeable at go-live; VAT Act 2013 s.31, commentary differs on whether the grounds are alternatives: accountant to confirm |
| VAT relief amount | Invoice VAT × written-off share of the invoice's gross, both net of posted credit notes, per invoice, rounded to cents | The write-off posts the gross; relief returns only the VAT part; a credit note already took its VAT back (review fix) |
| VAT relief on age | Only written-off lines that carry VAT need to be older than `relief_years`; none carrying VAT: nothing to relieve | A recent untaxed balance written off alongside must not hold an old invoice's relief back (review fix) |
| VAT relief approval | Finance requests, director approves, never own request | Same four eyes as write-offs |
| VAT relief outcome | Refunded into a bank or M-Pesa journal (Dr bank / Cr 2215), or refused (relief reversed) | As briefed; if relief is taken in the VAT return instead, the outcome account becomes VAT output: accountant to confirm |
| VAT relief and the setting | Claims only when `write_off_vat = claim_relief`; the write-off always posts the gross | Keeps the write-off and the claim as separate approvals |
| Logo formats | JPEG drawn as is (DCTDecode; an Adobe CMYK JPEG with `/Decode [1 0 1 0 1 0 1 0]`); PNG decoded to RGB (alpha flattened on white) | The PDF writer takes raw image data; Photoshop's CMYK JPEGs store inverted channels (review fix) |
| Logo size | At most 2000 × 2000 pixels, refused on upload and never decoded beyond it | A 500 KB file can decode to a gigabyte on every branded PDF (review fix); best-practice default |
| Statement run contact | Only a contact flagged to receive statements (accounts first); none flagged: the run names no contact | Balances go only to whom the customer chose (BD-56) (review fix) |
| Statement pack | Fetched a page of 50 statements at a time (`GET /finance/statement-runs/{id}/statements`), retried, next page after the last | A run of up to 2,000 customers never fires 2,000 requests (review fix) |
| One payment, one line | A payment that is a live part of a split line is never offered or linked to another line; database triggers refuse it | `statement_lines_payment_once` only saw the line's first part (review fix) |

## Not yet specified
- Real email sending of statements: fog until an email provider is chosen.
- KRA's refund procedure (forms, iTax steps) is outside the system; only the outcome is recorded.

## Always / Never
- Always: governed settings for thresholds; four eyes on postings that move money; Idempotency-Key on
  commands.
- Never: an email provider or credentials; changing posted entries.

## Progress
| Step | Status |
| --- | --- |
| G1 | done (6463343) |
| G2 | done (1e5ac22): links and "Mark sent"; no email service |
| G3 | done (c37c6eb) |
| G4 | done: grounds as alternatives and `relief_years` = 3 for the accountant to confirm |
| G5 | done (3e26913) |
| G6 | done (cfd529f) |
| Review fixes | done: 10 findings of the independent review fixed (split parts never taken by another line, VAT relief net of credit notes and age on taxed lines only, statement contacts by flag, paged statement pack, logo size cap and Adobe CMYK, idempotency keys renewed on edits, My Tasks refreshed after relief steps, run creation replays first) |
