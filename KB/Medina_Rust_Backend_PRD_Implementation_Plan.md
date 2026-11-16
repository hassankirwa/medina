# Medina Remedies — Rust Backend PRD and Incremental Implementation Plan

Version: 1.0  
Date: 15 November 2026  
Status: Implementation baseline; production business policies require confirmation  
Audience: Product owner, Medina operational leads, backend developers, AI coding agents and QA

## 1. Purpose and starting point

Build Medina's operational backend in Rust, beginning with a complete telesales-to-warehouse order workflow. Establish reliable product identity, customer pricing, batch stock and reservations before expanding into procurement, branch replenishment and forecasting.

The first operational milestone is: an agent signs in, selects a customer, finds an exact medicine and pack, sees authorized stock and an explainable customer price, confirms an order, and the warehouse picks and dispatches it without overselling or duplicate posting.

This document specifies what to build, where code belongs, the order of implementation, acceptance criteria and the rules that must remain true as the system grows. It is a plan, not evidence that software has been implemented or tested. Creating this document does not authorize live imports, production deployment, supplier communication or financial postings.

### Source alignment

This plan builds on the existing `Medina_Rust_Backend_Agent_Instructions.md` and `Medina_Stock_Planning_Rust_Implementation.md`. Their product/UOM, immutable inventory, migration and planning safeguards remain applicable. This document provides a delivery sequence across the wider backend, including authentication, customer pricing and order fulfilment.

The earlier catalogue instructions record a legacy stock report with 1,368 distinct item codes. Treat that as prior analysis, not a fresh workbook reconciliation. The source does not establish complete batch/expiry data, branch allocation or the meaning of every reported quantity. Do not use the report alone to post operational opening balances.

If source specifications conflict, record the conflict in an architecture decision and resolve it against agreed business rules before implementing affected postings. Do not silently choose incompatible quantity models in different modules.

## 2. Business context

- Medina has a main warehouse and multiple branches.
- Purchasing is centralized at the main warehouse, informed by branch customer movement and replenishment needs.
- Telesales receives customer calls and must quickly find the precise brand, strength, form and presentation requested.
- Customer-specific commercial terms affect the price quoted. The exact legacy margin calculation must be verified.
- Orders can require fulfilment or delivery through another branch; customer location, selling branch, stock location and delivery destination are separate concepts.
- Medina operates its own transport. Branch transfers therefore require dispatch, transit, receipt and discrepancy tracking.
- Supplier communication may involve different contacts and channels. Maintain supplier contacts without making messaging a prerequisite for purchasing.
- Accounts, statements, payments and M-Pesa reconciliation are later connected capabilities.
- The system is online-first. Clients detect connectivity, show failed/pending operations clearly and retry safely. This backend does not implement an offline stock authority.

## 3. Product goals and boundaries

### Goals

1. Make exact product lookup and customer quoting practical for telesales.
2. Maintain auditable, batch-aware stock across warehouse, branches and transit.
3. Preserve stock correctness under retries, failures and simultaneous users.
4. Make purchasing and branch supply traceable from requirement through receipt.
5. Migrate legacy identities and quantities with explicit approvals and reconciliation.
6. Support explainable stock planning after operational data is trustworthy.
7. Deliver useful releases incrementally without rewriting the foundations.

### First pilot scope

One main warehouse, one branch, a reviewed catalogue subset, approved customer pricing rules, a small telesales group and warehouse users. Support customer selection, stock lookup, quotes, orders, reservations, picking, dispatch and audit. Include controlled opening stock import and minimal reservation expiry processing.

Use manual customer selection and manual callback records first. Phone integration can later populate the same customer and call APIs. Do not block the first release on a particular PBX provider.

### Deferred scope

Full general ledger, payroll, advanced financial consolidation, automated clinical substitution, machine-learning forecasting, native mobile apps, offline posting, supplier messaging and telephony infrastructure. Payment and invoice integrations must have explicit contracts; an order or dispatch must never silently be treated as a complete accounting entry.

## 4. Users and permissions

| Role | Initial responsibilities | Key restrictions |
| --- | --- | --- |
| System administrator | User access, branch setup, configuration | Cannot bypass posting rules or erase history |
| Catalogue steward | Draft, review and approve products/UOMs | Cannot infer medicine identity from brand familiarity |
| Telesales agent | Customer lookup, quotes, orders, callbacks | Assigned branches; controlled price overrides |
| Sales supervisor | Commercial exceptions and order approvals | Approval limits and reasons recorded |
| Warehouse operator | Pick, dispatch, count and receive | No arbitrary price/credit approval |
| Branch operator | Assigned branch stock, requests and receipt | No unrestricted network posting |
| Procurement officer | Supplier records and draft POs | Approval and issue permissions separated |
| Stock planner | Replenishment and supply recommendations | Suggestions do not post stock automatically |
| Quality officer | Release, block and disposition stock | Scope and reasons required |
| Accounts user | Later payment allocation and statements | Financial permissions separate from stock |
| Auditor | Authorized read-only evidence | No mutation privileges |

