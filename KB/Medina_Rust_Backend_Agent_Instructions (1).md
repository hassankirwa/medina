# Medina Remedies Rust Backend Implementation Instructions

## 1. Mission and execution contract

You are the AI coding agent implementing Medina Remedies' product catalogue, packaging, batch inventory, telesales stock lookup, central procurement and branch replenishment backend in Rust and PostgreSQL. Build working software, migrations, API documentation, automated tests and operating instructions. Do not stop at a scaffold, architecture proposal, mocked endpoints or TODO implementations.

This specification covers these connected backend modules. Full accounting, payroll, clinical prescribing, telephony infrastructure and frontend implementation are outside this assignment. Provide documented integration boundaries for customer pricing, sales orders and authentication where an existing system owns them.

Before coding, inspect the repository, AGENTS.md, existing architecture, migrations, authentication and tests. Extend established compatible conventions instead of creating a competing application. If the repository is empty, create the workspace described below. Record assumptions and actual progress in IMPLEMENTATION_STATUS.md. Do not claim a test passed unless it ran successfully.

Proceed with reversible implementation decisions. Ask only for missing business decisions that prevent safe stock posting or migration cutover. Continue independent implementation while such decisions are unresolved. Never deploy to production, import opening balances or contact suppliers merely because this document describes those workflows.

Use the provided report as legacy evidence, not as a verified medicine reference. Never infer ingredient composition, concentration, manufacturer or pack conversion from a familiar brand name. Do not build automatic clinical substitution.

## 2. Business context and verified source evidence

Medina has a main warehouse and branches. Procurement is consolidated at the main warehouse using demand from branches. Goods are transferred to branches when needed. Telesales must locate an exact product quickly, see stock by location and quote the customer's applicable price in a clearly stated unit.

Source: rptStockandSalesValuationneo 10TH NOV 26(1).xls, stock sheet rptStockandSalesValuationneo.rp. The stock sheet contains 1,368 distinct legacy item codes. A second profit-analysis sheet is a separate report, not additional opening stock. Preserve both sheets as distinct source datasets.

| Legacy code | Original description | Mapping requirement |
| --- | --- | --- |
| A0119 | AMOXICILLIN 500MG CAPS 100S GEN | Name, 500 mg, capsule, apparent pack quantity 100; manufacturer and balance unit require verification |
| A0556 | AZITHROMYCIN (AGYCIN)250MG TABS*6 | Generic label, brand Agycin, 250 mg, tablet, apparent pack quantity 6 |
| A0558 | AMOXICLAV 228MG/5ML 70ML [KAMOX] | Preserve wording; verify brand identity, individual ingredients, concentration and presentation |
| P9662 | PARACETAMOL SUSP 60ML(TRUMOL) | Brand Trumol, suspension and apparent 60 mL contents; concentration missing |
| F0065 and F0152 | FLAMOX ORAL SUSP 250MG/5ML 100ML | Same description under different codes; investigate before any merge |
| P0030 and P0405 | PARACETAMOL 500MG BLISTER TABS 100S | Same description under different codes; investigate before any merge |
| S0189 | SYRINGES 5ML WITH 100S | Device attributes and packaging require separate fields |

The report does not establish whether A0119 stock balance 156 means packs or capsules. Do not convert or post it until approved mapping establishes its unit. It also does not provide a complete batch, expiry or branch allocation dataset. Do not fabricate that information.

## 3. Recommended stack and boundaries

Default to a modular monolith: Rust stable, Tokio, Axum, SQLx with PostgreSQL, Serde, rust_decimal, UUID identifiers, tracing and an OpenAPI generator compatible with the chosen dependencies. Use PostgreSQL search initially. Avoid adding Redis, Elasticsearch, Kafka or microservices without demonstrated need.

Select mutually compatible supported versions during implementation, verify API usage against official documentation, commit Cargo.lock and record the toolchain. These are architectural choices, not claims about current package versions.

Use HTTP JSON APIs under /api/v1, a separate worker binary, and a command-line import/reconciliation tool. Run API and worker from the same workspace. PostgreSQL is the source of truth. Use a transactional outbox for reliable asynchronous events. The system is online-first: a failed network call must not appear successful, and a retry must not duplicate stock movement.

Suggested Cargo workspace:

