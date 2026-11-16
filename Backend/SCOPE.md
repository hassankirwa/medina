# Medina Backend — Scope

Source: [KB/Medina_Rust_Backend_PRD_Implementation_Plan.md](../KB/Medina_Rust_Backend_PRD_Implementation_Plan.md) (v1.0, 15 Nov 2026).
Scoped: 16 Nov 2026.

## 1. What we are building

A Rust modular monolith (Axum + Tokio + PostgreSQL/SQLx) that runs Medina's telesales-to-warehouse workflow without overselling or posting the same thing twice. The first milestone is an agent who signs in, picks a customer, finds the exact SKU, sees stock they are allowed to see and a price they can explain, confirms the order, and the warehouse picks and dispatches it.

Binaries: `api`, `worker`, `cli`, all calling the same application services.
Layers: `domain` (pure rules) → `application` (use cases, transaction boundary) → `infrastructure` (Postgres, auth, jobs, outbox) → `api` (HTTP DTOs, routing).

## 2. Scope tiers

### Tier A — first reviewable delivery (in scope now)

**Increment 0: Foundation**
- Cargo workspace (`domain`, `application`, `infrastructure`, `api`, `worker`, `cli`, `tests/e2e`), pinned toolchain, committed `Cargo.lock`
- Config validation, Postgres pool, migrations, synthetic seed
- `GET /health/live`, `GET /health/ready` (readiness fails when the DB or schema is missing)
- Structured tracing logs with request IDs; error envelope `{code, message, request_id, details}`
- Generated OpenAPI
- Worker binary with graceful shutdown (no fake job success)
- `deploy/compose.dev.yml` (Postgres), Dockerfile, GitHub Actions CI (fmt, clippy, test with a real DB)
- `docs/IMPLEMENTATION_STATUS.md`, `docs/BUSINESS_DECISIONS.md`, ADRs for stack, identity, base-unit and cost policy

**Increment 1: Organization, identity and access**
- Organizations, branches, locations
- Users, memberships, roles, explicit permissions (`sales.order.confirm`, …), branch/location scope granted separately from permissions
- Sessions via Keycloak (OIDC): sign-in and bounded login attempts in Keycloak; sign-out and revocation enforced by the API
- `GET /me`, `GET /me/branches`, select working branch (validated server-side)
- Audit-event foundation (actor, session, scope on every mutation)
- Idempotency-key table and middleware contract (needed by every later command)
- Integration tests: a user cannot read or mutate another org's or another branch's data by guessing IDs; revoked sessions are rejected

**Gate:** a new developer runs `compose up` → migrate → API → views OpenAPI → runs CI locally. Access boundaries are proven by real Postgres tests.

### Tier B — pilot path (next, in order)

| Inc | Module | Delivers | Screens it unblocks |
| --- | --- | --- | --- |
| 2 | Catalogue + migration staging | Formulation → Product → SKU → UOM, aliases, barcodes, legacy mappings, draft/review/approve, import staging, indexed search | Product lookup in all order-entry screens |
| 3 | Stock ledger | Batches, immutable postings/entries, balance projection, buckets, FEFO, idempotent atomic posting, controlled opening balances | Stock badges and availability |
| 4 | Customers + pricing | Accounts, contacts, addresses, versioned price rules, quote calculation with explanation, audited overrides | Call desk, incoming call, order review |
| 5 | Sales orders + telesales | Draft → confirm, reservations, backorder policy, cancel remainder, reservation-expiry worker, callbacks, manual call records | Telesales Call Desk, Active call order entry, Callback workspace, Order review/confirmation |
| 6 | Picking + dispatch | Pick tasks, reallocation, partial dispatch, customer issue posting | Confirmed Order Warehouse Handoff |
| 11 (min) | Pilot controls | HTTPS/secrets, backup + demonstrated restore, reconciliation job, alerting, runbooks | — |

**Pilot:** one main warehouse, one branch, a reviewed catalogue subset, approved pricing rules, a small telesales group.