Use explicit permissions such as `sales.order.confirm`, `inventory.dispatch.post`, `catalogue.approve` and `pricing.override`. Grant branch/location scope separately from action permission. Workers execute under explicit service identities. Administrator is a role, not a special bypass path.

## 5. Architecture decision

### Default stack

| Concern | Proposed choice | Reason |
| --- | --- | --- |
| Backend | Rust stable, Tokio, Axum | One async application stack |
| Persistence | PostgreSQL and SQLx | Explicit SQL, constraints and transaction control |
| Data exchange | Serde, HTTP JSON, OpenAPI | Typed, documented frontend contracts |
| Money | Fixed precision decimals and currency | Avoid binary floating-point errors |
| Identifiers | UUIDs plus human document/stock codes | Stable internal references |
| Observability | tracing, structured logs, metrics | Correlate requests, jobs and postings |
| Jobs | PostgreSQL durable jobs and transactional outbox | Reuse the existing transactional system |
| Search | PostgreSQL normalized fields and indexed search | Avoid a separate search platform initially |
| Runtime | API and worker binaries from one workspace | Deploy and scale them independently when needed |

These are implementation recommendations, not current dependency-version claims. During scaffolding, check official documentation, choose compatible supported versions, pin the Rust toolchain, commit Cargo.lock and record choices in an ADR. Do not copy unverified example APIs into production code.

Use a modular monolith: one codebase and transactional database with clear business modules. Do not introduce microservices, Kafka, Redis or Elasticsearch in the first release without measured need.

### Dependency direction

- `domain`: business types and pure rules; no Axum or SQLx.
- `application`: commands, queries, authorization orchestration and transaction boundaries; depends on domain.
- `infrastructure`: PostgreSQL repositories, transaction adapters and integrations; depends on application/domain contracts.
- `api`: HTTP DTOs, authentication extraction, routing and error mapping; calls application use cases.
- `worker` and `cli`: invoke the same application services as HTTP.

Keep transaction orchestration explicit. Avoid a generic repository per table and avoid independent repository commits that break one business transaction into several partial commits. The application use case owns the atomic boundary; a SQLx-backed unit of work supplies transaction-scoped operations. A command does not call the application's own HTTP API internally.

## 6. Repository and module structure

```text
medina-backend/
  Cargo.toml
  Cargo.lock
  rust-toolchain.toml
  README.md
  AGENTS.md
  .env.example
  .sqlx/                         # if compile-time SQLx metadata is used
  crates/
    domain/src/
      lib.rs
      shared/                    # IDs, quantities, money, clocks, errors
      identity/
      organization/
      catalogue/
      customers/
      pricing/
      inventory/
      sales/
      fulfilment/
      procurement/
      transfers/
      planning/
    application/src/
      lib.rs
      ports/                     # unit of work, clock, integration contracts
      identity/
      catalogue/
      pricing/
      inventory/
      sales/
      procurement/
      transfers/
      planning/
    infrastructure/src/
      lib.rs
      postgres/                  # transaction adapter and SQL repositories
      auth/
      jobs/
      outbox/
      imports/
      integrations/
      observability/
    api/src/
      main.rs
      bootstrap.rs
      routes/
      dto/
      middleware/
      errors.rs
      openapi.rs
    worker/src/main.rs
    cli/src/main.rs
  migrations/
  tests/
    e2e/                         # actual Cargo integration-test crate
      Cargo.toml
      src/lib.rs
      tests/
    fixtures/                    # synthetic, no production secrets
  docs/
    adr/
    api/
    runbooks/
    data_dictionary.md
    IMPLEMENTATION_STATUS.md
    BUSINESS_DECISIONS.md
  deploy/
    Dockerfile
    compose.dev.yml
  scripts/
  .github/workflows/ci.yml
```

Register all crates, including `tests/e2e`, in the Cargo workspace. A root folder called `tests/` by itself is not a runnable integration-test target in a virtual workspace. Put domain unit tests near the rules they verify and PostgreSQL integration tests in the relevant crate or the registered e2e crate.

Create business modules when their increment starts. Do not fill the repository with empty handlers or speculative service abstractions. Example module layout: `sales/{mod.rs,commands.rs,queries.rs,model.rs}` at application level, with persistence and HTTP DTOs in their respective layers.

### Shared implementation conventions

- Typed identifiers prevent accidentally passing a branch ID as a location ID.
- Use `Result` and typed domain errors; no panic on ordinary validation or user input.
- Use checked arithmetic. Never use floats for stock, prices or costs.
- Store timestamps in UTC; resolve operational dates using Africa/Nairobi or the configured branch timezone.
- Inject a clock for deterministic expiry and date tests.
- Store provenance and original legacy values alongside normalized mappings.
- Keep HTTP response shapes separate from database row structs.
- Use append-only migrations; never edit a migration already applied to a shared environment.
- Keep secrets out of fixtures, source, logs and `.env.example`.