```text
Cargo.toml
Cargo.lock
rust-toolchain.toml
crates/api/
crates/application/
crates/domain/
crates/infrastructure/
crates/worker/
crates/cli/
migrations/
tests/integration/
tests/fixtures/
docs/
docker-compose.yml
.env.example
IMPLEMENTATION_STATUS.md
```

Domain contains quantities, identifiers, state transitions and rules. Application owns use cases and transaction orchestration. Infrastructure owns SQLx repositories, transactions, integrations and outbox delivery. API owns request validation, authentication extraction and response mapping. Keep HTTP types out of domain code. Prefer a few clear modules over generic repository abstractions that obscure transactions.

## 4. Product identity model

Implement the hierarchy: generic formulation, specific product, inventory pack/SKU, batch, location balance. Keep a separate non-medicine attribute model.

| Entity | Required content and rules |
| --- | --- |
| organizations | Medina as an organization; put organization_id on business data for isolation and future reuse |
| branches | Code, name, timezone, active state; belong to organization |
| locations | Warehouse/branch/store/bin/transit, parent location, branch, active state; controlled inventory dimensions |
| ingredients | Canonical name, approved aliases, optional salt/chemical detail; preserve exact verified identity |
| formulations | Dosage form, route, release type, verification status and display label |
| formulation_ingredients | Ingredient plus structured strength numerator/denominator and measurement units; multiple rows for combinations |
| brands | Commercial name, aliases; brand alone never identifies stock |
| manufacturers | Manufacturer identity; supplier is a different entity |
| products | Formulation link for medicines, optional brand, manufacturer, category, verified label, status and category-specific attributes |
| skus | Product, stock code, base UOM, presentation type, contents, break-pack policy, approval state, version |
| sku_uoms | SKU-specific transaction unit, exact conversion to base, ordering multiple, sale/purchase flags, effective version |
| barcodes | Barcode text, symbology if known, SKU and UOM; validate ambiguity and preserve leading zeros |
| aliases | Searchable alias with owner type/id, source and approval state |
| legacy_item_mappings | Source system, source code, SKU, approved source-balance UOM, decision, reviewer and provenance |
| suppliers and supplier_items | Supplier code, exact SKU, supplier pack/UOM, price terms, lead time, minimum order and active dates |

Do not equate an ingredient family with an exact formulation. Different strengths, concentrations, forms, routes or release types remain distinct. Strength units such as mg and mL are measurement units; tablet, bottle and box are inventory units. Do not put them in one interchangeable conversion table.

Store strength as typed quantities: numerator amount/unit and optional denominator amount/unit. Store each ingredient separately for combinations. Capture bottle volume, tube weight, count and inhaler dose count as separate presentation attributes. Require category-specific fields for a verified product. A device needs attributes such as capacity, size, gauge, sterility and needle inclusion where applicable, not invented active ingredients.

Generic-labelled products must still be identifiable by manufacturer. Brand may be null. Unknown manufacturer is allowed in staging but requires explicit review before operational activation according to policy.

Use stable UUIDs and a human stock code generated independently of mutable names. Preserve legacy codes such as A0556. Generate display names from approved fields, while retaining original labels verbatim. Do not auto-merge on display name.

Enforce organization-scoped uniqueness for stock codes, source-system legacy codes and barcodes where their lookup must be unambiguous. Candidate duplicate detection should compare normalized identity fields but require human approval. Use composite foreign keys or equivalent database constraints to prevent cross-organization references, not only application filters.

## 5. Packaging and exact quantities

Choose one base stock unit per SKU before posting any movement. Discrete base quantities are integral. Use checked integer arithmetic for them. If measured stock is explicitly enabled, use fixed-scale decimals with a documented scale and reject excess precision. Never use floating point for quantities, prices or costs. Serialize decimals as JSON strings.

Define conversion factors using positive integer numerator/denominator or exact fixed decimals with validation. The converted base quantity must be representable in the SKU's permitted quantum. Do not round stock quantities silently.

Illustrative verified test fixture, not a verified fact from the report:

| SKU unit | Conversion |
| --- | --- |
| Capsule | 1 base capsule |
| Pack of 100 | 100 base capsules |
| Carton of 20 packs | 2,000 base capsules |

Receiving 10 packs then selling 25 capsules leaves 975 capsules. Display 9 full-pack equivalents plus 75 capsules. This arithmetic does not prove that nine physically sealed packs remain. If break-pack control or sealed-pack availability matters, implement package instances/open-pack state and maintain it transactionally. Do not infer sealed packaging from division alone.

