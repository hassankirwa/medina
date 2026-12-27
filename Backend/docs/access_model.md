# Access model: roles, permissions and branch scope

The tables between the GENERATED markers come from the migrated database: run `DATABASE_URL=... ./scripts/access_model.py` after changing roles. Migrations are the source of truth; a test (`permission_catalogue_matches_the_code`) keeps it equal to `medina_domain::identity::Permission`. Decisions behind this model: [ADR 0004](adr/0004-identity-strategy.md) and [ADR 0005](adr/0005-authorization-model.md).

## How access is decided

1. **Who you are**: Keycloak authenticates the person. The API checks the access token's signature, issuer, audience and lifetime, then finds the Medina user linked to the token's issuer and subject.
2. **Which organization**: the user's active membership. A user in several organizations sends `X-Organization-Id`.
3. **What you may do**: the union of your roles' permissions.
4. **Where you may do it**: branch-scoped permissions work only at branches you are granted (or at every branch if you have `all_branches`). Organization-scoped permissions do not depend on branches.

Access is loaded from the database on every request. A change (new role, removed branch, suspension) takes effect on the user's next request, without waiting for their token to expire.

## Medina's teams

Provided by the product owner (BD-25). Main and every branch use the same roles; **where** a person acts is set by their branch grants. More roles will be added as Medina supplies them.

| Team | Role | At main | At a branch |
| --- | --- | --- | --- |
| Telesales team | `telesales_agent` | ✓ | ✓ |
| Normal sales | `sales_clerk` | ✓ | ✓ |
| Procurement | `procurement_officer` | ✓ (buying is central) | |
| Finance team | `finance_officer` | ✓ | ✓ |
| Warehouse team | `warehouse_operator` | ✓ | ✓ |
| Receiving | `receiving_clerk` | ✓ | ✓ |
| Verification | `receiving_verifier` | ✓ | ✓ |
| Head of branch | `branch_manager` | ✓ (head of main) | ✓ |
| Overall head / director | `director` | organization-wide | |

Other roles kept from the PRD: `system_admin` (users, branches and sessions only), `sales_supervisor`, `stock_planner`, `quality_officer`, `branch_operator`, `auditor`.

**There is no catalogue steward role** (BD-46, product owner, 2026-12-07; it replaces BD-38). Catalogue work is done by Medina's own roles: procurement officers, warehouse operators and heads of branch draft products, SKUs and packaging and stage import files (`catalogue.draft`, `imports.stage`); heads of branch approve catalogue records and imports (`catalogue.approve`, `imports.approve`); the super administrator holds all of it. These permissions are organization-wide, so a head of any branch can approve. The four-eyes rule (ADR 0009) still applies per record: nobody approves a catalogue record they drafted, edited or submitted.

### Who approves what (maker–checker)

| Action | Recorded or requested by | Approved by |
| --- | --- | --- |
| Goods received | Receiving clerk, warehouse | Receiving verifier, quality officer (release or hold) |
| Purchase order | Procurement | Director |
| Branch stock request | Head of branch, branch operator, planner | Head of **main** (`transfers.approve` is checked at the supplying branch), director |
| Stock count variance | Counters (warehouse, branch operator, head of branch) | Head of that branch, director |
| Adjustment, write-off | Head of branch | Director (approval rule in ADR 0007) |
| Price override on an order | Telesales, sales clerk (request) | Sales supervisor, head of branch (`pricing.override` at the selling site) |
| Sales order over the credit limit | Whoever confirms it (with a reason) | Head of the selling branch (`sales.order.approve_exception`) or the director (`customers.credit.approve`); never the maker (BD-06) |
| Sales order for a customer whose licence expired | Whoever confirms it (with a reason) | Head of the selling branch (`sales.order.approve_exception`), never the maker (BD-56) |
| Pricing rules (2% / 10% …) | Finance | Director (settings approval, ADR 0007) |
| Replenishment suggestions | Stock planner | Director |
| Catalogue record (product, SKU, packaging) | Procurement, warehouse, head of branch | Head of branch, super admin (never the one who drafted it) |
| Legacy import | Procurement, warehouse or head of branch stages it; a head of branch approves the mapping | Director commits |
| Credit note | Finance (any reason); sales supervisor (damage, short delivery, at their sites) | Director (`finance.approve`), never the maker (also a check in the database) |
| Bad-debt write-off (finance) | Finance (`finance.manage`, gate Q3); collections staff suggest by a note | Director (`finance.approve`), never the requester (also a check in the database) |