## 7. Data model and ownership

All business data belongs to an organization. Medina is the initial organization. Do not build SaaS subscriptions or cross-company commercial features now. Organization scope still gives a clean boundary and must be enforced through authorization and database references.

| Module | Main entities | Ownership rule |
| --- | --- | --- |
| Identity | users, sessions, memberships, roles, permissions | Identity validates actor and access scope |
| Organization | organizations, branches, locations | Other modules reference these IDs |
| Catalogue | ingredients, formulations, brands, manufacturers, products, SKUs, SKU UOMs, barcodes, aliases | Only approved catalogue workflows change identity/conversions |
| Customers | customers, contacts, delivery addresses, commercial profiles | Customer terms versioned where they affect orders |
| Pricing | price lists, price rules, customer assignments, overrides | Pricing owns the calculation and explanation |
| Inventory | batches, postings, entries, balances, reservations, cost layers | Only inventory posting services change stock |
| Sales | quotes, orders, order lines, approvals | Sales owns customer commitments and agreed commercial snapshots |
| Fulfilment | pick tasks, dispatches, dispatch lines | Fulfilment requests inventory issues; never edits balances |
| Procurement | suppliers, contacts, supplier items, POs, receipts | Receipts invoke inventory posting |
| Transfers | requests, transfer orders, dispatch/receipt lines, discrepancies | Both legs use the inventory ledger |
| Planning | demand aggregates, policies, runs, recommendations | Recommendations have no stock effect until approved execution |
| Platform | audit events, outbox events, jobs, idempotency records, import runs | Written transactionally where business evidence requires it |

Use relational tables for operational fields and constraints. Use JSON only for controlled extensible metadata, source rows or versioned event payloads. JSON must not replace typed quantities, financial amounts or state transitions.

### Catalogue hierarchy

`Formulation → Product → SKU/pack → Batch → Location/bucket balance`

A formulation captures verified ingredients, strength, form, route and release type. A product identifies the specific branded or generic-labelled manufacturer product. A SKU identifies its inventory presentation and stock unit. A batch identifies a physical manufacturer lot and expiry. Devices and other non-medicines have category-specific attributes rather than fabricated ingredients.

Do not auto-merge identical descriptions or infer missing composition from brand names. Exact matches and possible alternatives are separate search result categories. No automatic clinical substitution.

### Units and packaging

- One approved base stock unit per SKU; immutable after postings exist.
- A bottle containing 60 mL can be stocked as one bottle. Contents do not imply permission to sell by mL.
- Each transaction records entered quantity/UOM, conversion version, conversion snapshot and base quantity.
- Discrete base units require integral quantities. Measured stock requires an explicit permitted quantum and decimal scale.
- Exact conversion must yield a representable base quantity; reject silent rounding.
- Different manufacturer presentations may be separate SKUs; an outer carton of identical packs can be an additional UOM.
- Physical sealed-pack availability requires package state if needed; arithmetic pack equivalents alone do not prove sealed packs exist.

## 8. Non-negotiable inventory rules

1. The immutable journal is the stock authority. Balances are a projection maintained in the same transaction.
2. Every receipt, issue, transfer, bucket change, opening balance, count variance and return has a source document and actor.
3. Posted entries cannot be edited/deleted. Corrections use referenced reversals or authorized adjustments.
4. Internal stock cannot become negative. Reservations cannot exceed eligible stock.
5. Available, quarantine, damaged and expired are mutually exclusive physical buckets. Reservation is an allocation, not another physical bucket.
6. Available-to-promise = eligible available-bucket stock minus active reservations. Exclude expired/blocked stock even if a background job has not reclassified it yet.
7. Transit is a location. Dispatch moves source to transit; receipt moves transit to destination. Count stock once.
8. Internal movements conserve base quantity per SKU. External receipts/issues have explicit source/sink semantics.
9. FEFO allocates eligible batches with deterministic tie-breaking; revalidate at issue time.
10. Organization/branch/location scope applies to API, workers, imports and CLI alike.
11. Repeated commands cannot duplicate a document, movement, reservation or financial effect.
12. Cost policy is explicit. Preserve receipt-derived carrying cost through transfers. If valuation is not ready, block financial valuation claims rather than inventing cost.

### Atomic command pattern

Within one PostgreSQL transaction: claim the scoped idempotency key and request hash; lock source document/version; create missing balance rows safely; lock balances and allocations in deterministic order; recheck permissions and eligibility; apply exact conversions and bounds; write posting/entries/balances/document state/audit/outbox; persist the command result; commit.

Database unique constraints guard duplicate source posting and duplicate idempotency keys. A matching retry returns the original result. A reused key with a different payload returns conflict. Use `expected_version` for mutable document transitions. No external network calls inside the stock transaction. Retry deadlock/serialization failures with bounded backoff and the same logical command identity.