A 60 mL sealed bottle normally has base unit bottle and contents 60 mL. Do not convert bottle stock to mL unless measured issue has been explicitly configured. A 60 mL and 100 mL presentation are distinct SKUs. Different commercial manufacturer presentations are distinct SKUs even when their contents can be expressed in the same base unit. An outer transport carton of identical packs may be an additional UOM.

Record entered quantity, entered UOM, conversion version, conversion snapshot and resulting base quantity on every document and movement. Prevent changing base unit after stock or history exists. Version conversions; never reinterpret historical postings after a pack edit. Reject sale/purchase quantities violating break-pack rules or ordering multiples.

## 6. Batch and inventory database model

Implement these additional tables with typed foreign keys, timestamps, organization scope, database checks and appropriate indexes:

- batches: SKU, manufacturer lot text, manufacture date if known, expiry date, verification state and provenance. Lot text is not globally unique. Define expiry precision and handling explicitly; a month-only expiry requires an approved interpretation rule and original value retention.
- inventory_documents and inventory_document_lines: typed source documents, state, source/destination, entered quantities, UOM/conversion snapshots, references and versions.
- inventory_postings: immutable posted transaction header, source document, type, actor, timestamp, reversal reference and unique posting key.
- inventory_entries: immutable signed base-quantity deltas by posting, line, SKU, batch, location and stock bucket, with cost snapshot/reference.
- stock_balances: materialized base quantity by organization, SKU, batch, location and bucket, maintained in the same transaction as entries.
- reservations and reservation_allocations: order line, batch/location allocation, quantity, expiry, status and committed/released consumption.
- purchase_orders, receipt_lines, transfer_lines, stock_counts and return_lines: dedicated workflow fields linked to common documents rather than one unvalidated JSON blob.
- cost_layers and cost_allocations: receipt-derived layers and issue attribution supporting valuation and transferred cost.
- idempotency_records: scope, key, request hash, result reference/status and retention policy.
- audit_events: actor, action, object, reason, safe before/after changes and correlation ID.
- outbox_events: event ID, payload version, aggregate ID, delivery state, attempts and next retry time.

Inventory buckets are mutually exclusive: available, quarantine, damaged and expired, with other approved blocked buckets if needed. Reserved is an allocation against available stock, not a second physical bucket. Transit is a location type. Avoid representing the same quantity in multiple buckets or both source and transit locations.

For a physical location:

```text
on_hand = sum(all physical buckets)
available_to_promise = available_bucket_quantity - active_reservations
unavailable = quarantine + damaged + expired + other_blocked
```

Report transit separately from branch/warehouse on-hand. Calculate purchase-order outstanding separately; it is not stock on hand.

Block invalid states with PostgreSQL checks where possible. Balance dimensions are NOT NULL; unknown-batch staging records are not silently turned into operational batches. Protect ledger tables against UPDATE/DELETE using database privileges and/or triggers. Corrections use new reversing and replacement transactions with reasons. Catalogue deactivation must not delete history.

## 7. Atomic stock posting and concurrency

All stock-changing workflows must use one application posting service and one PostgreSQL transaction. Do not permit controllers, imports, workers or admin scripts to bypass it.

Posting algorithm:

1. Authenticate, authorize organization/branch/action and validate the command.
2. Claim an organization/action-scoped idempotency key with a request hash. Concurrent claims must serialize through a unique constraint; same key with changed payload returns a conflict. A retry after commit returns the original result, including after an interrupted HTTP response.
3. Lock and revalidate the source document state/version. Gather all affected balance and allocation keys; create missing balance rows safely, then lock in deterministic order. Revalidate batch eligibility and location restrictions inside the transaction.
4. Apply exact UOM conversion and quantity rules. Reserve/issue only from available stock and account for all active reservations. Expired reservations must be released under the same lock before their stock can be reused.
5. Apply the workflow-specific conservation rules. Internal transfers and bucket changes have net quantity zero per SKU across their paired entries. Supplier receipts and customer issues use explicit external source/sink semantics. Enforce nonnegative internal stock and reservation bounds.
6. Write posting, entries, balance changes, cost allocations, document transitions, audit event and outbox rows atomically. Protect against posting the same document twice with database uniqueness as well as state validation.
7. Commit, then return the persisted result. Publish asynchronous events only from committed outbox rows.

