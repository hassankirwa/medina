# Agent instructions (Medina backend)

Read first: `../KB/Medina_Rust_Backend_PRD_Implementation_Plan.md` (especially §8 and §18), `../KB/Medina_Rust_Backend_Agent_Instructions (1).md` (catalogue, packaging, ledger, procurement, import rules), `SCOPE.md`, `docs/IMPLEMENTATION_STATUS.md`, `docs/adr/`, `docs/access_model.md`.

## Rules
- Work increment by increment, in order. Before starting one, write its workflow, migrations, invariants and gate into `docs/IMPLEMENTATION_STATUS.md`.
- Dependency direction: domain ← application ← infrastructure ← api/worker/cli. `domain` has no I/O. API, worker and CLI call the same application services.
- One Postgres transaction per business command, owned by the application use case. No network calls inside stock transactions.
- No floats for stock, money or cost. Decimals serialize as strings.
- Migrations are append-only. Never edit one that has been committed.
- Concurrency and stock-correctness tests run against real Postgres, not mocks.
- Never invent medicine identities, pack factors, prices, tax rates or opening balances. Record open questions in `docs/BUSINESS_DECISIONS.md`.
- No placeholder success responses or fake job success on a required path.
- Every endpoint except health takes the `Auth` extractor (Keycloak token) and checks a `Permission` in the application layer. Every query is scoped by `organization_id`; records outside the caller's scope return 404. New permissions go into both `medina_domain::identity::Permission` and a migration (a test enforces equality); regenerate `docs/access_model.md`.
- Commands write their audit event in the same transaction. Creates and actions take `Idempotency-Key`; edits take `expected_version`.
- Run `./scripts/check.sh` before declaring work done, and report the actual results. If a check could not run, say so.
- Update OpenAPI (`./scripts/openapi.sh`), status, ADRs and the data dictionary when behavior changes.
- While an increment is being worked on, add a row to the **Work log** in `docs/IMPLEMENTATION_STATUS.md` for every work session, in the same commit as the work: date, author (git user), time worked, plan step IDs, what changed, checks run and their result. Detailed per-developer plans live in `docs/<author>/` and are linked from the status file.
- Keep code comments short and explain why (the rule or invariant), not what the code does.