The posting service and reservation service must coordinate on the same balance locks. Cancellation, reservation expiry, batch blocking and picking must obey the same locking order. A minimum reservation expiry worker is required before the pilot; the full planning worker can come later.

## 9. Functional requirements for the first workflow

### FR-01: Authentication and workspace

Sign in, sign out, revoke sessions, fetch current user, accessible branches and permissions. Support a selected working branch validated by the server. Branch changes do not alter historical document ownership. Record actor/session context for mutations. Authentication may use an approved identity provider; if implemented locally, use a maintained password-hashing implementation, secure session handling and bounded login attempts. Final identity-provider selection is a recorded implementation decision.

### FR-02: Product and stock search

Search legacy code, barcode, approved alias, brand and normalized description. Return exact identity attributes, SKU/UOM, approval state, stock availability by permitted location and freshness timestamp. Rank exact codes/barcodes ahead of fuzzy names. Never display unavailable cross-branch quantity as locally reservable. Include clear unavailable/blocked states.

### FR-03: Customer and pricing

Select customer, commercial account, delivery address and selling branch. Compute a quote using the agreed rule precedence and effective dates. Return source rule, UOM, quantity break, discounts, currency, rounding and tax breakdown where configured.

Do not equate markup and margin: price at markup `m` is `cost × (1 + m)`; price at gross margin `g` is `cost ÷ (1 − g)`. These illustrate distinct formulas, not a confirmed Medina rule. Determine cost basis, percentage semantics, tax inclusion, rounding order and override permissions using approved examples before operational quoting.

Use KES as the initial currency configuration. Tax rates and invoice obligations require separately verified configuration; do not hardcode assumed rates. Snapshot the accepted price, rule version, tax treatment and UOM on order lines. Later catalogue or price edits must not rewrite past orders. A later invoice must reconcile to these snapshots or record an authorized difference.

### FR-04: Order capture and reservation

Draft orders do not silently reserve stock. Confirmation validates customer status, commercial prerequisites and availability. Allocate batches by policy; if partial supply is allowed, record reserved, backordered and cancelled quantities explicitly. Otherwise fail atomically without partial confirmation. Approval requirements are separate from fulfilment status.

Persist requested SKU/UOM, requested quantity, price snapshot, fulfilment location and delivery destination. Reserve stock only from locations the actor and fulfilment policy permit. Inter-branch supply creates a traceable transfer/request rather than an invisible deduction from another branch.

### FR-05: Warehouse fulfilment

Create pick tasks from confirmed allocations. Record actual picked batch and quantity; changing batches must atomically reallocate eligible stock. Dispatch consumes reservations and posts customer issues exactly once. Partial dispatch leaves a visible remainder. Delivery tracking is separate from the stock issue event. Cancellation releases only unissued quantities; issued stock requires a return workflow.

### FR-06: Telesales home and call context

Expose current user, branch, permitted stock scope, callback list, due times, customer contact details and recent orders. Callback states: open, in progress, completed and cancelled, with outcome and next action. Manual call records support incoming/outgoing direction, customer, agent and timestamps. Future telephony events are deduplicated by provider event ID and linked to these records.

## 10. Document lifecycles and quantities

| Document | Main lifecycle | Critical rule |
| --- | --- | --- |
| Catalogue SKU | Draft → reviewed → approved/active → inactive | Posted base unit and history cannot be rewritten |
| Quote | Draft → issued → accepted/expired/cancelled | Validity and pricing version explicit |
| Sales order | Draft → confirmed → partially fulfilled → fulfilled/closed | Cancellation affects only eligible remainder |
| Reservation | Active → consumed/released/expired | Partial consumption/release tracked by quantity |
| Dispatch | Draft → posted | Posted correction uses controlled reversal/return |
| PO | Draft → submitted → approved → issued → partially received → completed | Cancellation only outstanding quantity |
| Transfer | Draft → submitted → approved → reserved → dispatched/partially dispatched → received/partially received → completed | Remaining transit and discrepancies cannot disappear |
| Return | Requested → reviewed → received/quarantined → disposition completed | Reference original issue/receipt and enforce cumulative bounds |

Header status is derived where line quantities determine progress. Define requested, reserved, picked, dispatched, received, cancelled and returned quantities explicitly. Do not overload one `status` column to represent commercial approval, physical fulfilment and payment simultaneously.

## 11. API contract

Prefix: `/api/v1`. Use generated OpenAPI from implemented DTOs. List APIs use bounded pagination and stable sorting. All stock outputs state unit, location, bucket scope and as-of time. Decimal quantities and money serialize as strings. Errors use `{code, message, request_id, details}` without SQL or secrets.