Use explicit row locks/conditional updates and test isolation behavior with real PostgreSQL. Retry deadlock/serialization failures with bounded backoff and the same logical idempotency key. Never hold a database transaction open while calling external services.

Use database time for reservation expiry. Expiry workers and issue endpoints must use the same locking order. A competing expiry, cancellation, reservation or sale must never oversell. FEFO allocations may span batches; resolve ties deterministically. Recheck expiry at issue time even when previously reserved. Operational availability must exclude expired batches immediately even if the expiry worker is delayed.

## 8. Required workflows

### Catalogue onboarding

Create draft, attach evidence, validate identity and packaging, flag duplicates, approve, activate. Operational endpoints must reject unapproved/incomplete SKUs. Catalogue edits to identity or conversion after transactions require a controlled version or new SKU rather than rewriting history. Record the reviewer and change reason.

### Procurement and receiving

Implement purchase order draft, submitted, approved, partially received, fully received, cancelled and closed states with permitted transitions. Cancellation affects only outstanding quantities and never removes receipts.

Receive against an exact PO line/SKU/UOM, capture manufacturer lot and expiry, validate quantities and over-receipt policy, and post initially to quarantine where inspection is required. Partial receipt and supplier bonus quantity must be explicit; bonus stock has its own quantity and cost allocation treatment. Inspect and release approved quantities or block them with reasons. Supplier returns reference the original receipt and cannot exceed eligible unreturned stock.

### Reservation and sales integration

Create stock reservations for an exact order line/SKU, allocate eligible batches by FEFO, set an expiry, and support partial fulfillment explicitly. Commit a reservation exactly once into an issue, or release/cancel it. Issue direct sales only under a documented permission and the same availability checks. Cancellation after issue requires a return/reversal workflow rather than merely releasing a reservation.

### Branch transfer

Implement draft, requested, approved, partially dispatched, dispatched, partially received, received, cancelled and closed-with-discrepancy transitions as applicable. Quantities, rather than a status label alone, determine remaining dispatch and receipt quantities.

Dispatch moves stock from source to a transit location while preserving SKU, batch, expiry and carrying cost. Receipt moves only confirmed quantities from transit to destination. Support split batches, partial receipts and multiple dispatches. Lost/damaged discrepancies require a reason and authorized resolution. Once dispatched, cancellation cannot put stock back without a physical return transaction. Prevent receiving more than outstanding dispatched quantity.

### Returns, adjustments and counts

Customer returns reference the original issue and batch, limit cumulative returned quantity, and enter quarantine until reviewed. Record condition and disposition. Prevent posting returns against a different SKU or unrelated batch.

Stock counts capture scope and a count cutoff/snapshot. Either freeze affected stock or account for movements between snapshot and approval; a naive current-minus-count calculation is unacceptable. Require approval for variance posting. Adjustments and write-offs require reason codes and role authorization. Posted errors are reversed through compensating entries only when downstream stock and document constraints permit it; otherwise use an authorized corrective workflow.

## 9. Inventory valuation and customer pricing

Use an explicitly documented initial cost method: FIFO receipt cost layers, preserved through internal transfers. FEFO determines physical batch selection; FIFO cost layers are consumed within the selected eligible batch/location. Define how these choices interact and test the accounting result. If the existing business requires moving average, implement it as an approved alternative before cutover, not a silent change.

Use fixed decimal currency amounts with currency code KES initially. Preserve high precision unit cost and round posted monetary totals using a documented rule, allocating residual cents deterministically. Return stock at its traceable original issue cost where available. Internal transfers preserve carrying value; they do not create supplier purchase cost or revenue.

Implement a pricing boundary returning customer, SKU, transaction UOM, quantity tier, currency, effective date, price, applicable tax metadata and rule/version. Keep sales price separate from inventory cost. If existing customer-margin rules are not supplied, deliver the interface and a simple explicit approved price-list implementation; report missing business formulas rather than guessing a margin/markup calculation. Persist price snapshots on quoted/ordered lines. Pricing changes must not rewrite posted transactions.

## 10. Search and telesales API behavior