Where one role holds both sides (e.g. a head of branch can record a count and approve counts), the workflow refuses approval by the same person who recorded the document. That is the no-self-approval rule in ADR 0007, enforced per document.

Stock counts (ADR 0018, 2026-12-15) now use `inventory.count.post` (start, count, submit) and `inventory.count.approve` (start, review, recount, approve, cancel, lift the freeze); approval is refused to anyone who counted a line or submitted the count.

<!-- GENERATED: roles and permissions -->

## Roles

| Role | Code | Responsibilities |
| --- | --- | --- |
| System administrator | `system_admin` | User access, branch setup, configuration. Cannot post stock or erase history. |
| Director | `director` | Overall head: organization-wide approvals and read access to every branch |
| Head of branch | `branch_manager` | Runs a branch (or main): approves its counts, adjustments, transfers and sales exceptions |
| Telesales agent | `telesales_agent` | Customer lookup, quotes, orders and callbacks in assigned branches |
| Sales clerk | `sales_clerk` | Counter and walk-in sales at their branch |
| Sales supervisor | `sales_supervisor` | Commercial exceptions, order approvals and price overrides |
| Procurement officer | `procurement_officer` | Supplier records and draft purchase orders |
| Finance officer | `finance_officer` | Customer and supplier accounts, payments, statements, pricing rules |
| Warehouse operator | `warehouse_operator` | Pick, dispatch, count and receive |
| Receiving clerk | `receiving_clerk` | Records goods that arrived: quantities, batches, expiry, condition |
| Receiving verifier | `receiving_verifier` | Checks receipts against purchase order and supplier invoice; releases or holds stock |
| Quality officer | `quality_officer` | Release, block and disposition stock |
| Branch operator | `branch_operator` | Assigned branch stock, transfer requests and receipt |
| Stock planner | `stock_planner` | Replenishment and supply recommendations |
| Auditor | `auditor` | Read-only evidence; no mutation privileges |
| Balance approver | `balance_approver` | Confirms the use of a customer's balance received at another branch |
| Super administrator | `super_admin` | Every permission in the system. Still audited, and still cannot approve their own work. |

## Permission matrix

Key: Admin = `system_admin`, Dir = `director`, Head = `branch_manager`, Tele = `telesales_agent`, Sales = `sales_clerk`, Sup = `sales_supervisor`, Proc = `procurement_officer`, Fin = `finance_officer`, WH = `warehouse_operator`, Recv = `receiving_clerk`, Verif = `receiving_verifier`, QA = `quality_officer`, BrOp = `branch_operator`, Plan = `stock_planner`, Aud = `auditor`, BalAp = `balance_approver`, Super = `super_admin`.

