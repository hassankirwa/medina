# Developer notes: how the backend fits together

## Start everything (Docker)

Docker Desktop must be running. One command starts the whole stack. Run it from `medina/`,
`Backend/`, `Backend/deploy/` or `Frontend/`: Compose looks in the current folder, then in each
parent folder, and finds `medina/compose.yaml`.

```powershell
docker compose up -d
```

| Part     | What it is                                                | Address                                             |
| -------- | --------------------------------------------------------- | --------------------------------------------------- |
| postgres | The database                                              | `localhost:5433`                                  |
| keycloak | The login server                                          | http://localhost:8180 (admin console at `/admin`) |
| cli      | Applies migrations, then exits (`Exited (0)` is normal) | none                                                |
| api      | The Rust API                                              | http://127.0.0.1:8081                               |
| worker   | Runs background jobs (import steps)                       | none                                                |
| web      | The Vite dev server with the React app                    | **http://localhost:5173**                     |

- **What starts it:** `medina/compose.yaml` takes Postgres and Keycloak from
  `Backend/deploy/compose.dev.yml` and adds the rest.
- **How the backend image is built:** `Backend/deploy/dev.Dockerfile`, a debug build with a
  cache. `Backend/deploy/Dockerfile` is the production one.
- **Order:** Postgres and Keycloak start first and must report healthy; then `cli` applies the
  migrations; then the API and worker start; the web app comes last.

| Task                                                | Command                                               |
| --------------------------------------------------- | ----------------------------------------------------- |
| Start or update (also applies new migrations)       | `docker compose up -d`                              |
| After backend code changes (pull or your own edits) | `docker compose up -d --build`                      |
| What is running                                     | `docker compose ps -a`                              |
| Stop everything (keeps the data)                    | `docker compose down`                               |
| Restart one part                                    | `docker compose restart api`                        |
| **All demo data in one command** (see below)  | `docker compose run --rm cli medina dev demo-seed`  |
| Users and settings top-up only                      | `docker compose run --rm cli medina dev seed`       |
| Products and stock only (client list from `KB/`)  | `docker compose run --rm cli medina dev demo-data`  |
| Migration state                                     | `docker compose run --rm cli medina migrate status` |

### Demo data: which command

Three commands, each one including the one before it. All refuse to run unless
`APP_ENV=development`, and all are safe to run again.

| Command           | What it loads                                                                                                                                                                                                            |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `dev seed`      | The dev organization, branches, users, settings, four made-up products with stock, five customers "(dev)".                                                                                                               |
| `dev demo-data` | `dev seed`, then the client's product list with **demo** packs, prices and stock, through purchase orders and receiving.                                                                                         |
| `dev demo-seed` | Both of the above, then **sales and finance**: selling prices, customers "(demo)", 22 sales orders at every stage, delivery runs, invoices, payments, credit notes, old debt, supplier bills, an M-Pesa statement. |

Use `dev demo-seed` on a fresh database: it is the only one that gives the sales, warehouse and
finance screens something to show. The other two stay for a quick top-up after a pull
(`dev seed`) or when only products and stock are wanted.

- **No client file on this machine?** Add `--no-catalogue`. The sales and finance data then
  use only the four made-up products of `dev seed`:
  `docker compose run --rm cli medina dev demo-seed --no-catalogue`.
- **Everything it adds is made up** and says so: customers and people end in "(demo)", price
  lists and orders say DEMO, phone numbers are invented. Selling prices are cost plus 30%
  (wholesale) and 50% (retail).
- **Orders waiting for approval hold their stock for four hours.** Run the command again to
  hold it afresh; nothing else changes on a second run.
- **Not loaded:** a bounced cheque, a VAT return, and a closed month (closing a month would stop
  the command from running again).

Things to know:

- **Data is kept** in Docker volumes (`medina-dev_medina-pg`, `medina-dev_medina-keycloak`).
  `docker compose down -v` deletes them: the database **and** Keycloak users. Don't use `-v`
  unless you mean it.
- **Frontend edits** reload in the browser by themselves. **Backend edits** need
  `up -d --build`; only the changed crates recompile.
- **Port clashes:** don't also run `cargo run -p medina-api` (port 8081) or a local
  `npm run dev` (port 5173) while the stack is up.
- **First `up` on a new machine:** the backend build takes about 10–20 minutes, and the web app
  installs its packages (about a minute). Later starts take seconds.