| Increment | Example endpoints |
| --- | --- |
| Foundation | `GET /health/live`, `GET /health/ready`, `GET /me`, `GET /me/branches` |
| Catalogue | `GET /skus`, `GET /skus/{id}`, `POST /skus`, `POST /skus/{id}/approve` |
| Migration | `POST /imports`, `GET /imports/{id}`, `POST /imports/{id}/validate` |
| Stock | `GET /locations/{id}/stock`, `GET /skus/{id}/movements` |
| Pricing | `GET /customers`, `POST /price-quotes` |
| Orders | `POST /sales-orders`, `PATCH /sales-orders/{id}`, `POST /sales-orders/{id}/confirm`, `POST /sales-orders/{id}/cancel-remainder` |
| Fulfilment | `GET /pick-tasks`, `POST /pick-tasks/{id}/confirm`, `POST /sales-orders/{id}/dispatches` |
| Telesales | `GET /callbacks`, `POST /callbacks`, `POST /call-records` |
| Purchasing | `POST /purchase-orders`, `POST /purchase-orders/{id}/approve`, `POST /purchase-orders/{id}/issue`, `POST /purchase-orders/{id}/goods-receipts` |
| Transfers | `POST /transfer-orders`, `POST /transfer-orders/{id}/reserve`, `POST /transfer-orders/{id}/dispatches`, `POST /transfer-orders/{id}/receipts` |
| Planning | `POST /forecast-runs`, `POST /replenishment-runs`, `GET /planning-runs/{id}`, `POST /recommendations/{id}/approve` |
| Evidence | `GET /audit-events`, `GET /reconciliation-runs/{id}` |

Health endpoints can live outside the version prefix if consistent with infrastructure conventions. Catalogue/import listing and preview are not opening-stock posting. Provide a separately authorized import approval and posting command when that workflow is implemented.

Require `Idempotency-Key` on creates and state-changing business commands; require expected version on transitions/edits. Define bounded key length, request hashing, conflict behavior and retention before release. Do not expire keys while delayed retries could recreate irreversible effects; source-document uniqueness remains a permanent guard.

Use 401 for unauthenticated requests, 403 for denied action/scope, 404 where resource hiding is appropriate, 409 for version/state/key conflicts, 422 for business validation and 429 for configured rate limits. Long jobs return 202 with a durable run ID. A timeout is not proof a command failed; clients query/retry using the same key.

## 12. Incremental implementation roadmap

Use completion gates rather than promising dates before the repository and source data are inspected. Each increment ends in a demonstrable workflow, migrations, tests, API examples and an updated status record.

### Increment 0 — Repository, decisions and runnable foundation

Build the Cargo workspace, pinned toolchain, API bootstrap, PostgreSQL connection pool, configuration validation, initial migration, synthetic seed, health/readiness endpoints, structured logs and CI. Add a worker binary with graceful shutdown; no fake job success. Establish development/test databases and migration commands.

Record identity strategy, stock base-unit policy, initial cost policy and unresolved commercial decisions. Create `IMPLEMENTATION_STATUS.md` and `BUSINESS_DECISIONS.md`.

**Gate:** a new developer can start PostgreSQL, run migrations and API, inspect generated API documentation, and run CI checks from documented commands. Readiness fails when a required dependency/schema is unavailable. No real secrets or live stock are required.

### Increment 1 — Organization, identity and access

Implement organizations, branches, locations, users/memberships, roles, scoped authorization, sessions and audit infrastructure. Seed only synthetic accounts. Expose current-user and branch-selection APIs.

**Gate:** authorized users see their assigned branches; a user cannot read or mutate another organization's/unauthorized branch's records by guessing IDs. Session revocation works. Mutation evidence identifies actor and scope.

### Increment 2 — Catalogue and migration staging

Implement formulations, products, SKUs, units, conversions, aliases, barcodes and legacy mappings. Add draft/review/approval. Build import staging with file hash, source row, mapping status, validation errors and review export. Retain unresolved rows without activating them. Add indexed exact and text search.

**Gate:** approved synthetic products can be found by code, brand, alias and barcode. Ambiguous products/units remain in review. Identical descriptions do not auto-merge. Reimport does not create duplicates. Opening balances are not posted yet.

### Increment 3 — Stock ledger and controlled opening balances

Implement batches, inventory postings/entries, balance projections, stock buckets, cost-policy support, atomic posting, idempotency and reconciliation. Add staged opening-stock approval/posting. Opening batch/expiry/unit/location data must be established from approved evidence; unresolved goods remain outside saleable operational stock.

**Gate:** ledger reconstructs balances; forced failures leave no partial posting; identical retries post once; unavailable/expired stock is excluded; cross-scope references fail; two concurrent issues cannot make stock negative. Synthetic opening balances reconcile by SKU/UOM/location/batch/bucket.

### Increment 4 — Customers, pricing and quotes

Implement customer accounts/contacts/addresses, pricing rules, rule precedence, effective dates, quote calculation and controlled overrides. Version commercial inputs and snapshot quoted output. Keep credit status as an explicit integration/manual policy boundary until accounts is authoritative.

**Gate:** business-approved price examples reproduce exactly, including unit conversion, margin/markup semantics and rounding. Unconfigured required pricing/tax rules return setup-required errors. Unauthorized overrides fail and authorized changes are audited.

