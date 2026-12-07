# Medina Remedies

An operations platform for Medina Remedies, a medicine distributor with a main warehouse and several branches. It covers telesales, warehouse fulfilment, procurement and branch stock.

Today the business runs on Pharmacore plus phone calls, WhatsApp, paper and Excel. This project connects those steps into one workflow. The first milestone:

> An agent signs in, selects a customer, finds the exact medicine and pack, sees stock they are allowed to see and a price they can explain, and confirms the order. The warehouse then picks and dispatches it without overselling or posting anything twice.

This README is the starting point for new collaborators. It explains how the repository is organized, which documents to read and in what order, and how work moves from an idea to merged code.

> **Frontend progress:** see [Frontend/docs/TASKS.md](Frontend/docs/TASKS.md) for what is built, what is next and known limitations, and [Frontend/docs/FRONTEND_PLAN.md](Frontend/docs/FRONTEND_PLAN.md) for the plan, the design review and the full screen inventory. Summary in [§7](#frontend-status).

---

## Contents

1. [Repository layout](#1-repository-layout)
2. [Reading order for your first day](#2-reading-order-for-your-first-day)
3. [Knowledge base (`KB/`)](#3-knowledge-base-kb)
4. [Backend documentation (`Backend/docs/`)](#4-backend-documentation-backenddocs)
5. [Architecture decisions (ADRs)](#5-architecture-decisions-adrs)
6. [Frontend designs](#6-frontend-designs)
7. [Delivery plan and current status](#7-delivery-plan-and-current-status)
8. [Running the backend locally](#8-running-the-backend-locally)
9. [How we work](#9-how-we-work)
10. [Where to record things](#10-where-to-record-things)

---

## 1. Repository layout

```
Medina/
├── KB/                 Knowledge base: discovery notes, PRD, specifications (the "why" and "what")
├── Backend/            Rust backend: code, migrations, tests and engineering docs (the "how")
│   ├── crates/         domain · application · infrastructure · api · worker · cli
│   ├── migrations/     Append-only SQL migrations
│   ├── tests/e2e/      Integration tests against real PostgreSQL
│   ├── deploy/         Docker Compose (Postgres + Keycloak), Dockerfile, Keycloak dev realm
│   ├── scripts/        check.sh (same as CI), openapi.sh
│   └── docs/           Status, business decisions, ADRs, data dictionary, API spec, runbooks
├── Frontend/           Web app (React + TypeScript + Vite), screen designs and brand assets
└── .github/workflows/  CI: fmt, clippy, migrations, tests, OpenAPI drift check
```

| Folder | What it holds | Entry point |
| --- | --- | --- |
| [KB/](KB/) | Business context and product requirements | [PRD and implementation plan](KB/Medina_Rust_Backend_PRD_Implementation_Plan.md) |
| [Backend/](Backend/) | Rust modular monolith (Axum, Tokio, PostgreSQL/SQLx, Keycloak) | [Backend/README.md](Backend/README.md) |
| [Frontend/](Frontend/) | Web app, its plan and the UI designs | [Frontend/README.md](Frontend/README.md) |
| [.github/workflows/](.github/workflows/) | Continuous integration | [ci.yml](.github/workflows/ci.yml) |

---

## 2. Reading order for your first day

Read in this order. Each document builds on the ones before it.

| # | Document | Why read it | Time |
| --- | --- | --- | --- |
| 1 | [KB/doc.md](KB/doc.md) | How Medina operates today and what the new system must connect | 15 min |
| 2 | [Backend/SCOPE.md](Backend/SCOPE.md) | What we are building now, what comes later, what is out of scope, and gaps found during scoping | 20 min |
| 3 | [Backend/docs/IMPLEMENTATION_STATUS.md](Backend/docs/IMPLEMENTATION_STATUS.md) | What is actually built and tested, known limitations, and what comes next | 10 min |
| 4 | [Backend/AGENTS.md](Backend/AGENTS.md) | The coding rules every change must follow (short) | 5 min |
| 5 | [Backend/README.md](Backend/README.md) | Running the backend, checks and crate layout | 10 min |
| 6 | [KB/Medina_Rust_Backend_PRD_Implementation_Plan.md](KB/Medina_Rust_Backend_PRD_Implementation_Plan.md) | The full PRD. Read §1–§8 first, then the section for the increment you are working on | 45 min |
| 7 | [Backend/docs/adr/](Backend/docs/adr/) | Why the architecture looks the way it does | 30 min |
| 8 | [Backend/docs/BUSINESS_DECISIONS.md](Backend/docs/BUSINESS_DECISIONS.md) | Open business questions and what we do while they are unresolved | 10 min |

Then skim the [screen designs](Frontend/assets/Designs/) to see the workflows the API serves.

---

## 3. Knowledge base (`KB/`)

Product and business source material. These documents describe **what** to build and **why**. When they disagree, the conflict is recorded in an ADR and resolved against agreed business rules (PRD §1).

| Document | Contents | Use it when |
| --- | --- | --- |
| [doc.md](KB/doc.md) | Discovery notes: current workflows (telesales, pricing, procurement, receiving, branches, accounts, stocktakes, planning) and the proposed system structure | You need business context or the reason behind a requirement |
| [Medina_Rust_Backend_PRD_Implementation_Plan.md](KB/Medina_Rust_Backend_PRD_Implementation_Plan.md) | **Main specification.** Goals, users and permissions, architecture, data model, non-negotiable inventory rules (§8), functional requirements, API contract, increments 0–11 (§12), testing (§15), operations (§16) and the execution contract (§18) | You start an increment or need an acceptance criterion |
| [Medina_Rust_Backend_Agent_Instructions (1).md](<KB/Medina_Rust_Backend_Agent_Instructions (1).md>) | Detailed specification for the catalogue, packaging and units, batch ledger, atomic stock posting, procurement, transfers, legacy import and cutover, and replenishment | You work on increments 2–3 or 7–10 |
| [Medina_Replenishment_Planning_Notes.md](KB/Medina_Replenishment_Planning_Notes.md) | Analysis of the current Excel buying rules ("Sam's rule") and the proposed planning structure | You work on forecasting and replenishment (increments 9–10) |

> Treat the legacy stock report figures in these documents as evidence to verify, not as confirmed data. Never infer a medicine's identity, pack size, price or opening balance from them.

---

## 4. Backend documentation (`Backend/docs/`)

Engineering documents. These describe **how** the system is built and record its **current state**. They are updated in the same change as the code they describe.

| Document | Contents |
| --- | --- |
| [SCOPE.md](Backend/SCOPE.md) | Scope tiers A/B/C, increment-to-screen mapping, explicit exclusions, gaps 1–22 found in the PRD, designs and notes |
| [AGENTS.md](Backend/AGENTS.md) | Coding rules for humans and AI agents |
| [README.md](Backend/README.md) | Quick start, checks, layout, CLI |
| [docs/IMPLEMENTATION_STATUS.md](Backend/docs/IMPLEMENTATION_STATUS.md) | Current increment, what was delivered, invariants enforced, tests run, known limitations, next step |
| [docs/BUSINESS_DECISIONS.md](Backend/docs/BUSINESS_DECISIONS.md) | Business decisions (BD-01, BD-02, …): owner, status, chosen value and the development approach until decided |
| [docs/access_model.md](Backend/docs/access_model.md) | Roles, permissions and branch scope (generated from the migration) |
| [docs/data_dictionary.md](Backend/docs/data_dictionary.md) | Every table and column, with its meaning |
| [docs/planning_design.md](Backend/docs/planning_design.md) | Accepted design for branch buffers, restocking and central purchasing |
| [docs/api/openapi.json](Backend/docs/api/openapi.json) | Generated OpenAPI 3.1 spec. CI fails if it drifts from the code |
| [docs/runbooks/local-development.md](Backend/docs/runbooks/local-development.md) | Dev users, getting a token, Keycloak console, common errors and fixes |
| [tests/fixtures/jwt/README.md](Backend/tests/fixtures/jwt/README.md) | Test-only signing key used by the integration tests |

---

## 5. Architecture decisions (ADRs)

Every significant technical or policy decision is an ADR in [Backend/docs/adr/](Backend/docs/adr/). ADRs are not rewritten. A changed decision gets a new ADR that supersedes the old one.

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](Backend/docs/adr/0001-stack-and-workspace.md) | Stack and workspace: Rust (pinned), Axum, Tokio, SQLx, PostgreSQL 17, one Cargo workspace inside this monorepo | Accepted |
| [0002](Backend/docs/adr/0002-runtime-sql-queries.md) | Runtime-checked SQL for now, with correctness covered by database tests | Accepted |
| [0003](Backend/docs/adr/0003-durable-jobs-in-postgres.md) | Durable background jobs in PostgreSQL (leases, fencing, retry, dead-letter), with no Redis or broker | Accepted |
| [0004](Backend/docs/adr/0004-identity-strategy.md) | Keycloak (OIDC) authenticates users. The API is a resource server and stores no passwords | Accepted |
| [0005](Backend/docs/adr/0005-authorization-model.md) | Roles, permissions and separately granted branch scope. No administrator bypass | Accepted |
| [0006](Backend/docs/adr/0006-branch-offline-lan-operation.md) | Branches work offline over the LAN: local-first node per site, background sync to a cloud hub | Accepted |
| [0007](Backend/docs/adr/0007-governed-settings-and-approvals.md) | Governed, versioned business settings with comments and maker–checker approval | Proposed |
| [0008](Backend/docs/adr/0008-replenishment-planning.md) | Replenishment policy: two-level min/max, proposals only, people approve | Accepted |

---

## 6. Frontend designs

[Frontend/assets/Designs/](Frontend/assets/Designs/) holds the screen designs. The web app is being built from them: see the [frontend plan](Frontend/docs/FRONTEND_PLAN.md) (design review and full screen inventory) and the [task tracker](Frontend/docs/TASKS.md). The designs also show which workflows and data the API must support. [SCOPE.md §2](Backend/SCOPE.md) maps each increment to the screens it unblocks.

| Area | Screens |
| --- | --- |
| Sign-in and home | [Sign-in](<Frontend/assets/Designs/Centered Medina Remedies Sign-In.png>) (built as the Keycloak login theme in `Backend/deploy/keycloak/themes/medina`), [Workspace dashboard](<Frontend/assets/Designs/Borderless Medina Workspace Dashboard.png>) |
| Telesales | [Call desk](<Frontend/assets/Designs/Medina Remedies Telesales Call Desk.png>), [Incoming call order](<Frontend/assets/Designs/Incoming Call Medicine Sales Order.png>), [Incoming call: Coast Care](<Frontend/assets/Designs/Incoming call for Coast Care Pharmacy.png>), [Active call order entry](<Frontend/assets/Designs/Active call medicine order entry.png>), [Callback workspace](<Frontend/assets/Designs/Connected callback order workspace.png>), [Sales rep assisted order](<Frontend/assets/Designs/Sales rep assisted medicine order.png>) |
| Other order sources | [WhatsApp order entry](<Frontend/assets/Designs/WhatsApp manual order entry workspace.png>), [WhatsApp source setup](<Frontend/assets/Designs/Sales order setup with WhatsApp source.png>), [WhatsApp order review](<Frontend/assets/Designs/WhatsApp order review and confirmation.png>), [Email order entry](<Frontend/assets/Designs/Manual email order entry workspace.png>) |
| Orders | [Sales orders workspace](<Frontend/assets/Designs/Medina sales orders workspace.png>), [Order review](<Frontend/assets/Designs/Medina order review and confirmation.png>), [Allocation pending](<Frontend/assets/Designs/Corrected order confirmation with allocation pending.png>), [Warehouse handoff](<Frontend/assets/Designs/Confirmed Order Warehouse Handoff.png>) |
| Procurement | [Procurement desk](<Frontend/assets/Designs/Medina procurement desk and buying plan.png>), [New purchase request](<Frontend/assets/Designs/New purchase request for Nairobi warehouse.png>), [Request approval](<Frontend/assets/Designs/Medina Purchase Request Approval Review.png>), [Updated approval](<Frontend/assets/Designs/Updated procurement approval screen.png>), [PO and supplier communication](<Frontend/assets/Designs/Purchase order and supplier communication screen.png>) |
| Receiving | [Goods receiving](<Frontend/assets/Designs/Medina Goods Receiving Screen.png>), [Receipt item capture](<Frontend/assets/Designs/Warehouse Receipt Item Capture.png>), [Inspection checklist](<Frontend/assets/Designs/Receiving inspection photo checklist.png>), [Receipt review](<Frontend/assets/Designs/Warehouse Receipt Review — Ready to Submit.png>), [Posted receipt](<Frontend/assets/Designs/Posted goods receipt with stock impact.png>) |

Brand: [Medina-Remedies-Logo.png](Frontend/assets/Medina-Remedies-Logo.png)

---

## 7. Delivery plan and current status

We build in **increments**, in order. Each increment delivers a complete workflow with migrations, tests and docs, and passes a gate before the next one starts. The full roadmap is in [PRD §12](KB/Medina_Rust_Backend_PRD_Implementation_Plan.md). The scoped version is in [SCOPE.md](Backend/SCOPE.md).

| Inc | Module | Tier | Status |
| --- | --- | --- | --- |
| 0 | Foundation: workspace, config, health, migrations, OpenAPI, worker, CI | A | ✅ Done, CI green |
| 1 | Organization, identity and access (Keycloak, roles, branch scope, audit, idempotency) | A | ✅ Done locally |
| 2 | Catalogue and migration staging | B | ⏭ Next |
| 3 | Stock ledger and controlled opening balances | B | |
| — | Branch sync (ADR 0006), governed settings (ADR 0007) | B | Designed |
| 4 | Customers and pricing | B | |
| 5 | Sales orders, reservations, telesales | B | |
| 6 | Picking and dispatch (first pilot candidate) | B | |
| 7 | Suppliers, purchasing, goods receiving | C | |
| 8 | Branch transfers, returns, counts, adjustments | C | |
| 9–10 | Demand history, forecasting, replenishment | C | Designed ([planning_design.md](Backend/docs/planning_design.md)) |
| 11 | Operational hardening and rollout | B (minimum) / C | |

**Tier A** is the first reviewable delivery. **Tier B** is the pilot path: one main warehouse, one branch and a small telesales group. **Tier C** comes after the pilot.

**Out of scope:** general ledger, payroll, M-Pesa and payments, invoicing, telephony integration, supplier messaging automation, native mobile, ML forecasting, automatic clinical substitution. We also do not add microservices, Kafka, Redis or Elasticsearch.

The live source of truth for progress is always [IMPLEMENTATION_STATUS.md](Backend/docs/IMPLEMENTATION_STATUS.md). The table above is a summary.

### Frontend status

The web app follows the backend increments: each module's screens are built when its API exists. **Live progress: [Frontend/docs/TASKS.md](Frontend/docs/TASKS.md).** Plan, design review and screen inventory: [Frontend/docs/FRONTEND_PLAN.md](Frontend/docs/FRONTEND_PLAN.md).

| Area | Status |
| --- | --- |
| Foundation: React 19 + TypeScript + Vite, design tokens, typed API client generated from `openapi.json`, CI (`frontend-ci`) | ✅ Done |
| Sign-in: Keycloak login theme from the sign-in design, plus signed out, session expired, account not set up or suspended, choose working branch | ✅ Done, tested against the real Keycloak and API |
| Workspace: module grid filtered by permissions, search (`Ctrl/⌘ K`), branch switcher, user menu, placeholders for all 19 modules | ✅ Done |
| Responsive: every screen at phone, tablet and desktop; Playwright runs each flow at all three | ✅ Done for the screens above |
| Next: shared components (tables, forms, tabs), then User Administration and Audit Trail (API ready), then Products/catalogue and My Tasks | ⏭ Next |

Run it: `cd Frontend && npm install && npm run dev:mock` (no backend needed) or `npm run dev` with the backend running. Details in [Frontend/README.md](Frontend/README.md).

---

## 8. Running the backend locally

Prerequisites: [rustup](https://rustup.rs) and Docker.

```bash
cd Backend
cp .env.example .env
docker compose -f deploy/compose.dev.yml up -d --wait   # PostgreSQL 17 (:5433) + Keycloak (:8180)
cargo run -p medina-cli -- migrate run
cargo run -p medina-cli -- dev seed                     # synthetic org, branches, dev users
cargo run -p medina-api                                 # http://127.0.0.1:8080
cargo run -p medina-worker                              # background jobs, in a second terminal
```

Check that it is running:

```bash
curl localhost:8080/health/ready
curl localhost:8080/api-docs/openapi.json
```

Run the same checks as CI before you push:

```bash
DATABASE_URL=postgres://medina:medina_dev_only@localhost:5433/medina_dev ./scripts/check.sh
```

Dev logins, getting a bearer token, and fixes for common errors are in the [local development runbook](Backend/docs/runbooks/local-development.md).

**Testing the app end to end:** demo users and passwords, the seeded data, what changed recently (the catalogue steward role was removed, BD-46) and a click-by-click test for each feature are in [docs/testing/TESTING_GUIDE.md](docs/testing/TESTING_GUIDE.md).

---

## 9. How we work

### Architecture in one line

`domain` (pure rules, no I/O) ← `application` (use cases, transaction boundary) ← `infrastructure` (Postgres, Keycloak, jobs) ← `api` / `worker` / `cli`. All three binaries call the same application services.

### Rules that are never broken

The full list is in [AGENTS.md](Backend/AGENTS.md) and [PRD §8 and §18](KB/Medina_Rust_Backend_PRD_Implementation_Plan.md).

- **The stock ledger is the authority.** Postings are never edited. Corrections are reversals.
- **No floats for stock, money or cost.** Decimals serialize as strings. Currency is KES.
- **One Postgres transaction per business command**, with no network calls inside stock transactions.
- **Creates and actions take an `Idempotency-Key`. Edits take `expected_version`.**
- **Every endpoint except health is authenticated and permission-checked.** Every query is scoped by organization. Records outside your scope return 404.
- **Every command writes its audit event in the same transaction.**
- **Migrations are append-only.** Never edit a committed migration.
- **Correctness and concurrency tests run against real Postgres**, never mocks.
- **Never invent medicine identities, pack factors, prices, tax rates or opening balances.** If a value is unknown, add it to `BUSINESS_DECISIONS.md`.
- **No placeholder success.** No fake endpoints, TODO handlers or jobs that report success without doing the work.

### Workflow for an increment

1. Write the increment's workflow, migrations, invariants and gate into [IMPLEMENTATION_STATUS.md](Backend/docs/IMPLEMENTATION_STATUS.md) **before** coding.
2. Work on a branch named after the increment (e.g. `increment-2-catalogue`) and open a PR against `main`.
3. Run `./scripts/check.sh` and report its actual results. Do not claim a check passed unless it ran.
4. In the same PR, update the docs the change affects: OpenAPI (`./scripts/openapi.sh`), status, data dictionary, access model, and an ADR for any new decision.
5. CI ([ci.yml](.github/workflows/ci.yml)) must be green before merge.

---

## 10. Where to record things

| You have… | Put it in |
| --- | --- |
| A business question only Medina can answer | [BUSINESS_DECISIONS.md](Backend/docs/BUSINESS_DECISIONS.md) as a new `BD-xx` row, with a safe development approach meanwhile |
| A technical decision or trade-off | A new ADR in [Backend/docs/adr/](Backend/docs/adr/) (next number, `Status: proposed`) |
| Progress, test results, limitations | [IMPLEMENTATION_STATUS.md](Backend/docs/IMPLEMENTATION_STATUS.md) |
| A new table or column | [data_dictionary.md](Backend/docs/data_dictionary.md) |
| A new permission or role | A migration **and** `medina_domain::identity::Permission` (a test enforces they match), then regenerate [access_model.md](Backend/docs/access_model.md) |
| A requirement the PRD does not cover | The gaps list in [SCOPE.md §3](Backend/SCOPE.md) |
| New discovery notes or business source material | A new file in [KB/](KB/) |
| An operational how-to or fix | [Backend/docs/runbooks/](Backend/docs/runbooks/) |

If you are unsure where something belongs, ask before writing it down twice.