Search exact barcode and legacy/current code first, then exact/prefix brand or generic, approved aliases, and ranked text matches. PostgreSQL full-text search and pg_trgm are sufficient initially. Normalize case/spacing/punctuation for search only; preserve source labels. Keep digits, strengths, route and release distinctions meaningful. Return match reason, canonical identity and verification state. Never silently select a fuzzy match.

Support filters for ingredient/formulation, strength, form, brand, manufacturer, pack, branch and available stock. Return distinct SKU results and availability summaries without counting lots as duplicate products. Unknown strength must remain visibly unknown, never be treated as a match for a requested strength.

Return SKU ID, code, brand/generic display, manufacturer, strength, form, release type, pack contents, base UOM, allowed transaction UOMs, conversion, stock by location, available-to-promise, transit separately, customer price per explicitly named UOM and as_of timestamp. Batch detail requires a separate authorized endpoint. Search availability is informational; reservation revalidates it atomically.

Related products are suggestions only. Require explicit authorized selection; do not replace brand, strength, release type or dosage form automatically. Keep substitution approval rules outside string matching.

## 11. REST API contract

Create OpenAPI documentation, request/response types, examples, pagination, filtering, validation and permission requirements for every endpoint. Use operation/action endpoints for state changes; a generic PATCH must not post stock.

| Area | Required routes under /api/v1 |
| --- | --- |
| Catalogue | GET/POST /ingredients, /formulations, /brands, /manufacturers, /products, /skus; GET/PATCH /skus/{id}; POST /skus/{id}/approve |
| Packaging | GET/POST /skus/{id}/uoms; POST /skus/{id}/barcodes; versioned packaging change workflow |
| Search | GET /catalog/search; GET /skus/{id}/availability; GET /skus/{id}/batches; GET /prices/quote |
| Procurement | POST /purchase-orders; GET /purchase-orders/{id}; POST /purchase-orders/{id}/submit, /approve, /cancel, /close; POST /goods-receipts; POST /goods-receipts/{id}/post |
| Inspection | POST /inspections; POST /inspections/{id}/release; POST /inspections/{id}/reject |
| Reservations and issues | POST /reservations; POST /reservations/{id}/commit; POST /reservations/{id}/release; POST /issues |
| Transfers | POST /transfers; GET /transfers/{id}; POST /transfers/{id}/approve, /dispatch, /receive, /resolve-discrepancy |
| Corrections | POST /customer-returns; POST /supplier-returns; POST /stock-counts; POST /stock-counts/{id}/approve; POST /adjustments; POST /postings/{id}/reverse |
| Reporting | GET /inventory/balances, /inventory/ledger, /inventory/valuation, /inventory/expiring, /inventory/reconciliation |
| Replenishment | POST /replenishment/runs; GET /replenishment/runs/{id}; POST /replenishment/suggestions/{id}/approve |
| Migration | POST /imports; GET /imports/{id}; GET /imports/{id}/rows; POST /imports/{id}/mappings; POST /imports/{id}/validate; POST /imports/{id}/approve; POST /imports/{id}/commit |

For state-changing commands require Idempotency-Key; for draft edits require version/If-Match. Use bounded cursor pagination for large lists. All route IDs must be scope-checked even when globally unique.

Use structured errors with code, message, field errors and correlation ID. Define at least INVALID_UOM, QUANTITY_PRECISION, UNVERIFIED_SKU, INSUFFICIENT_STOCK, BATCH_EXPIRED, STOCK_BLOCKED, VERSION_CONFLICT, INVALID_STATE, IDEMPOTENCY_CONFLICT, DUPLICATE_BARCODE and MIGRATION_BLOCKED. Map to documented HTTP statuses without leaking SQL errors.

## 12. Example command contracts

These are API shapes, not real identifiers or business data. Resolve illustrative identifiers to actual UUIDs in executable tests.

```json
{
  "sku_id": "<sku-uuid>",
  "location_id": "<warehouse-uuid>",
  "quantity": "10",
  "sku_uom_id": "<pack-of-100-uom-uuid>",
  "batch": {
    "manufacturer_lot": "TEST-LOT-001",
    "expiry_date": "2028-06-30"
  },
  "purchase_order_line_id": "<po-line-uuid>"
}
```

```json
{
  "order_line_id": "<order-line-uuid>",
  "sku_id": "<sku-uuid>",
  "location_id": "<warehouse-uuid>",
  "quantity": "25",
  "sku_uom_id": "<capsule-uom-uuid>",
  "allow_partial": false
}
```