- **`dev demo-seed` and `dev demo-data` print nothing for about 4 minutes** after
  `dev seed complete`, while they submit and approve the product list. It is working; don't press
  `Ctrl+C`. `demo-data` is finished when it prints `demo SKUs: …` and `stock: …`; `demo-seed`
  goes on to print the sales and finance counts and ends with `dev demo-seed complete`.

## Watch for errors (second terminal)

Leave this running in another terminal. It follows the API, worker and web logs and prints only
problems: errors, warnings, every `4xx`/`5xx` response, and Vite errors. The two lines after each
hit carry the request's path and `request_id`:

```powershell
docker compose logs -f --no-color --since 1m api worker web | Select-String -Pattern ' ERROR | WARN |status: [45]\d\d|\[vite\].*error' -Context 0,2
```

Or watch everything, unfiltered:

```powershell
docker compose logs -f api worker
```

When a screen shows an error, open DevTools → **Network**, click the failed request and copy the
`request_id` from its response. Then find it in the log:

```powershell
docker compose logs --no-color api | Select-String -Pattern "<request_id>" -Context 3,0
```

The logs are plain text because `compose.yaml` sets `NO_COLOR=1`. Without it, colour codes
break text searches.

## Check health

```powershell
(Invoke-WebRequest http://127.0.0.1:8081/health/ready -SkipHttpErrorCheck).Content
```

- `200` with database, schema and identity provider all `ok` means ready.
- `503` means the database is down, migrations are pending, or Keycloak's keys are not loaded.

`/health/live` only says the process is up. The API description (OpenAPI) is at
http://127.0.0.1:8081/api-docs/openapi.json.

## Look inside the database

Interactive session (`\q` to quit):

```powershell
docker compose exec postgres psql -U medina -d medina_dev
```

Inside it:

- `\dt` lists the tables.
- `\d skus` shows one table's columns.
- `\x` switches to one-field-per-line output, handy for wide rows.

One query without entering the session:

```powershell
docker compose exec -T postgres psql -U medina -d medina_dev -c "select count(*) from skus"
```

From a GUI tool (DBeaver, pgAdmin, the VS Code PostgreSQL extension), use host `localhost`, port
`5433`, database `medina_dev`, user `medina`, password `medina_dev_only`.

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
  - They are applied by the `cli` service on every `docker compose up`, or by hand with
    `cargo run -p medina-cli -- migrate run`; never when the API starts.
- **Code:** hand-written SQL via SQLx in `crates/infrastructure/src/postgres/*.rs`, checked at runtime (ADR 0002).
- **Organization boundary:** composite foreign keys on `(organization_id, id)` stop cross-organization links in the database itself.
- **Looking at it:** run `docker compose exec postgres psql -U medina -d medina_dev` (see "Look inside the database" above), then:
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

TODO   

requests screens and workflows

requests can come from warehouse e.g when stock is low , once req is made turned into a purchase order 

planning screens

inventory screen + module 



purchase order doc , download pdf, screen , attach doc as part of sending over email or whatsapp

mock email for purchase orders - mailpit **SMTP ** server for email demos

add photos functionlity when receiving

receiving- should allow for receiving less but noted , say order incomplete

verification step

notes - to explain why release , 


director - held in quarantine for whatever reason

should show more info , a bigger trail maybe on goods receipts

inventory should include whats in the warehouse , 

warehouse- lets you see whats in inventory ,suplier procurement only happens in main warehouse

when taking notes, a note the verifier or receiver or customer writes at a stage in the process , have the text box expand as more text is written.
change branch names from a,b to kisumu , mombasa , main to nairobi 
when logged in as branch, transfers module can be linked to tranfers page on products transfers

logged in as sales supervisor , feels complicated to have to create a customer and record details before recording the sale

the head of branch can't open Warehouse to check packing
head.main is allowed to check packing, but the web app doesnt show the Warehouse module tile, and the Warehouse pages refuse them.
the tile and pages only open for people who can pick or dispatch (or, for the tile, receive or release stock). A head of branch has none of those permissions. The backend already accepts them for packing, through sales.order.approve_exception.
Fix frontend only : let anyone with sales.order.approve_exception open the Warehouse board, pick list and packing pages at their branch. Don't give them picking or dispatch.

finance	Payments → M-Pesa matching 
finance	Bills → Payment runs returns error date value is not finite in DateTimeFormat.format()   when a specific payment run row is clicked 
