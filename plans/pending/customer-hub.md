# Customers as the central place: one customer, many modules

Status: approved 2026-12-08 (direction and Q1, Q2, Q3, Q5 as proposed; BD-56). Q4 still open, proposed default applies. Builds on slice 1 (PR #19: customers, credit, agreements,
My Tasks) and the finance designs on `finance-designs` (BD-33 sub-ledger, BD-53, BD-54; screens
F0–F12, J1–J3, P1–P4, A1–A4 in `Frontend/assets/Designs/finance-module/`).

## The idea in one paragraph

The **Customers module owns who the customer is**: identity, contacts, addresses, routes, terms,
price level, status, credit policy. Every other module (Sales, Telesales, Finance, Returns,
Dispatch, Pricing) **owns its own documents** and points at the customer by id. The **customer page
is the hub**: each module adds its own tab and its own figures to the header, so staff find
everything about a customer in one place, but each module keeps its own rules. No module copies
customer data into its own tables, except a **snapshot on a document** (an invoice keeps the name,
KRA PIN and address it was issued to, as an order line keeps its price).

## 1. Who owns what

| Thing | Owner | Others may |
| --- | --- | --- |
| Identity, KRA PIN, PPB licence, type, home branch | Customers | Read; snapshot on documents |
| Contacts (with purpose) and delivery addresses, routes | Customers | Read; Dispatch reads routes |
| Price level, payment terms | Customers | Pricing and Sales read; Finance uses terms for due dates |
| Status: active / on hold / blocked | Customers (one command, with a reason) | Finance **requests** a hold (auto-hold rules) through the same command; Sales refuses confirmation |
| Credit **limit** (policy) | Customers (finance requests, director approves) | Sales checks; Finance shows |
| Balance, ageing, payment behaviour (figures) | **Finance** once live; until then the balance upload / entry (BD-48) | Customers header and Credit tab show them |
| Open orders, reservations | Sales | Customers header "used" adds them |
| Agreements, what the customer pays | Pricing | Customer Pricing tab |
| Calls, callbacks, promises to pay | Telesales (calls), Finance (promises) | Customer Calls tab |
| Returns, deliveries | Stock control, Dispatch | Customer tabs |
| History | Audit (every module's events about the customer) | Customer History tab |

Rule: **one writer per fact.** A module that needs to change another module's fact asks that module
(a command), never writes its tables.

## 2. The customer page (hub)

Header (one call: `GET /customers/{id}/summary`, assembled from each module's figures):
code, name, status, home branch, level, terms · **credit**: limit, balance (as of), open orders,
used, available, overdue · licence expiry warning · quick actions (New order, Record payment,
Log call, Send statement, Hold).

Tabs, each shown only when its module exists and the user may read it:

| Tab | Module | Design |
| --- | --- | --- |
| Overview | Customers | S2a |
| Orders | Sales | S2b |
| Calls & callbacks | Telesales (+ Finance promises to pay) | S2c |
| Pricing | Pricing | S2d |
| Credit | Customers (policy) + Finance (figures) | S2e → F10b |
| **Account** | Finance: ledger, open invoices, unmatched payments | F9a |
| Returns | Stock control | (second canvas) |
| Deliveries | Dispatch | (D4 per customer) |
| Documents | Licence scans, signed agreements | new |
| History | Audit | S2f |

Shared parts used everywhere: the **customer picker** (T2, O2, F5, F4, returns), the **customer
chip** (name, code, status, credit available, link), and the **summary** endpoint.

## 3. The balance hand-over (upload → finance)

Today (BD-48) the balance comes from uploads or manual entry. When Finance goes live:

1. Finance imports each customer's **opening balance** (from the last upload, or the old system's
   open invoices) as opening journal entries in the sub-ledger, per customer, at a cut-over date.
2. From that date the summary reads the balance and ageing **from the sub-ledger**; balance upload
   and manual entry are switched off (kept read-only as history).
3. Auto-hold rules (F10b) start acting through the customers status command.

So the code has one **balance source** behind a port: `uploaded` now, `ledger` later. Nothing on
the customer page changes at cut-over except where the numbers come from.

## 4. Same pattern for suppliers

Suppliers (procurement) is the payables twin: supplier record owned by Procurement, bills,
payment runs and supplier ageing (P1–P4) owned by Finance, an **Account** tab on the supplier page.

## 5. Phases (each a vertical slice, after this proposal is approved)

| # | Slice | Contents | Blocked by |
| --- | --- | --- | --- |
| H1 | Hub foundation | `GET /customers/{id}/summary` with a balance-source port; tab registry on the customer page; shared customer picker and chip; licence expiry date, 30-day warning and the confirmation block (enforced when orders exist); documents tab (upload licence, agreement scans); **contacts at scale**: raise the 20-contact cap (proposed 200), add / edit / remove one contact at a time, search customers by any contact's name or phone, flags "receives statements" and "receives invoices" | PR #19 |
| H2 | Data quality | Merge two customers (keeps history, re-points documents, refused once either has finance postings unless finance approves); duplicate review queue from imports | H1 |
| H3 | Group accounts (if Q1 = yes) | Parent account for chains: one statement and one credit limit across outlets | H1, Q1 |
| — | Sales slice 2 and 3 | Orders, telesales, dispatch add their tabs through H1's registry | H1 |
| F | Finance module | Account tab (F9a), balance source switch (section 3), credit figures from the ledger, auto-hold through the status command | H1, Sales slice 3 |

## 6. Questions for the product owner

- Q1 Chains: do some customers have several outlets that pay **centrally** (one statement, one limit)?
  Proposed: not now; outlets are delivery addresses of one customer; group accounts later (H3).
- Q2 Licences: must Medina stop selling to a pharmacy whose PPB licence has expired? Proposed: warn
  from 30 days before; block confirmation after expiry (head of branch can override with a reason).
- Q3 Merge: who may merge duplicate customers? Proposed: head of branch or super admin, never once
  invoices exist unless finance approves.
- Q4 Prospects: should telesales record a caller who is not yet a customer (a "prospect" that becomes
  a customer at first order)? Proposed: no; create the customer with status active and cash terms.
- Q5 Statements and documents: send by email and WhatsApp to the contact marked "accounts"?
  Proposed: yes; each contact gets "receives statements / invoices" flags.

## Always / Never
- Always: one writer per fact; snapshots on documents; module tabs appear only when built and permitted.
- Never: another module writing customer tables; copying customer fields into module tables other
  than document snapshots; a second customer list in Finance.

## Answers (2026-12-08)
- Direction approved; build H1 before sales slice 2.
- Q1 no group accounts yet; Q2 licence warn and block with override; Q3 merge rule as proposed;
  Q5 contacts flagged for statements and invoices, sent by email or WhatsApp, **and invoices and
  statements downloadable as PDF** to print or share (Finance F3p / F9). Customers can have many contacts.
- Q4 (prospects) not answered: proposed default (no prospects) applies until decided.