The first command posts only through the approved receipt workflow; the second creates a reservation. Response bodies must include entered quantity/UOM, base quantity, document state and allocated quantities. Never accept base_quantity supplied by the client as authoritative when conversion is server-owned.

## 13. Central replenishment and procurement

Implement configurable branch/SKU policies: review period, branch lead time, supplier lead time, safety stock, minimum/maximum coverage, order multiple, supplier minimum, preferred supply location and expiry eligibility. Store policy versions and run inputs for explainability.

Calculate external customer demand from fulfilled sales less relevant returns in base units. Exclude transfers from demand to avoid counting the same movement twice. Separate branch retail/wholesale demand from main-warehouse direct customer demand. A single report sales column without a verified date range cannot establish daily demand. Handle stockout days and outliers explicitly rather than assuming observed sales always equal demand.

Start with an explainable average daily demand model over a configurable verified window. Do not label it machine learning. Support manual policy fallback for sparse/new items and explicit exclusion of one-off sales.

```text
branch_target = forecast demand during branch lead time and review period + safety stock
branch_position = eligible available-to-promise + confirmed inbound - unreserved approved backorders
branch_suggestion = max(0, branch_target - branch_position)
```

Do not subtract reserved orders twice: available-to-promise already excludes reservations. Only count inbound that is confirmed and due within the applicable horizon. Round suggestions to permitted transfer multiples without hiding the unrounded requirement. Constrain supply by batch expiry, remaining shelf-life policy and actual main-warehouse availability.

For central purchasing, derive one time-phased plan: projected branch dispatches plus main direct-customer demand plus central safety stock, less eligible main stock and confirmed supplier inbound. Do not add historical branch demand a second time after converting it into projected dispatches. Allocate constrained stock using an explicit configurable priority rule and retain unmet need.

Each suggestion must show inputs, horizon, units, forecast method, proposed quantity, pack rounding, expiry restrictions and reason. Approval creates a transfer request or purchase-order draft, never silently dispatches stock, emails suppliers or posts a receipt. Defer sophisticated forecasting until transaction history supports evaluation.

## 14. Legacy import and cutover

Build staging before operational import. Use a genuine BIFF .xls reader; do not treat this attachment as .xlsx. Prefer a suitable Rust reader such as calamine after compatibility verification. Preserve raw cells, sheet name, row number, source file hash, import ID, original code/description and extraction errors. Never execute macros or imported formulas. Do not evaluate workbook formulas as business policy; retain raw/cached values with provenance as supported by the reader.

Recognize header, total, date and footer rows explicitly; do not import them as products. Reconcile the stock sheet's 1,368 distinct codes against the staging count. Keep the profit-analysis sheet separate and join only by verified source code mappings, never row position. Confirm its reporting period before treating quantities as demand history.

Parse candidate name/strength/form/pack/brand fields conservatively. Every derived field needs a parser rule and confidence/review status. Review queue reasons include missing concentration, unknown manufacturer, possible duplicate, suspicious strength unit, unknown balance UOM, ambiguous dimensions and missing batch/expiry/location.

Require approval for each source-balance UOM and conversion before opening stock posting. A0119 balance 156 must remain blocked until its unit is established. Do not assume all codes share the same balance unit. Preserve zero versus missing values.

Stock activation requires verified batch/expiry/location detail obtained from an additional batch extract or controlled physical count. If the business chooses an unknown-batch exception, implement a separately approved, auditable restricted stock bucket that cannot be sold or transferred normally until resolved. Do not create a plausible lot number or expiry date.

Reconcile source stock quantities in their original units and converted base units per SKU. Reconcile opening value in KES using the approved valuation interpretation and tolerance. Never sum mixed units into a meaningful total quantity. Retain source average cost without treating it as cost per base unit until the source UOM is known. Any reconstructed opening cost layer must be explicitly labelled migration-derived rather than historical purchase evidence.

Import states: uploaded, parsed, review_required, validated, approved, committed, failed. Validation produces a dry-run report. Approval covers an immutable source hash, mapping version, quantities and reconciliation result. Reject changes after approval unless approval is invalidated. Commit through the same posting service with deterministic unique import/row keys. Re-running a committed import must not duplicate stock.