| Permission | Scope | Admin | Dir | Head | Tele | Sales | Sup | Proc | Fin | WH | Recv | Verif | QA | BrOp | Plan | Aud | BalAp | Super |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `accounts.read` | organization |  | ✓ |  |  |  |  |  | ✓ |  |  |  |  |  |  | ✓ |  | ✓ |
| `audit.read` | organization | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |  | ✓ |
| `catalogue.approve` | organization |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `catalogue.draft` | organization |  |  | ✓ |  |  |  | ✓ |  | ✓ |  |  |  |  |  |  |  | ✓ |
| `catalogue.read` | organization |  | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  | ✓ |
| `compliance.manage` | organization | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `compliance.read` | organization | ✓ | ✓ |  |  |  |  |  | ✓ |  |  |  | ✓ |  |  | ✓ |  | ✓ |
| `customers.block` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `customers.credit.approve` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `customers.credit.manage` | organization |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `finance.approve` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `finance.collections` | organization |  |  |  | ✓ |  | ✓ |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `finance.manage` | organization |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `finance.payment_checker.approve` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `finance.payment_checker.manage` | organization |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `finance.read` | organization |  | ✓ |  |  |  |  |  | ✓ |  |  |  |  |  |  | ✓ |  | ✓ |
| `identity.session.revoke` | organization | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `identity.user.manage` | organization | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `identity.user.read` | organization | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |  | ✓ |
| `imports.approve` | organization |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `imports.commit` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `imports.stage` | organization |  |  | ✓ |  |  |  | ✓ |  | ✓ |  |  |  |  |  |  |  | ✓ |
| `organization.branch.manage` | organization | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `planning.replenishment.run` | organization |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |  |  | ✓ |
| `planning.suggestion.approve` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `pricing.approve` | organization |  | ✓ |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `pricing.manage` | organization |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `procurement.po.approve` | organization |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `procurement.po.draft` | organization |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  |  | ✓ |
| `procurement.po.read` | organization |  | ✓ |  |  |  |  | ✓ | ✓ |  | ✓ | ✓ |  |  | ✓ | ✓ |  | ✓ |
| `procurement.supplier.manage` | organization |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  |  | ✓ |
| `warehouse.products.flag` | organization |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |  |  |  |  | ✓ |
| `customers.balance.approve` | branch |  | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  | ✓ | ✓ |
| `customers.balance.override` | branch |  | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `customers.balance.use` | branch |  |  | ✓ | ✓ | ✓ |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `customers.hold` | branch |  |  | ✓ |  |  | ✓ |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `customers.manage` | branch |  |  | ✓ | ✓ | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `customers.payment.check` | branch |  |  | ✓ | ✓ | ✓ |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `customers.payment.confirm` | branch |  |  | ✓ | ✓ | ✓ |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `customers.read` | branch |  | ✓ | ✓ | ✓ | ✓ | ✓ |  | ✓ |  |  |  |  |  |  | ✓ |  | ✓ |
| `finance.counter` | branch |  |  | ✓ |  | ✓ |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `finance.credit_note.raise` | branch |  |  |  |  |  | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `finance.payment_accounts.manage` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `finance.refund.approve_cash` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `finance.refund.request` | branch |  |  | ✓ | ✓ | ✓ |  |  | ✓ |  |  |  |  |  |  |  |  | ✓ |
| `finance.till.close` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `inventory.adjust.post` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `inventory.batch.read` | branch |  | ✓ | ✓ |  |  | ✓ |  |  | ✓ |  | ✓ | ✓ | ✓ |  | ✓ |  | ✓ |
| `inventory.count.approve` | branch |  | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `inventory.count.post` | branch |  |  | ✓ |  |  |  |  |  | ✓ |  |  |  | ✓ |  |  |  | ✓ |
| `inventory.dispatch.post` | branch |  |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  | ✓ |
| `inventory.issue.post` | branch |  |  |  |  | ✓ |  |  |  | ✓ |  |  |  |  |  |  |  | ✓ |
| `inventory.pick` | branch |  |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  | ✓ |
| `inventory.quality.confirm` | branch |  |  | ✓ |  |  |  |  |  |  |  | ✓ | ✓ |  |  |  |  | ✓ |
| `inventory.quality.release` | branch |  |  |  |  |  |  |  |  |  |  | ✓ | ✓ |  |  |  |  | ✓ |
| `inventory.receive.post` | branch |  |  |  |  |  |  |  |  | ✓ | ✓ |  |  |  |  |  |  | ✓ |
| `inventory.reserve` | branch |  |  |  | ✓ | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `inventory.rules.manage` | branch |  | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `inventory.stock.read` | branch |  | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |  | ✓ |
| `inventory.writeoff.post` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `pricing.override` | branch |  |  | ✓ |  |  | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `pricing.quote` | branch |  |  | ✓ | ✓ | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `sales.callback.manage` | branch |  |  | ✓ | ✓ |  | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `sales.order.approve_exception` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `sales.order.confirm` | branch |  |  | ✓ | ✓ | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `sales.order.create` | branch |  |  | ✓ | ✓ | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  | ✓ |
| `transfers.approve` | branch |  | ✓ | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `transfers.dispatch` | branch |  |  |  |  |  |  |  |  | ✓ |  |  |  |  |  |  |  | ✓ |
| `transfers.receive` | branch |  |  | ✓ |  |  |  |  |  | ✓ |  |  |  | ✓ |  |  |  | ✓ |
| `transfers.request` | branch |  |  | ✓ |  |  |  |  |  |  |  |  |  | ✓ | ✓ |  |  | ✓ |
| `warehouse.bins.manage` | branch | ✓ |  | ✓ |  |  |  |  |  |  |  |  |  |  |  |  |  | ✓ |
| `warehouse.labels.print` | branch | ✓ |  | ✓ |  |  |  |  |  | ✓ |  |  |  | ✓ |  |  |  | ✓ |
| `warehouse.stock.move` | branch |  |  | ✓ |  |  |  |  |  | ✓ |  |  |  | ✓ |  |  |  | ✓ |