### Tier C — post-pilot (out of scope for now)

| Inc | Module | Screens already designed |
| --- | --- | --- |
| 7 | Suppliers, POs, goods receiving, quality release | Procurement desk, Purchase request + approval, PO/supplier comms, Goods Receiving, Receipt item capture, Inspection photo checklist, Receipt review, Posted goods receipt |
| 8 | Branch transfers, returns, counts, adjustments | — |
| 9–10 | Demand history, forecasting, replenishment ([planning design](docs/planning_design.md)) | Branch replenishment, warehouse allocation, central purchasing plan (new) |

### Explicitly out of scope

General ledger, payroll, M-Pesa/payments, invoicing, PBX/telephony integration, supplier messaging automation, native mobile, ML forecasting, automatic clinical substitution. We will not add microservices, Kafka, Redis or Elasticsearch.

## 3. Gaps found while scoping

1. **Order source channel.** The designs include WhatsApp and email manual order entry ("Sales order setup with WhatsApp source", "Manual email order entry workspace"). The PRD only describes phone and callback orders. **Proposal:** add `order_source` (`phone_in`, `callback`, `whatsapp`, `email`, `walk_in`) and an optional source reference to sales orders in increment 5. Entry stays manual; no WhatsApp or email integration.
2. **Inspection photos.** "Receiving inspection photo checklist" needs file/attachment storage. This is deferred to increment 7, and the storage choice (local disk vs S3-compatible) needs an ADR then.
3. **Reference specs.** `Medina_Rust_Backend_Agent_Instructions.md` was added to `KB/` on 16 Nov 2026 (as `Medina_Rust_Backend_Agent_Instructions (1).md`). It details increments 2–3 and 7–10 (product identity, packaging, batch ledger, procurement, transfers, import staging, replenishment) and its §15 authorization requirements are covered by increment 1. `Medina_Stock_Planning_Rust_Implementation.md` is still missing; the planning notes (gaps 16–22) now cover most of what increment 9 needs.
4. **Sign-in.** Decided: Keycloak (ADR 0004). The "Centered Medina Remedies Sign-In" design becomes a Keycloak login theme.

### From discovery notes (`KB/doc.md`, 16 Nov 2026)

These describe how Medina works today (Pharmacore plus calls, WhatsApp, paper and Excel) and add requirements the PRD does not cover:

5. **Phase order.** Decided (BD-22): every phase is delivered; the PRD order stays (telesales first, then purchasing).
6. **Supplier quotations.** Requirement → several quotations (contact, exact product, pack, price, availability, delivery date, terms, remaining shelf life) → selection → approved LPO. The PRD has POs but no quotation comparison. Add to increment 7.
7. **Three-way receiving match.** Receiving compares the PO, the goods received and the supplier invoice. A difference creates an exception with a recorded decision (accept change, receive part, hold, reject). Entering an invoice is separate from approving it. Attachments (delivery note, invoice image) belong on the receipt. Increment 7; this extends gap 2.
8. **Supplier contacts by purpose.** Several contacts per supplier (telesales, accounts, dispatch) with a primary per purpose. Increment 7.
9. **Customer orders routed through a branch.** An order taken at main for a branch customer (the Mombasa example) keeps its customer link while the warehouse ships it to that branch. The branch sees what is arriving and for whom. This is a separate workflow from branch replenishment, even on the same vehicle. Affects increments 5, 6 and 8. The PRD already separates selling branch, fulfilment location and delivery destination, and increment 1's branch scope supports it.
10. **Telesales screen.** Also needs reserved stock, account balance and credit status, preferred branch, and incoming stock with expected arrival. Credit stays a manual boundary (BD-06); incoming stock needs PO data (increment 7) unless it is fed from Pharmacore.
11. **Branch pricing.** Main supplies branches at "2% margin" and branches sell at "10% margin". Whether these are markup or margin is BD-04, and whether branch supply is an internal transfer or an inter-entity sale is BD-20.
12. **Stock variances as investigations.** Numbered count sheets, assigned counters, count cutoff, recounts, and variance cause codes (unposted receipt, incomplete supplier return, customer not supplied, product mix-up, breakage, suspected theft, expiry) resolved before an approved adjustment. Increment 8.
13. **Accounts and M-Pesa.** `doc.md` lists receivables, payables, payment allocation and M-Pesa reconciliation as phase 4. This scope lists M-Pesa and payments as out of scope. They stay out until a separate scoping exercise; record them as a future phase.
14. **Connectivity.** Decided (BD-21): branches keep working over the LAN when the internet is down. This overrides the PRD's "no offline posting". Design: [ADR 0006](docs/adr/0006-branch-offline-lan-operation.md) (accepted). Local-first: one node per site, each site owns its stock, background sync to the cloud hub. A new sync increment follows increment 3.
15. **Governed settings and approvals.** Decided (BD-04): pricing percentages and other business rules live on a settings page. Changes are versioned, commented and approved by someone other than the proposer. Design: [ADR 0007](docs/adr/0007-governed-settings-and-approvals.md) (proposed). It is a new module, built before increment 4; the same change-request mechanism serves later approvals (BD-16).