Provide a rehearsal, backup, cutover freeze, final delta capture, sign-off and post-import reconciliation procedure. Before operations begin, import rollback can reverse the opening documents under constraints. After downstream movements exist, use corrective postings or a coordinated restore plan, not DELETE statements. Production cutover requires separate explicit authorization.

## 15. Authorization and data protection

Integrate the repository's existing authentication. Otherwise provide a documented OIDC integration boundary and a strictly development-only local identity mode that fails closed outside development. Validate organization membership and branch permissions server-side; never trust organization_id or actor_id from request bodies.

Implement permissions for catalogue draft/edit/approve, purchasing approve, receive, inspect/release, transfer dispatch/receive, sales reserve/issue, count, adjust, write-off, import approve/commit and audit read. Support configurable separation of duties for sensitive approvals; record whether self-approval is permitted by policy. An operator authorized for one branch must not access another through direct object IDs, search, exports or background jobs.

Use parameterized SQL, bounded uploads, request size/time limits, safe filename handling and redacted structured logs. Store secrets outside source control. Protect credentials and any customer data. Avoid patient data entirely for this scope. Scope workers, caches, outbox payloads and CLI commands to the organization just like HTTP requests. Define audit retention and backup retention as configuration rather than invented legal requirements.

## 16. Worker jobs and reporting

Implement reservation expiry, expiry bucket transitions, outbox delivery, replenishment runs and periodic reconciliation. Jobs need idempotent execution, bounded batches, cancellation, retry policy, lease/claim handling and last-success/failure metrics. Use PostgreSQL row claiming with SKIP LOCKED where appropriate. A worker restart must neither lose nor duplicate a posting.

Outbox delivery is at least once. Give events stable IDs and schema versions; consumers deduplicate. Example events: sku.approved, receipt.posted, stock.reserved, stock.issued, transfer.dispatched, transfer.received, batch.blocked and import.committed. Do not claim exactly-once delivery across network boundaries.

Reports must provide stock by SKU/batch/location/bucket, availability, reservations, transit, expiry, ledger history and valuation at a defined time. Reconcile ledger sums with materialized balances and cost layers. Alert on differences and investigate; do not silently overwrite balances to hide them. Rebuild projections only through an authorized maintenance command with evidence retained.

## 17. Required automated verification

Use unit tests for domain rules and integration tests against real PostgreSQL for transaction guarantees. Use isolated test databases or containers, deterministic fixture clocks and concurrent requests synchronized so they genuinely contend for the same stock.

| Test | Required result |
| --- | --- |
| Receive 10 packs of 100, issue 25 capsules | Exactly 975 base capsules; original UOM snapshots retained |
| Receive 12 cartons, 20 packs/carton, 100 units/pack | Exactly 24,000 base units |
| Sealed bottle with contents 60 mL | One bottle remains one stock unit; no automatic 60-unit balance |
| Conversion edit after posting | Old transactions unchanged; invalid base-unit change rejected |
| Quantity precision and break-pack rule | Fractional discrete quantity and prohibited pack break rejected |
| Two requests each reserve 8 of 10 | Total reservation never exceeds 10; failure/partial outcome follows explicit policy |
| Sale racing reservation expiry/cancellation | No duplicate issue, invalid release or oversell |
| Concurrent identical idempotency keys | One posting, same result on retry; changed payload conflicts |
| Retry after response loss | Original committed result returned without second movement |
| Transfer dispatch then partial receipt | Source reduced once; outstanding quantity stays in transit; total quantity/value conserved |
| Multi-batch transfer and discrepancy | Batch identity/cost preserved; over-receipt rejected; variance resolution audited |
| Expired or quarantined batch | Cannot reserve/issue even when worker is delayed |
| Return beyond issued quantity | Rejected; valid return enters quarantine at traceable cost |
| Count with intervening movements | Correct variance or enforced freeze, never stale overwrite |
| Cross-organization or unauthorized branch ID | Read/write denied, including direct ID access and worker paths |
| Same product name, different strength/release/pack | Remains distinguishable; no automatic merge/substitution |
| A0119 without approved source unit | Opening import blocked |
| Source report with absent batches | No fabricated operational batch or expiry |
| Same import committed twice | No duplicate opening entries |
| Internal transfer and valuation rounding | Carrying value conserved with deterministic residual handling |
| Delayed/retried outbox and worker restart | No lost committed event; consumers safely deduplicate |
| Transaction failure before commit | No partial balance, ledger, cost, audit or document transition |