### Increment 5 — Sales orders, reservations and telesales context

Implement order drafts, confirmation, approval boundary, FEFO reservations, backorder policy, cancellation remainder, reservation expiry, callback and manual call records. Integrate pricing snapshots. Add optimistic concurrency for edits.

**Gate:** agent completes customer → exact SKU → price → confirmed order. Simultaneous agents cannot reserve more than eligible stock. Expiry/cancellation releases only the correct remainder. A stale edit fails safely. Retrying confirmation returns the original order/reservation result.

### Increment 6 — Picking and customer dispatch: first pilot candidate

Implement pick tasks, controlled reallocation, partial dispatch, reservation consumption and customer issue posting. Add warehouse queues and order progress queries. Exercise a synthetic customer return into quarantine, or disable live return posting until increment 8 provides it; agree the pilot exception process explicitly.

**Gate:** complete the first workflow end to end through API and screen integration. Dispatch updates ledger, reservation and order exactly once. Batch expiry/blocking after reservation prevents invalid issue. Warehouse and telesales see consistent quantities. Pilot readiness also requires increment 11's minimum operational controls below.

### Increment 7 — Suppliers, purchasing and goods receiving

Implement supplier contacts, supplier-SKU/UOM mappings, PO submission/approval/issue, partial receipt, batch/expiry capture, receiving discrepancies and quality release. Capture invoice/reference information without pretending it is a complete accounts payable ledger. Manual issue recording comes before automated supplier messaging.

**Gate:** approved PO can receive in parts without exceeding policy limits; receipt/cancellation races cannot overreceive; quarantine cannot be sold; receipt retry posts once; bonus stock and its cost treatment are explicit.

### Increment 8 — Branch transfers, returns and stock control

Implement branch requests, approved transfers, reservation, warehouse-to-transit dispatch, partial receipt and discrepancy resolution. Add customer/supplier returns, stock counts and reasoned adjustments. Define count freeze/cutoff or movement-aware reconciliation before permitting count posting.

**Gate:** dispatch 60, receive 55 saleable and 3 damaged, retain 2 in transit pending resolution. No stock vanishes. Returns cannot exceed original eligible quantity. Cancelled undispatched remainders release allocations; dispatched goods require physical resolution.

### Increment 9 — Demand history and baseline planning

Normalize external customer movement separately from transfers, receipts and adjustments. Implement daily aggregates, declared history windows, missing-vs-zero states, availability/stockout flags, versioned policies, baseline forecasts and backtesting without future-data leakage. Extend durable workers and immutable run snapshots.

**Gate:** branch customer sales drive demand once; a transfer does not become a second sale. Runs are reproducible from input watermarks and policy versions. Missing mappings produce review-required, not fabricated zero demand. Planning remains advisory.

### Increment 10 — Branch replenishment and central procurement planning

Implement branch cover targets, delivery lead times, route calendars, warehouse scarcity allocation, supplier constraints and time-phased warehouse projections. Produce explained recommendations and shortage/expiry exceptions. Approval rechecks live stock and consumes recommendation quantities atomically before creating execution documents.

**Gate:** firm orders/transfers consume corresponding forecast/proposed quantities without double-counting. A supplier receipt arriving after a shortage does not hide that shortage. Competing approvals cannot allocate the same supply twice. Purchase recommendations create draft POs, not automatic supplier orders.

### Increment 11 — Operational hardening and controlled rollout

Expand monitoring, reconciliation jobs, restore drills, deployment/runbooks, migration rehearsal and capacity testing. Run planning in shadow mode before allowing recommendation approval. Enable accounting/payment/telephony integrations as separately scoped increments with contracts and reconciliation.

**Minimum controls required before any live pilot, even if built earlier:** scoped access, audited posting, HTTPS/secrets configuration, backup plus demonstrated restore, stock reconciliation, idempotent retry behavior, alerting for failures, reservation expiry, documented exception handling and an agreed source of truth.

**Gate:** signed pilot reconciliation, rehearsed recovery and cutover, known owner for each exception, confirmed operating policies, acceptable measured workload and no unresolved stock-correctness defect. Broaden to branches in controlled waves.

## 13. Planning rules for later increments

Procurement should use consolidated branch customer demand and direct warehouse customer demand. Branch replenishment depends on branch demand, usable stock, unfulfilled commitments, eligible incoming transfers, safety stock, lead time and review interval. Use time-phased simulation for purchasing; a network stock total alone cannot establish whether stock will arrive where needed on time.

- Do not subtract physical reservations and their associated customer commitments twice.
- Do not count transfers as customer demand.
- Count transit once in network stock and separately from stock physically at a branch.
- Firm transfers/POs replace the corresponding simulated proposals.
- Supplier outstanding = ordered − received − cancelled, dated by expected receipt.
- Exclude quarantined stock from immediately usable supply.
- Distinguish absent history, valid zero demand, non-moving stock and stockout-censored sales.
- Forecasts generate proposals; authorized operational commands reserve/post.
- Evaluate shelf life at expected destination arrival, not only on dispatch date.
- Return explainable quantities, units, dates, policy versions and reason codes.

