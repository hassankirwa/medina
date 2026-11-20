# Developer notes: how the backend fits together

Docker Desktop must be running.

```bash
cd Backend
cargo run -p medina-api                          
cargo run -p medina-worker
```

check health

```bash
curl localhost:8080/health/live                 # {"status":"ok"}
curl localhost:8080/health/ready                # 200 ready, 503 when DB is down or migrations are pending
curl localhost:8080/api-docs/openapi.json
```


Personal learning notes (Braison). Official rules: [AGENTS.md](../../AGENTS.md); decisions: [adr/](../adr/).

## Layers

Each layer may only use the layers inside it.

```
api / worker / cli     ← how the outside world talks to us (HTTP, jobs, terminal)
infrastructure         ← how we talk to the outside (Postgres, Keycloak)
application            ← what the system does (use cases)
domain                 ← what the business is (rules)
```

### `crates/domain`: business rules

"Domain" means the business itself (medicines, stock, approvals). It holds types and rules that would be true without a computer: a strength is a positive exact number with a unit; you can't approve a draft; the drafter can't approve their own record; a stock code looks like `SKU-000123`.

No database, web or network, on purpose. The most important code stays small, pure and easy to test, and the API, worker and CLI all share the same rules.

Contents: `shared/` (IDs, `PositiveAmount`), `identity/` (permissions), `organization/` (branches, locations), `catalogue/` (2a.3).

### `crates/application`: use cases

What someone can do, step by step. Example, approving a SKU: check the permission, then load the SKU within the caller's organization (otherwise 404), then ask the domain whether the approval is allowed, then save the change, audit event and idempotency record in **one transaction**. It declares interfaces ("ports", e.g. `OrganizationStore`) that `infrastructure` implements with SQL.

## Database

- **Where it runs:** PostgreSQL 17 in Docker ([deploy/compose.dev.yml](../../deploy/compose.dev.yml)), port 5433: `postgres://medina:medina_dev_only@localhost:5433/medina_dev`.
- **Schema:** the schema exists only as SQL files in [migrations/](../../migrations).
  - Migrations are **append-only**: a committed one is never edited.
  - They are applied with `cargo run -p medina-cli -- migrate run`, never when the API starts.
- **Code:** hand-written SQL via SQLx in `crates/infrastructure/src/postgres/*.rs`, checked at runtime (ADR 0002).
- **Organization boundary:** composite foreign keys on `(organization_id, id)` stop cross-organization links in the database itself.
- **Looking at it:** run `docker exec -it medina-dev-postgres-1 psql -U medina -d medina_dev`, then:
  - `\dt` lists the tables;
  - `\d <table>` shows one table's columns;
  - `select * from _sqlx_migrations;` shows which migrations have been applied.
- **Table meanings:** [data_dictionary.md](../data_dictionary.md).

**Database changes in 2a.1–2a.3: none.**

- 2a.1 was decisions only (ADR 0009).
- 2a.2 added `PositiveAmount`, which will map to `numeric(18,6)` columns.
- 2a.3 added the Rust types that will be stored.
- The first migration of increment 2 is 2a.4 (`catalogue_core`).

## Tests

A test runs real code with a known input and checks the output is exactly what we expect; otherwise it fails loudly and CI goes red.

```rust
#[test]
fn approver_must_not_be_a_maker() {
    let drafter = UserId::new();
    let result = review(InReview, Approve, drafter, &[drafter], None);
    assert_eq!(result, Err(CatalogueError::SelfApproval));
}
```

| Kind       | Where                                        | Checks                                                              | Database?                      |
| ---------- | -------------------------------------------- | ------------------------------------------------------------------- | ------------------------------ |
| Unit       | `mod tests` at the bottom of the same file | One rule in isolation                                               | No, milliseconds               |
| End-to-end | `tests/e2e/tests/*.rs`                     | Whole system through HTTP with real Postgres and signed test tokens | Yes, a fresh database per test |

`./scripts/check.sh` runs what CI runs: fmt, clippy (warnings fail), migrations, all tests, OpenAPI drift.

### How code gets tested when you wrote it yourself

1. **Write the rule down, then try to break it.** Test edge cases, not just the normal case. For example, `"0"`, `"-5"`, `"1e3"`, `".5"` and `"1,000"` for amounts; the 30-trailing-zeros case found a real bug.
2. **Test every combination when the space is small.** For example, all 4 statuses × 4 actions in the lifecycle.
3. **Test what must not happen:** no self-approval, no merging, no invented ingredients, no editing approved identity.
4. **Run the full suite and report the real numbers** in the commit and the status work log.

### What we check for

- **Correctness:** the business rule holds.
- **Safety:** nothing is guessed, rounded, merged or invented.
- **Isolation:** another organization's data returns 404.
- **Retry safety:** the same request twice creates one record.
- **Races:** two people acting at once can't both win.
- **No regressions:** old tests still pass.

**Limit:** tests prove only what they check. Hence the planned test categories (see [increment_2_plan.md](increment_2_plan.md)) and a second reviewer.