### Unassigned permissions

None.

<!-- END GENERATED -->

## Pricing visibility (BD-43, provisional)

| What | Who |
| --- | --- |
| Selling prices (`/skus/{id}/prices`, price history, wholesale price on the products list) | `pricing.manage`, `pricing.approve`, or `pricing.quote` at the branch read |
| Cost, markup, margin, minimum price, flags, stock and batch value at cost | `pricing.manage` or `pricing.approve` only (finance, director, super admin). Not `catalogue.approve`, not `pricing.quote`; null for everyone else |
| Price change requests: read | `pricing.manage` or `pricing.approve` |
| Price change requests: draft, edit, submit, withdraw | `pricing.manage` |
| Price change requests: approve, reject | `pricing.approve`, never the drafter, an editor or the submitter (`SELF_APPROVAL`) |

## Customers (plan `sales-customers`, 2026-12-07)

| What | Who |
| --- | --- |
| Read every customer of the organization, their history and delivery routes | `customers.read` at any one granted branch (telesales at the main warehouse serve branch customers) |
| Create and edit a customer | `customers.manage` at its home branch, and at the new one when it moves; any branch for the walk-in account (no home branch). Telesales agents and sales clerks hold it as well as supervisors and heads of branch |
| Put on hold, release | `customers.hold` at the home branch: finance, head of branch, sales supervisor |
| Block, unblock | `customers.block`: director |
| Add, edit or remove one contact | As editing the customer: `customers.manage` at its home branch, with the customer's version |
| Read and download a customer's documents | `customers.read` |
| Upload a customer document | `customers.manage` at its home branch |
| Remove a customer document | Its uploader, or a super administrator (who must still read customers) |
| See the age bands in the customer summary | `customers.credit.manage` or `customers.credit.approve` (BD-51); every reader sees limit, balance, used, available and overdue |

Every status change needs a reason, kept on the customer while it is on hold or blocked and in the audit event always.

## Sales orders (plan `sales-orders` phase 2, 2026-12-08)

| What | Who |
| --- | --- |
| Read orders and the backorder list | `sales.order.create`, `sales.order.confirm`, `sales.order.approve_exception` or `pricing.override` at the selling site; `customers.credit.approve` holders read every site |
| Create, edit, cancel a draft | `sales.order.create` at the selling site (telesales agent, sales clerk, sales supervisor, head of branch) |
| Confirm, cancel a confirmed line or order, extend a hold, allocate a backorder | `sales.order.confirm` at the selling site |
| Decide a price exception | `pricing.override` at the selling site (sales supervisor, head of branch) |
| Decide a credit exception | `sales.order.approve_exception` at the selling site (head of branch) or `customers.credit.approve` (director) |
| Decide a licence exception | `sales.order.approve_exception` at the selling site (head of branch) |