The detailed existing stock-planning specification remains the implementation reference for forecast methods, calendars, scarcity allocation, projection and acceptance examples.

## 14. Legacy migration and data ownership

Medina owns its operational records. Provide documented authorized exports of catalogue, mappings, stock journal, transactions and audit references in portable formats. Backups and exports have distinct purposes; exports must preserve IDs, units and timestamps for interpretation.

### Migration process

1. Obtain authorized source exports and a data dictionary; legacy database technology does not dictate the target engine.
2. Preserve original files and checksums; record source system, extract time and report periods.
3. Stage without operational posting. Keep raw source rows and normalized candidates.
4. Resolve product identity, manufacturer, pack conversions, branch/location, batch, expiry and customer pricing mappings.
5. Approve mappings, reject/flag ambiguous rows and reconcile counts/quantities.
6. Rehearse import in an isolated environment and produce an exception report.
7. Agree a cutover boundary and freeze or capture final deltas; establish which system owns each workflow.
8. Post approved opening balances via the stock service using permanent source keys.
9. Reconcile by SKU/base unit/location/batch/bucket, plus valuation when enabled.
10. Obtain operational acceptance before enabling live posting.

Never blindly load stock and profit-analysis sheets as two opening-stock sources. Do not invent batches/expiries or interpret a legacy balance as packs/tablets without an approved mapping. Historical analysis imports are not fresh physical stock.

Avoid unmanaged dual writing to Pharmacore and Medina. A pilot must state whether Medina is shadow-only or the posting authority for its defined scope. Once real transactions exist, recovery cannot consist of restoring an old database and ignoring subsequent physical/financial activity; reconcile and replay or reverse under an approved procedure.

## 15. Testing and evidence

| Level | Required verification |
| --- | --- |
| Domain | Unit precision, UOM conversion, rounding, pricing precedence, transitions and expiry |
| PostgreSQL integration | Constraints, transaction rollback, idempotency, scope and ledger reconciliation |
| Concurrency | Competing reservations/issues, expiry vs dispatch, duplicate receipt, cancellation vs receipt |
| API | Authorization, errors, pagination, version conflicts and actual OpenAPI agreement |
| Workflow | Customer → quote → order → pick → dispatch; later PO/transfer/return paths |
| Migration | Reimport, unmapped identities/units, reconciliation and source-key uniqueness |
| Recovery | Worker crash/lease recovery, outbox retry and backup restore |

Use real isolated PostgreSQL for locking and transaction tests. Mock repositories do not prove concurrent stock correctness. Add property tests where they validate quantity conservation and bounds rather than merely mirroring implementation.

### Mandatory acceptance fixtures

1. Synthetic SKU: 100 capsules per pack. Receive 10 packs; issue 25 capsules; balance = 975 capsules. Preserve conversion history.
2. Eligible stock 10; two concurrent reservations of 7. At most 10 reserved; report unfulfilled quantity or fail according to policy.
3. Same dispatch key and payload repeated: one posting. Same key with altered quantity: conflict.
4. Failure injected after entries but before balance/outbox completion: nothing commits.
5. Batch expires after reservation: dispatch rejects/reallocates according to policy without invalid issue.
6. Transfer 60; receive 55 available and 3 damaged; 2 remain in transit.
7. Approved price rule changes tomorrow: accepted prior order price remains unchanged.
8. Customer return cumulative quantity cannot exceed original eligible issue quantity.
9. Identical legacy names with different codes remain distinct until approved mapping.
10. Missing source demand is review-required; genuine zero demand does not divide by zero.

### CI baseline

Run formatting, linting, unit tests, database-backed tests, migration validation, API schema validation and dependency checks supported by the chosen toolchain. Typical commands include:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Configure database test execution explicitly; do not silently skip required integration tests when a database is unavailable. If SQLx offline metadata is chosen, regenerate/check it against the supported schema in CI. Test migrations on a clean database and representative prior-schema upgrades. Document actual executed commands and results; no claim of passing tests without execution.

## 16. Performance, reliability and operations

Initial targets below are proposed engineering acceptance targets, to be confirmed against measured user concurrency, catalogue size, branches and infrastructure during increment 0:

- Catalogue/stock query p95 under 500 ms for representative permitted searches.
- Order confirmation p95 under 1 second excluding external dependencies, under agreed contention.
- Paginated queries have bounded page sizes and verified index plans.
- Acknowledged stock commands persist durably and return a recoverable command/document identity.
- No overselling, partial committed postings or duplicate source postings in required failure/concurrency tests.

Record load profile and results rather than claiming targets are achieved. Agree availability, recovery-time and recovery-point objectives with Medina before production; backup frequency follows those objectives.

Provide structured logs with request, actor, branch, document and job IDs. Mask credentials and sensitive customer data. Track failed postings, rejected reservations, expired allocations, ledger/balance differences, unreceived transit, worker lease failures, outbox backlog, import rejects and planning freshness.

