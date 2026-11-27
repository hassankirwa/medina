# Increment 3 (core): stock ledger

Decisions: [ADR 0012](../adr/0012-stock-ledger-core.md). Sources: PRD §8 and increment 3; Agent Instructions §6–7; ADR 0006 (site ownership). Scope reduced for the 5 Dec prototype (BD-31): no valuation, opening balances, reservations or transfers.

## Workflow delivered

Every stock change is a **posting** of one site, with its lines (**entries**) per SKU, batch, location and bucket. The database keeps the **balances** from the entries in the same transaction, never lets one go negative, and refuses any edit to posted history. Goods receiving (increment 7) and later dispatch, transfers and counts all post through this one service. Staff with stock access can read balances and the ledger; a branch manager can post a reasoned adjustment or reverse a posting.

## Invariants (each has a test)

1. The ledger reconstructs every balance: the sum of entries per key equals the balance.
2. A posting and its balance changes commit together; a failure leaves nothing.
3. Posted postings and entries cannot be updated or deleted; balances cannot be written directly.
4. No balance goes below zero, including under concurrent issues.
5. Buckets are exclusive; issues come only from `available` stock of unexpired batches.
6. A bucket move conserves quantity per location, SKU and batch.
7. A source document posts once; an identical retry returns the original posting; a reused key with a different body is refused.
8. Every entry's location belongs to the posting's site; SKU, batch and location are in the caller's organization.
9. Each site's postings are numbered without gaps.
10. A reversal negates exactly one posting, once.

## Steps

| Step | What | Status |
| --- | --- | --- |
| 3.1 | Migration `stock_ledger`: tables, balance trigger, immutability, posting-rule trigger, site sequences, reconciliation function; schema tests | done 2026-11-25: 9 schema tests; 27 mutations, all fail a test |
| 3.2 | Domain (buckets, kinds, lot and expiry, posting rules) and the posting service (application + Postgres): units, batches, eligibility, idempotency, audit | done 2026-11-25: 6 domain, 6 application and 6 Postgres tests; 24 mutations of the posting service, 20 fail a test (4 survivors explained in the status work log) |
| 3.3 | API: balances, postings, reconciliation; adjustments and reversals | done 2026-11-26: 3 HTTP tests, 3 API unit tests; 22 mutations of the stock API, all fail a test (2 after adding the tests they showed were missing) |
| 3.4 | Stock status in product search (available per site, expired excluded) | done 2026-11-26: 1 HTTP test; 10 mutations, all fail a test |

## Gate (core)

Ledger reconstructs balances; forced failures leave no partial posting; identical retries post once; expired and blocked stock is excluded from availability; cross-scope references fail; two concurrent issues cannot make stock negative.

Not in the core gate (later): synthetic opening balances (BD-01), valuation (BD-07), reservations.
