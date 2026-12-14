# Increment 7 (core): suppliers, purchase orders and goods receiving

Decisions: [ADR 0013](../adr/0013-suppliers-purchasing-receiving.md). Sources: PRD increment 7 and §10; Agent Instructions "Procurement and receiving"; access model ("Who approves what"); legacy scope (suppliers, purchase orders, supplier invoices). Reduced for the 5 Dec prototype (BD-31): dummy suppliers marked synthetic; no supplier returns, price lists, lead-time policies, messaging, payables or valuation.

## Workflow delivered

Procurement keeps suppliers and what each sells, in which pack. A procurement officer drafts a purchase order for a receiving site and submits it; the director approves it (never the drafter) and procurement records that it was sent. Goods arrive: a receiving clerk records each line against the order with lot, expiry and any bonus, and posts the receipt, which puts the stock into quarantine. A receiving verifier (not the clerk) releases it to available stock, or holds it as damaged with a reason. Released stock shows in product search.

## Invariants (each has a test)

1. A blocked or inactive supplier gets no new purchase order; a supplier item uses an approved purchase unit of an approved SKU.
2. A purchase order changes only by its lifecycle; a submitted order is frozen; nobody approves an order they drafted, edited or submitted.
3. Only an issued order is received; received quantities per line never exceed what was ordered (base units), including under concurrent receipts and a racing close.
4. A receipt posts once; its stock change, the order's quantities and status, and its own status commit together.
5. Received stock goes to quarantine and is not available until released; released plus held never exceeds what was received.
6. The verifier is never the person who posted the receipt; expired stock can only be held.
7. Bonus quantity is recorded apart from ordered quantity and never counts against the order.
8. Everything is scoped to the organization and the receiving site; other records are not found.

## Steps

| Step | What | Status |
| --- | --- | --- |
| 7.1 | Suppliers, contacts and supplier items: migration, domain, store, API | done 2026-11-26 |
| 7.2 | Purchase orders: migration, lifecycle with approval by a second person, issue, cancel, close; API | done 2026-11-26 |
| 7.3 | Goods receipts: posting the ledger inside a document's transaction; draft, post to quarantine, partial and bonus receipt, no over-receipt, races and retries; API | done 2026-11-26 |
| 7.4 | Quality release and hold (bucket moves) with separation from the receiver; API | done 2026-11-26 |
| 7.5 | Prototype walkthrough: synthetic seed and one end-to-end test from supplier to stock in search | done 2026-11-27 |
| 7.6 | Names in procurement responses, for the procurement screens: people, supplier, SKU, order and location next to each ID (no schema change) | done 2026-11-30 |
| 7.7 | Type-to-search on suppliers (code or name) and purchase orders (number or supplier), `?q=` as on catalogue lists (no schema change) | done 2026-11-30 |
| 7.8 | Demo data for the 5 Dec demo (BD-39): `medina dev demo-data` imports the client's list from a local path, gives about 300 commonly sold medicines DEMO packs and prices, and stocks MAIN and BR-A through the procurement flow; procurement screens (frontend) follow | done 2026-11-30 |
| 7.9 | Procurement screens (frontend F6.4–F6.7, branch `BraisonFrontend`): suppliers, purchase orders with approval by a second person and "record as sent", phone receiving into quarantine, quarantine release and hold; planning, requests, sending, PDF and photos shown as "Soon" | done 2026-12-01 (walked through on the local stack) |
| 7.10 | Demo data in one command: `medina dev demo-seed` runs `dev seed` and `dev demo-data`, then adds sales and finance demo data (DEMO selling prices, customers, sales orders at every stage, delivery runs, invoices, payments, credit notes, opening invoices, supplier bills, an M-Pesa statement); reads each record before acting, so it runs again and finishes an interrupted run; `--no-catalogue` for machines without the client's list (no schema or API change) | done 2026-12-14 |

## Gate (core)

An approved order receives in parts without exceeding its quantities; receipt and close races cannot over-receive; quarantine cannot be sold; a receipt retry posts once; bonus quantity and its (deferred) cost treatment are explicit.