Jobs use leases, heartbeat, bounded retries and dead-letter states. Outbox delivery is at least once; consumers deduplicate by event ID. Version event payloads. Never claim external exactly-once delivery. Persist audit/outbox with the business transaction; deliver messages after commit.

Run API and worker with least-privilege database access. Restrict direct ledger UPDATE/DELETE. Apply reviewed migrations as a deployment step rather than allowing every API replica to mutate schema at startup. Use expand/contract migrations for compatible rollout; prefer forward repair or tested restore over destructive automatic down migrations.

## 17. Required business decisions

| Decision | Needed before | Safe development approach |
| --- | --- | --- |
| Legacy quantity meaning and SKU base units | Opening stock posting | Synthetic units; block unresolved operational rows |
| Verified product/manufacturer/batch/expiry identity | Live catalogue/stock activation | Staging and explicit review |
| Break-pack and sealed-pack policy | Selling loose units | Disable unapproved pack breaking |
| Margin/markup, cost basis, precedence, rounding | Operational quoting | Synthetic explicit rules; reject incomplete setup |
| Tax and invoicing responsibilities | Binding commercial documents | Versioned configuration; no assumed tax rates |
| Credit limits and approval authority | Credit order confirmation | Explicit approved manual/integration boundary |
| Inventory costing method | Operational valuation/financial integration | Record fixtures and policy; no fabricated live values |
| Reservation duration and extension rules | Pilot order confirmation | Configurable tested development values |
| Expiry precision, shelf life and quality release | Live receipt/dispatch | Block unsafe/unknown operational eligibility |
| Branch routes, cutoffs and receipt lead time | Automated replenishment | Manual transfers until confirmed |
| Supplier lead times/MOQs/returns | Procurement planning | Review-required without supplier policy |
| Legacy cutover and workflow authority | Live pilot | Shadow/rehearsal mode |
| RPO/RTO and restore ownership | Production | Demonstrated development restore |

Track decision owner, status, chosen value, evidence, effective date and affected tests. Missing business configuration must not prevent unrelated development, but must block affected unsafe operational actions.

## 18. AI implementation-agent execution contract

1. Inspect repository instructions, architecture, migrations, auth and tests before editing. Preserve compatible existing conventions.
2. Read this plan and the relevant catalogue/stock-planning specification before the corresponding module.
3. Begin with increment 0. Implement increments in dependency order; do not build forecasting before stock correctness.
4. Before each increment, state the intended workflow, migrations, invariants and completion gate in the status file.
5. Deliver working commands/queries, migrations, tests, API examples and local operating instructions. No placeholder success responses on the required path.
6. Reuse application services from API, worker and CLI. Do not bypass posting rules in seed/import/admin code.
7. Verify current dependency APIs against official docs during implementation and retain compatible locked versions.
8. Run relevant checks, report actual results and fix failures. If infrastructure is unavailable, identify the blocked check; do not call it passed.
9. Record unresolved decisions and continue independent safe work. Never invent medicine identities, pack factors, prices or opening balances.
10. Keep changes focused and reviewable. Do not refactor unrelated modules to satisfy a speculative future design.
11. Update implementation status, ADRs, data dictionary and API documentation when behavior changes.
12. Production deployment, live stock cutover, supplier messages and external financial actions require separate authorization and readiness checks.

### Status file template

```markdown
# Implementation status
Current increment:
Workflow delivered:
Migrations added:
Endpoints/use cases implemented:
Tests/checks actually run and results:
Evidence/demo commands:
Business decisions still required:
Known limitations:
Next increment and dependencies:
```

### Increment completion checklist

- [ ] Workflow works end to end for the increment's scope.
- [ ] Schema changes are constrained, indexed and migration-tested.
- [ ] Authorization and organization/branch boundaries are enforced.
- [ ] Retries, version conflicts and transaction failures behave correctly.
- [ ] Required domain, PostgreSQL and concurrency checks pass.
- [ ] OpenAPI and example requests reflect actual behavior.
- [ ] Audit and operational visibility cover new mutations.
- [ ] Documentation and status distinguish implemented behavior from pending configuration.
- [ ] No required-path TODO, mock handler or fabricated success remains.

## 19. First development assignment

**Implement increment 0 and then increment 1 before product transactions.**

The first reviewable delivery should contain the runnable Cargo workspace, PostgreSQL migrations, API/worker/CLI entry points, environment template, synthetic organization/branch setup, current-user/branch APIs, scoped authorization, audit foundation, CI and a reproducible developer quick start. Create real integration tests for access boundaries. Keep product imports and stock posting disabled until their increments and business prerequisites are complete.

The next delivery is the approved catalogue and legacy staging workflow. Then implement the stock journal and prove its transaction/concurrency guarantees before connecting customer orders. This sequence establishes the backend foundation that the existing Medina screen designs can safely use.
