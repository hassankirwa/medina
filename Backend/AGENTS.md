# Agent instructions (Medina backend)

Read first: `../KB/Medina_Rust_Backend_PRD_Implementation_Plan.md` (especially §8 and §18), `SCOPE.md`, `docs/IMPLEMENTATION_STATUS.md`, `docs/adr/`.

## Rules
- Work increment by increment, in order. Before starting one, write its workflow, migrations, invariants and gate into `docs/IMPLEMENTATION_STATUS.md`.
- Dependency direction: domain ← application ← infrastructure ← api/worker/cli. `domain` has no I/O. API, worker and CLI call the same application services.
- One Postgres transaction per business command, owned by the application use case. No network calls inside stock transactions.
- No floats for stock, money or cost. Decimals serialize as strings.
- Migrations are append-only. Never edit one that has been committed.
- Concurrency and stock-correctness tests run against real Postgres, not mocks.
- Never invent medicine identities, pack factors, prices, tax rates or opening balances. Record open questions in `docs/BUSINESS_DECISIONS.md`.
- No placeholder success responses or fake job success on a required path.
- Run `./scripts/check.sh` before declaring work done, and report the actual results. If a check could not run, say so.
- Update OpenAPI (`./scripts/openapi.sh`), status, ADRs and the data dictionary when behavior changes.