Add property tests for exact conversion and conservation where useful. Test migrations on an empty database and upgrade from the immediately previous supported schema. Run formatting, clippy with warnings denied for owned code, tests and SQLx query validation/offline metadata checks as supported by the repository. Do not substitute in-memory mocks for concurrency tests.

Set a measurable performance baseline: on a documented development machine, seed at least 10,000 SKUs and 100,000 batch/location balance rows, measure search and availability p50/p95, query count and concurrent stock command behavior. Initial target: indexed search/availability p95 below 300 ms at 20 concurrent local clients, excluding external pricing services. Record hardware and observed results; if unmet, profile and document the remaining gap instead of inventing a pass.

## 18. Delivery sequence and completion gates

1. Repository assessment and architecture decisions: record dependencies, integration boundaries and unresolved business policies.
2. Workspace, PostgreSQL migrations and catalogue: activate a fully specified test SKU through approval; demonstrate tenant/branch checks.
3. Packaging, batch model and stock posting engine: prove conversions, reversals, idempotency and competing reservations in integration tests.
4. Procurement, inspection, sales and transfers: complete partial and failure workflows with cost preservation.
5. Search, price integration and reporting: return clear units, scoped availability and traceable ledger/valuation.
6. Import staging and review: parse the actual source, produce mappings/dry-run reconciliation and prevent unresolved opening stock posting.
7. Replenishment and worker reliability: explain each suggestion, prevent double counting and verify retry behavior.
8. Operational readiness: complete documentation, migration rehearsal, backup/restore rehearsal, performance measurements and release checklist.

Implement in vertical slices with runnable endpoints and tests at each gate. Keep code changes reviewable. Where business evidence is missing, finish the validation/review mechanism and clearly record the specific activation blocker; do not leave the whole module as a stub.

## 19. Required deliverables

- Compiling Rust workspace, versioned PostgreSQL migrations and repeatable development setup.
- Working API and worker binaries with .env.example containing placeholders only.
- OpenAPI schema and realistic request/response examples for all implemented workflows.
- Import CLI, source fixtures, staging/review APIs, duplicate queue, mapping decisions and dry-run reconciliation output.
- Domain, integration, authorization, concurrency and migration test suites with commands and actual results.
- README for local startup; architecture and data dictionary; API integration guide; units/packaging rules; stock workflow guide.
- Runbooks for deployment, migration, backup/restore, reconciliation, failed jobs and stock corrections.
- Container build running as a non-root user, health/readiness endpoints, graceful shutdown, connection pool configuration and CI checks.
- Readiness checks for database connectivity and schema compatibility; no schema migration automatically executed independently by every API replica.
- Metrics for posting latency/conflicts, database pool saturation, job lag, outbox retries and reconciliation differences.
- IMPLEMENTATION_STATUS.md listing completed scope, checks run, known gaps and unresolved business decisions with concrete consequences.

For backups, document database plus required evidence-file/object-storage recovery, retention configuration and a verified restore exercise. Capture UTC instants; use Africa/Nairobi for business-day boundaries and user-facing reporting unless a branch policy says otherwise. Expiry is a date with explicit policy, not an arbitrary UTC timestamp.

## 20. Final acceptance checklist

- [ ] Product identity, manufacturer, brand, formulation, packaging and units are separate and enforced.
- [ ] Missing legacy facts remain reviewable unknowns and block unsafe activation.
- [ ] Every posted quantity is traceable to SKU, batch, location, bucket, document, actor and original UOM.
- [ ] No permitted concurrency/retry path oversells, double-posts or loses stock/value during transfer.
- [ ] Available stock excludes reservations, blocked stock and expired batches consistently.
- [ ] Main procurement and branch replenishment do not count transfers as new customer demand.
- [ ] Search and price responses state exact product identity and transaction units.
- [ ] Inventory ledger and valuation reconcile; materialized balances can be audited and rebuilt safely.
- [ ] Required tests and operational checks have executed with results recorded.
- [ ] No production migration, external supplier communication or deployment occurs without its own authorization.

At handover, summarize what runs, how to run it, what was tested and what remains blocked by business evidence. A functioning local implementation with explicit activation blockers is acceptable; invented data, untested claims and silent omissions are not.