Nobody who created, edited or confirmed the order decides its exceptions; the database checks this as well. Migration `20261212000002` removes `sales.order.approve_exception` from the sales supervisor (BD-06: supervisors approve prices only). No new permission. Rule 7 (telesales sell main-warehouse stock) holds through branch grants: an order can only be written at a site where the user holds `sales.order.create`.

## Telesales calls and callbacks (plan `sales-orders` phase 4, 2026-12-08)

| What | Who |
| --- | --- |
| Start a call, list calls and callbacks, the call desk, schedule, reschedule, start, complete or cancel a callback | `sales.callback.manage` at the call's or callback's site (telesales agent, sales supervisor, head of branch) and `customers.read` for the customer |
| End a call | Only the agent who started it |
| Be assigned a callback | Holders of `sales.callback.manage` at its site |

No new permission. Calls and callbacks at a site where the caller does not hold `sales.callback.manage` answer 404. Orders taken in a call are ordinary sales orders with their own checks (rule 7: telesales sell from the sites their branch grants allow).

## Picking (plan `sales-delivery` phase 1, 2026-12-09)

| What | Who |
| --- | --- |
| Create a pick list, pick or short a line | `inventory.pick` at the list's site (warehouse operator; super admin) |
| Read pick lists | `inventory.pick` or `inventory.stock.read` at the site; lists at other sites answer 404 |
| Post `sales_pick` (through a pick only) | `inventory.pick`; `sales_dispatch`, `sales_delivery`, `delivery_return` (phase 2, through a run) need `inventory.dispatch.post` |

No new permission and no grant changed: `inventory.pick` already existed for the warehouse team. A sales clerk does not pick. The pick consumes the order's reservations as part of the pick, so it needs no `sales.order.confirm`.

## Packing, delivery runs and hand-over (plan `sales-delivery` phase 2, 2026-12-09)

| What | Who |
| --- | --- |
| Read a warehouse order, its delivery note, the board and the Ready list | Any of `inventory.pick`, `inventory.dispatch.post`, `inventory.issue.post`, `inventory.stock.read`, `sales.order.create`, `sales.order.confirm`, `sales.order.approve_exception`, `pricing.override` at the order's site; other sites answer 404 |
| Packing check, send back | `inventory.pick` at the site, never by a picker of the units (G4, also in the database); a head of branch (`sales.order.approve_exception`) may pack their own pick with an override reason |
| Plan, change and dispatch a run; record stop outcomes; keep a scan | `inventory.dispatch.post` at the run's site (warehouse operator) |
| Read runs and scans | As reading a warehouse order, at the run's site |
| Counter hand-over of a collect order | `inventory.issue.post` at the site (sales clerk, warehouse operator) |
| Cancel an order with picked or packed stock (it returns to the shelf, `pick_return`) | The order's cancel right as before (`sales.order.create` or `sales.order.confirm` at the selling site); the return posting goes with it |
| My Tasks `short_pick` notice (G2) | `pricing.override` at the selling site (sales supervisor, head of branch) |
| My Tasks `delivery_run` notice (G13) | `sales.order.approve_exception` at the run's site (head of branch) |

No new permission and no grant changed. Posting kind `pick_return` maps to `inventory.pick` in the posting service, like `sales_pick`.

## Invoices and credit notes (plan `finance` phase 7, 2026-12-10)