### From planning notes (`KB/Medina_Replenishment_Planning_Notes.md`, 16 Nov 2026)

**Accepted design: [docs/planning_design.md](docs/planning_design.md) ([ADR 0008](docs/adr/0008-replenishment-planning.md)).** Gaps 16–22 below are its origins.

These notes are the planning input for increments 9–10 and replace most of the missing `Medina_Stock_Planning_Rust_Implementation.md`. Their formulas match the Agent Instructions §13 (branch target, branch position, network target). The rules to keep:

16. **Sam's rule becomes the starting policy, as governed settings (ADR 0007):**
    - buy when cover is below about 7 days;
    - order up to about 30 days of cover;
    - excess review at 3, 6 and 12 months of cover.

    The numbers are settings, not code. The rule is extended with lead times, route schedules, incoming stock, reservations, pack rounding and expiry.
17. **Buy and excess are separate outputs.** Never a negative order quantity. Each product gets one action: buy, hold (days of cover), review transfer, review supplier return, review data, or review non-moving. A transfer is checked before a purchase or return.
18. **Missing sales are not zero.** An unmatched legacy code (455 rows in the 10 Nov workbook) produces "review data", consistent with the import staging rules in increment 2.
19. **The legacy sales period is unknown.** The profit-analysis column is assumed to be monthly but unconfirmed (BD-28). Until confirmed, legacy sales can seed review lists but cannot drive approved quantities.
20. **Capture lost demand from the start.** Telesales and branch sales must be able to record "asked for, not available" from increment 5. Out-of-stock days come from ledger history (increment 3). Without these, recorded sales understate demand and the history cannot be rebuilt later.
21. **Planning runs at the hub over synced data** (ADR 0006). A site whose sync is lagging has its suggestions marked stale. Branch requisitions are created at the branch node, and approvals create transfer or PO drafts, never automatic dispatches, orders or supplier messages.
22. **Three screens:** branch replenishment, warehouse allocation and dispatch, and the central purchasing plan with a weekly projection. Every suggestion shows its inputs and arithmetic.

## 4. Business decisions blocking later tiers

See [docs/BUSINESS_DECISIONS.md](docs/BUSINESS_DECISIONS.md). None of them block Tier A.

## 5. Working rules (from PRD §8, §18)

- The ledger is the stock authority. Postings are never edited; corrections use reversals.
- No floats for stock or money. Decimals serialize as strings. Currency is KES.
- Every state-changing command takes an `Idempotency-Key`; every transition takes `expected_version`.
- One Postgres transaction per business command. No network calls inside stock transactions.
- Concurrency and stock-correctness tests use real Postgres, never mocks.
- Never invent medicine identities, pack factors, prices, tax rates or opening balances.
