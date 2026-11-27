# Legacy system scope: what the current system does, and where it lands in Medina

Source: a normalized PostgreSQL reconstruction of the current system's database (`KB/schema.txt`, 2026-11-23, plus an earlier shorter draft shared in chat). It names the legacy tables each part mirrors (`SUPP_ITEMS`, `PORDERIN_*`, `SALESORDER_HD/DT`, `STKTAKE`, `SC_JOURNALS`…). It is a **reconstruction, not the real database**: column types and statuses are someone's reading of it, and it contains no data. Migration still needs authorized exports of the real tables (PRD §14, BD-30). The reconstruction suggests Laravel; Medina's stack stays Rust (ADR 0001), and only its scope is used here.

## Area by area

| Legacy area (legacy tables) | What it holds | Medina | Status |
| --- | --- | --- | --- |
| Branches, users, user groups with permissions, branch access, audit trail | Who may do what, where | Increment 1: organizations, branches, locations, memberships, roles and permissions, `audit_events` | done; the legacy user and group lists can seed BD-18/BD-19 |
| Items (`sku`, legacy code, brand, generic, strength text, dosage form, ATC, PPB class, product class, base UOM, tax type, **controlled flag**) | The product list | 2a catalogue (ingredient → formulation → product → SKU), 2b units, barcodes, aliases; 2d import | built, except **controlled flag, PPB class and tax type** (see gaps) |
| Units of measure (one base UOM per item) | Counting unit | 2b: versioned factors to base, pack and carton units | richer than legacy |
| Suppliers (legacy code, contacts, town, payment terms, blocked, credit limit), supplier items (`SUPP_ITEMS`, `SUPP_DISCOUNTS`, `CORELASTSUPPITEM`: supplier's own code, last cost, discount %, preferred supplier) | Who we buy from and at what cost | Increment 7 (prototype step 4): suppliers, contacts, supplier-SKU mapping | prototype uses this shape with dummy suppliers |
| Purchase orders (draft, open, partial, received, cancelled; expected date; line discount) | Ordering | Increment 7 (prototype step 4): PO draft → approval by a second person → issued → partial / full receipt → closed | prototype |
| Supplier invoices with lines carrying **batch and expiry** (`SUPPINV_*`) | Receiving is invoice-driven in the current system | Increment 7: goods receipt with batch, expiry, quarantine and release; invoice number captured as a reference, not an accounts-payable ledger | prototype; see BD-36 |
| Stock batches (branch, item, supplier, batch, manufacture and expiry dates, quantity on hand, unit cost, status available / expired / dead / quarantined) | Stock on hand | Increment 3 (prototype step 3): batches, ledger postings, balances per SKU, location, batch and bucket. Medina derives quantities from an append-only ledger instead of editing a quantity on the batch | prototype (core) |
| Stock movements (PO receipt, transfer in/out, sale, return, adjustment, stock take) (`STOCKTRANS`, `STKTRIN`, `STOCK_ADJUSTMENT`) | Every stock change | Increment 3 ledger postings: receipt (inc 7), sale issue (inc 6), transfers (inc 8), returns, adjustments, counts (inc 8) | receipt in prototype; rest later |
| Stock takes (`STKTAKE`) | Counts and variances | Increment 8: stock counts with reasoned adjustments | later |
| Customers (legacy code, town, route, payment terms, credit limit, blocked), credit categories (max credit days), credit codes, credit tracking | Who we sell to and on what terms | Increment 4 (customers, pricing), BD-06 credit limits | later; informs BD-06 |
| Contacts with preferred collection mode/type, best contact time, rating | How to reach a customer | Increment 5 telesales context (FR-06) | later |
| Quotations (direct, online), sales orders (from quote or prescription, with route), sales invoices (vehicle, salesman, balance due), sales credit notes | Selling | Increments 4–6 (quotes, orders, reservations, picking, dispatch); credit notes with returns (inc 8) | later |
| Sales reps and commission rates | Who sold it, and their commission | not in the PRD | **gap**: BD-35 |
| Provinces, towns, delivery routes with town order, transporters, vehicles | Delivery geography and fleet | BD-10 routes (planning, inc 10); vehicle on dispatch (inc 6) | later; partly planned |
| Prescribers, prescriptions and lines (dispensed quantity) | Dispensing against prescriptions | not in the PRD | **gap**: BD-32 |
| Tax types and rates per item | VAT | BD-05 (open); pricing (inc 4) | later |
| Customer receipts and allocations, supplier payments and allocations, payment modes and terms, accounting periods, journals (`SC_JOURNALS`, forex) | Accounts receivable, payable and general ledger | PRD defers a full general ledger; payment integrations need explicit contracts | **boundary to decide**: BD-33 |
| Backup, snapshot and selection tables (`*BAK`, `STOCKTEMP`, `SEL*`, `SM200–SM206`) | Legacy housekeeping | not migrated | — |

## What this changes

**For the 5 Dec prototype (no change of scope, better shapes):**
- Dummy suppliers follow the legacy shape: legacy code, contacts, payment terms (net days), blocked flag; supplier items with the supplier's own code, last cost, discount and a preferred flag. Real suppliers can then be imported by legacy code later.
- PO states line up with the legacy ones (draft, open, partial, received, cancelled), with Medina's approval step before a PO is issued.
- Receiving captures batch, expiry and manufacture date and the supplier's invoice number, as the current system does on supplier invoice lines.

**Gaps to decide (recorded as open business decisions):**
- **BD-32** Prescriptions and prescribers: is dispensing against prescriptions in Medina's scope?
- **BD-33** Accounting boundary: do receipts, supplier payments and journals stay in the current system (or an accounting package), or move to Medina? The PRD defers the general ledger.
- **BD-34** Controlled drugs and PPB classification: which products are controlled, and what extra rules apply (approval, register, dispensing limits)? A catalogue field is small to add; the rules are not.
- **BD-35** Sales reps and commission: in scope, and how is commission calculated?
- **BD-36** Receiving: do goods arrive against a delivery note or the supplier's invoice, and who records batch and expiry?

**For migration (BD-30):** the legacy table names above are the list of exports to request: items, suppliers and supplier items, stock batches and movements, purchase orders and supplier invoices, customers, sales orders and invoices, credit notes. Legacy codes are kept on every imported record so history maps without guessing.
