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
- Sessions: sign-in, sign-out, revoke; bounded login attempts; maintained password hashing (Argon2id) unless an IdP is chosen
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
| 9–10 | Demand history, forecasting, replenishment | — |

### Explicitly out of scope

General ledger, payroll, M-Pesa/payments, invoicing, PBX/telephony integration, supplier messaging automation, offline posting, native mobile, ML forecasting, automatic clinical substitution. We will not add microservices, Kafka, Redis or Elasticsearch.

## 3. Gaps found while scoping

1. **Order source channel.** The designs include WhatsApp and email manual order entry ("Sales order setup with WhatsApp source", "Manual email order entry workspace"). The PRD only describes phone and callback orders. **Proposal:** add `order_source` (`phone_in`, `callback`, `whatsapp`, `email`, `walk_in`) and an optional source reference to sales orders in increment 5. Entry stays manual; no WhatsApp or email integration.
2. **Inspection photos.** "Receiving inspection photo checklist" needs file/attachment storage. This is deferred to increment 7, and the storage choice (local disk vs S3-compatible) needs an ADR then.
3. **Missing reference specs.** The PRD builds on `Medina_Rust_Backend_Agent_Instructions.md` and `Medina_Stock_Planning_Rust_Implementation.md`. Neither is in `KB/`. They are needed before increments 2 and 9.
4. **Sign-in.** The "Centered Medina Remedies Sign-In" design implies local username/password. We will build local auth for Tier A unless an IdP is chosen (see the decision log).

## 4. Business decisions blocking later tiers

See [docs/BUSINESS_DECISIONS.md](docs/BUSINESS_DECISIONS.md). None of them block Tier A.

## 5. Working rules (from PRD §8, §18)

- The ledger is the stock authority. Postings are never edited; corrections use reversals.
- No floats for stock or money. Decimals serialize as strings. Currency is KES.
- Every state-changing command takes an `Idempotency-Key`; every transition takes `expected_version`.
- One Postgres transaction per business command. No network calls inside stock transactions.
- Concurrency and stock-correctness tests use real Postgres, never mocks.
- Never invent medicine identities, pack factors, prices, tax rates or opening balances.