| What | Who |
| --- | --- |
| Read invoices, deliveries ready to invoice, invoice PDFs and share links | `finance.read`, `finance.manage` or `finance.approve`; a holder of `finance.credit_note.raise` reads one invoice at their site and lists one of their sites' invoices (`site_id` required), to find the invoice to credit |
| Generate drafts, issue (one or in bulk), cancel a draft | `finance.manage` (gate Q1: no second approver) |
| Invoicing settings and product tax overrides | Propose with `finance.manage`; approve or send back with `finance.approve`, never the maker (governed settings) |
| Raise, edit, submit a credit note | `finance.manage` for any reason; `finance.credit_note.raise` at the invoice's site for damage or short delivery only (Q2); only the maker edits and submits |
| Approve (posts it) or send back a credit note | `finance.approve`, never the maker |
| Cancel a credit note before posting | Its maker, or `finance.manage` |
| Read credit notes | Finance readers all; `finance.credit_note.raise` the notes of their sites (others answer 404) |
| My Tasks `credit_note` | `finance.approve` (director) |
| My Tasks `deliveries_to_invoice` notice | `finance.manage` (finance officer) |

| Organization document details (`/settings/organization-documents`) | Read `finance.read`, `finance.manage` or `finance.approve`; draft `finance.manage`; decide `finance.approve`, never a maker. The approved details (`GET /organization/document-details`): any signed-in member, for printing branded documents |

New permission `finance.credit_note.raise` (branch scope), granted to `sales_supervisor` (and super admin through the grant trigger), migration `20261221000003_credit_notes.sql`.

## Credit control and write-offs (plan `finance` phase 8.1–8.4, 2026-12-10)

No new permission.

| What | Who |
| --- | --- |
| Credit control rules (`/settings/finance-credit-control`) | Read `finance.read`, `finance.manage` or `finance.approve`; draft `finance.manage`; decide `finance.approve`, never a maker |
| Auto-hold and auto-release of a customer | The service `service:credit-rules` (the worker), through the Customers command only; never a blocked customer or a person's hold. People hold and release with `customers.hold` as before |
| Request a write-off, add evidence, reverse a posted one | `finance.manage` |
| Approve (posts it) or reject a write-off | `finance.approve`, never the requester |
| Withdraw a write-off | Its requester, or `finance.manage` |
| Read write-offs and their evidence | `finance.read`, `finance.manage` or `finance.approve` |

## Collections, credit profile and credit tasks (plan `finance` phase 8.5, 8.6, 2026-12-10)

No new permission.

| What | Who |
| --- | --- |
| Log a collection call (`purpose = collections`), schedule a collection callback | `finance.collections` (finance officer, telesales agent, sales supervisor), at the customer's home branch only; never an order |
| Read collection calls and callbacks | Every `finance.collections` holder, and `sales.callback.manage` at their site |
| Be assigned a collection callback or a customer's collections | Holders of `finance.collections` |
| Assign a customer, record a promise to pay, add a note | `finance.collections` |
| Read the worklist, promises and notes | `finance.collections`, `finance.read`, `finance.manage` or `finance.approve` |
| Credit profile (F10b) | `finance.read`, `finance.manage`, `finance.approve`, `customers.credit.manage` or `customers.credit.approve` (BD-51) |
| My Tasks: credit hold | `finance.manage`, and the head of the customer's home branch (`sales.order.approve_exception` there) |
| My Tasks: broken promise | The customer's collections assignee, and `finance.manage` |
| My Tasks: write-off | `finance.approve`, never the requester |
| Stamping a promise broken | The service `service:credit-rules` |

## Safeguards

- **No self-service escalation.** Users cannot change their own roles, branch scope or membership status.
- **At least one user administrator.** A change that would leave the organization without an active, linked member holding `identity.user.manage` is refused (`409 INVALID_STATE`). Concurrent changes are serialized per organization.
- **Hidden scope.** Branches outside your scope, and every record of another organization, return `404`, as if they did not exist. Branches in your organization that you can see but not act on return `403`.
- **Database-enforced isolation.** Branch grants, locations and working branches use composite `(organization_id, id)` foreign keys, so a cross-organization reference is impossible even through direct SQL.
- **Audited.** Every invitation, access change, suspension, session revocation, branch/location change and account link writes an append-only audit event recording the actor, Keycloak session, request ID and before/after values.

