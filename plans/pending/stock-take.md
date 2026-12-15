# Stock take (stock counts)
Ticket: none yet (follows `plans/pending/inventory-module.md` phase 4, gate Q1 of that plan).
Status: **approved 2026-12-15** (user: "proceed", accepting every recommendation). Branch
`stock-take`, stacked on `inventory-module` (PR #27), worktree `../Medina-stocktake`, DB `medina_stocktake`.

## Why
Inventory → Stock take is a placeholder (`/inventory/stock-take`, `SectionPlaceholderPage`).
The legacy system has stock takes (`STKTAKE`, legacy_system_scope.md row 17, "increment 8:
stock counts with reasoned adjustments"). Today the only way to fix a wrong quantity is a manual
adjustment (`inventory.adjust.post`), which has no count, no second person and no variance record.

## Today (research 2026-12-15)
- Permissions exist, unused: `inventory.count.post` (branch) and `inventory.count.approve`
  (branch), `domain/src/identity/mod.rs:104-105`. Roles (`access_model.md`, migration
  `20261116000003_medina_roles.sql`): head of branch has both, director has approve, super
  admin has both, and the store-side roles listed in access_model.md have count.post.
- Ledger (ADR 0012): append-only `inventory_postings` / `inventory_entries`, signed base
  quantity per location, SKU, batch, bucket. `check_lines` allows **at most 500 lines per
  posting**, one line per balance. Adjustments take any sign and need a reason.
- A line may name a lot that is not recorded yet only when it adds stock (`BatchRef::Lot`):
  a count that finds an unknown lot can create it.
- Reservations (ADR 0015): the store refuses to take available stock that is reserved
  (`stock_reserved`). A count that finds less than is reserved cannot post as-is.
- Locations: `warehouse | store | bin | transit`; one transit location per site. Transit is
  never physically countable.
- Cost (BD-07, BD-44): moving weighted-average cost, branch cost at branches. Adjustments
  never change the average. Cost is shown only to cost readers (BD-43, `pricing::can_read_cost`).
- Finance (BD-33): the sub-ledger covers receivables and payables only; month end lists
  stock valuation from stock records and posts nothing. A count posts no finance entry.
- Approvals pattern: transfers refuse `SELF_APPROVAL`; My Tasks (`application/src/tasks.rs`)
  lists documents by the permission their approve step checks.
- Numbering pattern: `transfer_numbers` per organization.
- Scanning: Warehouse pick list takes a scanned or typed lot (keyboard-wedge scanner), no camera.
- Offline branch nodes (ADR 0006, BD-21): **designed, not built.** No node identity, outbox or
  sync exists (IMPLEMENTATION_STATUS roadmap row 7: "no"). ADR 0006 makes each branch node the
  owner of its own stock *and counts*, with branch-prefixed document numbers.
- Finance: BD-53 says receiving and selling post **no** accounting entries while finance is a
  sub-ledger; the A2 monthly export totals only posted sub-ledger entries today. Accounts have
  no Inventory account (`5000 Purchases (goods received)` is the only stock-related one);
  `finance_account_kind` has no `asset` kind.
- Freeze: nothing in the ledger can block postings for a scope today; it needs a new guard in
  the store's posting path (`postgres/inventory.rs` `post`) and in the database.

## Target workflow
1. **Start** (count.post or count.approve at the branch): pick the scope. Either the whole
   branch or a part: chosen locations and/or products (by search or category). Gets a number
   `SC-000001`. The starter chooses **freeze** (proposed default on): from start until approval
   or cancellation no posting may change a frozen location + SKU (sales picks, receipts,
   transfers, adjustments refused with `STOCK_FROZEN`); a head of branch can lift it early with
   a reason. The scope's balances become the **count sheet** (expected lines), without quantities
   shown to blind counters.
2. **Count** (count.post): counters open the sheet on phone or desktop, scan or type the lot,
   enter the quantity in any unit of the SKU (converted to base like other postings), the bucket
   (available by default; damaged; expired), or press "none found" (zero). They may add a lot
   or SKU that is not on the sheet (found stock). Several counters can work on one count; each
   line records who counted it and when. The **expected quantity is snapshotted when the line is
   saved**, not when the count starts, so stock that keeps moving elsewhere in the branch does
   not distort the result.
3. **Submit** (count.post): refused until every sheet line has a count or "none found".
4. **Review** (count.approve, not anyone who counted or submitted, `SELF_APPROVAL`): sees
   expected vs counted, the variance in units and (cost readers only) at cost, lines that moved
   since they were counted, and lines whose reduction would cut into reserved stock. They can:
   - **send lines back for recount**: those lines reopen for counting. The first count is kept as
     history, and the recount is blind and replaces it. The screen warns, without blocking, when
     the recount is by the same counter.
   - **approve**: every variance line gets a reason (bulk "apply to all" allowed); the count
     posts in one transaction, as one or more `count` postings of at most 500 lines each, and
     the count becomes **posted**.
   - **cancel** the whole count with a reason (nothing posts).
5. **Finance** (proposed): approval also posts one balanced, numbered entry in a new Stock
   journal: losses Dr `5100 Stock count differences` / Cr `1200 Inventory`, gains the reverse, at
   weighted-average cost; it reaches the A2 export through the account mapping.
6. **Offline** (proposed): counts follow ADR 0006 now (branch-owned, branch-prefixed numbers,
   every step decided at the branch, idempotent ids); the branch node and sync are built by their
   own plan.
7. **After**: Movements shows `count` postings with the count number. A count posting is not
   reversible. The correction is a new count. The count stays readable as a variance report.

## Phases
Slices are vertical (schema → API → UI per step). Backend gate: `cd Backend; set -a; . ./.env;
./scripts/check.sh` (on the plan's own DB). Frontend gate: `npm run gen:api && npm run check`.
E2E: mock mode `vite --mode mock --port 5184` with `E2E_BASE_URL`.

### Phase 1: Rules and schema (highest risk first)
Verified when: domain tests prove the lifecycle, snapshot variance and chunking; migration applies
and its guards refuse direct writes that break the rules.
Files to touch: `Backend/crates/domain/src/inventory/counts.rs` (new), `inventory/mod.rs`
(`PostingKind::Count`, `check_line` arm), `Backend/migrations/2026121x_stock_counts.sql`,
`Backend/docs/adr/0018-stock-counts.md`, `Backend/docs/data_dictionary.md`.

#### Step 1.1: Domain rules (Size: S)
- Acceptance criteria: `CountStatus` (counting → submitted → posted | cancelled; submitted →
  counting on recount); variance = counted − expected-at-save; per-line reason required when the
  variance ≠ 0; `PostingKind::Count` any sign, permission `CountApprove`, never reversible.
- Verification command: `cargo test -p medina-domain inventory::counts`
- Test seams: pure domain functions.
- Blocked by: gate.

#### Step 1.2: Migration (Size: M)
- Acceptance criteria: `count_numbers`, `stock_counts` (site, number, status, scope, version,
  who/when per step, cancel reason), `stock_count_scope` (locations, SKUs), `stock_count_lines`
  (location, SKU, batch or new lot + expiry, bucket, expected_base snapshot, counted_base,
  entered quantity + unit, counted_by/at, round, reason), `stock_count_postings`
  (count → posting ids); guard trigger: a location+SKU is in at most one open count; transit
  locations refused; `inventory_postings.kind` gains `count`.
- Verification command: `./scripts/check.sh` (sqlx migrate + Postgres tests)
- Test seams: Postgres store tests for the guards.
- Blocked by: 1.1.

### Phase 2: Start and count (vertical slice A)
Verified when: a counter can start a count, see a blind sheet and save counts on a phone, end to end.
Files to touch: `application/src/counts.rs`, `ports/counts.rs`, `infrastructure/src/postgres/counts.rs`,
`api/src/routes/counts.rs`, `api/src/dto/counts.rs`, `bootstrap.rs`, `openapi.rs`,
`Backend/tests/e2e/tests/counts.rs`, `Frontend/src/features/inventory/stockTake/*`,
`Frontend/src/mocks/stockCounts.ts`, `router.tsx` (replace the placeholder route).

#### Step 2.1: API: start, sheet, save line (Size: M)
- Acceptance criteria: `POST /api/v1/stock-counts` (scope), `GET /stock-counts` (list, filters
  status/site), `GET /stock-counts/{id}` (sheet; `expected_*` null unless count.approve),
  `PUT /stock-counts/{id}/lines/{line}` and `POST /stock-counts/{id}/lines` (found stock), each
  idempotent and versioned; expected snapshotted at save.
- Verification command: `cargo test -p medina-e2e --test counts`
- Test seams: HTTP e2e (blindness, branch scope, overlapping scope refused).
- Blocked by: 1.2.

#### Step 2.2: UI: list, start, count entry (Size: M)
- Acceptance criteria: Stock take tab lists counts (cards on phones, table on wide screens);
  "Start count" with scope picker; count screen with scan/type lot, unit, bucket, none found,
  progress (n of m counted); no expected quantity shown to blind counters.
- Verification command: `npm run check && npx playwright test e2e/stockTake.spec.ts`
- Test seams: component tests + mock e2e at 375 and 1280.
- Blocked by: 2.1.

### Phase 3: Submit, review, recount (vertical slice B)
Verified when: a count can be submitted, reviewed with variances, and lines sent back and recounted.

#### Step 3.1: API: submit, review data, recount (Size: M)
- Acceptance criteria: `POST /stock-counts/{id}/submit` refused with uncounted lines;
  review payload has variance units, value at cost (cost readers only), `moved_since_counted`,
  `reserved_shortfall`; `POST /stock-counts/{id}/recount` (line ids) reopens lines, keeps
  round history.
- Verification command: `cargo test -p medina-e2e --test counts`
- Test seams: HTTP e2e.
- Blocked by: 2.1.

#### Step 3.2: UI: review screen and recount (Size: M)
- Acceptance criteria: review table (variance first, filters: variance only, moved, reserved);
  select lines → recount; same-counter warning; history per line.
- Verification command: `npm run check` + mock e2e
- Test seams: component tests + mock e2e.
- Blocked by: 3.1, 2.2.

### Phase 4: Approve and post (vertical slice C)
Verified when: approving posts the variances to the ledger in ≤500-line postings, the counts appear
in Movements and My Tasks, and self-approval / reserved shortfall are refused.

#### Step 4.1: API: approve, cancel, My Tasks (Size: M)
- Acceptance criteria: `POST /stock-counts/{id}/approve` (reasons per line or bulk) posts all
  variances in one transaction, chunked, `SELF_APPROVAL` for counters/submitter, refused with
  `RESERVED_SHORTFALL` listing the orders when a reduction would cut reserved stock;
  `POST /stock-counts/{id}/cancel`; My Tasks gains task type `stock_count`
  (count.approve at the site); `reverse_posting` refuses `count`.
- Verification command: `cargo test -p medina-e2e --test counts --test tasks --test stock_api`
- Test seams: HTTP e2e incl. a 501-variance count (two postings) and a reserved shortfall.
- Blocked by: 3.1.

#### Step 4.2: UI: approve, cancel, Movements, My Tasks (Size: M)
- Acceptance criteria: approve dialog with reason per line + apply to all; cancel with reason;
  posted count is a read-only variance report; Movements kind filter includes Count and links to
  the count; My Tasks shows waiting counts.
- Verification command: `npm run check && npx playwright test e2e/stockTake.spec.ts e2e/inventory.spec.ts`
- Test seams: component tests + mock e2e.
- Blocked by: 4.1, 3.2.

### Phase 4b: Freeze and finance entry (after the second gate)
#### Step 4b.1: Freeze guard (Size: M)
- Acceptance criteria: frozen scope refuses every posting that changes it (`STOCK_FROZEN`, in the
  application and a database trigger); lift with reason by count.approve; freeze ends on
  approve/cancel; reservations unaffected.
- Verification command: `cargo test -p medina-e2e --test counts --test stock_api --test transfers`
- Test seams: HTTP e2e: a pick, a receipt and a transfer refused while frozen, allowed after.
- Blocked by: 2.1.
#### Step 4b.2: Finance entry on approval (Size: M)
- Acceptance criteria: migration adds Stock journal, accounts 1200 / 5100 and the mapping rows;
  approval posts the balanced entry in the same transaction; the entry is reversed only by a
  new count; appears in A2 and the month-end checklist.
- Verification command: `cargo test -p medina-e2e --test counts --test month_end`
- Test seams: HTTP e2e + finance ledger balance test.
- Blocked by: 4.1.
#### Step 4b.3: Offline-ready rules (Size: S)
- Acceptance criteria: numbers come from a per-branch series with the branch code prefix
  (`SC-<branch>-000001`); no step reads or writes another site's stock; documented in ADR 0018.
- Verification command: `./scripts/check.sh`
- Test seams: Postgres store tests.
- Blocked by: 1.2.

### Phase 5: Docs and testing guide (Size: S)
Verified when: ADR 0018, data dictionary, access_model (count permissions now used),
IMPLEMENTATION_STATUS work-log row, TESTING_GUIDE stock take section with a manual checklist,
`modules.ts` and placeholder removed.
Blocked by: 4.2.

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Expected quantity | Snapshot per line when it is saved; frozen counts cannot move anyway | Live counts stay correct for stock that moves before or after the line is counted |
| Freeze, finance, offline (user 2026-12-15) | In scope; shape waits for the second gate | User moved all three from out of scope to in scope |
| Posting | New ledger kind `count`, permission `inventory.count.approve`, not reversible | Movements can tell counts from manual adjustments; approval is the control; a wrong count is fixed by a new count |
| Size | One count may post several ≤500-line postings in one transaction | Ledger rule `MAX_LINES` stays unchanged |
| Value | Weighted-average cost (branch cost at branches), cost readers only | BD-07, BD-43, BD-44 |
| Gate 1 Q1 scope | Whole branch or part (locations, products, category); one open count per location + SKU | User accepted recommendation |
| Gate 1 Q3 blind | Counters with only count.post never see expected or variance | User accepted |
| Gate 1 Q4 approval | Every count approved by count.approve holder who neither counted nor submitted; no auto-post tolerance | User accepted |
| Gate 1 Q5 recount | Reviewer picks lines; same-counter recount warns, never blocks | User accepted |
| Gate 1 Q6 uncounted | Submit refused until every line is counted or "none found" | User accepted |
| Gate 1 Q7 reserved | Approval refused with `RESERVED_SHORTFALL` listing orders; no automatic unreserving | User accepted |
| Gate 1 Q8 where | Inventory → Stock take, cards on phones, table on wide; Warehouse unchanged | User accepted |
| Gate 1 Q9 value | Weighted-average cost (branch cost at branches), cost readers only | User accepted |
| Gate 1 Q10 out | No printable sheets, no camera scanning (keyboard-wedge scan only), no cycle-count planning | User accepted |
| Gate 2 A finance | Approval posts a Stock-journal entry: loss Dr 5100 / Cr 1200, gain reverse, at average cost; BD-53 exception for counts only | User accepted; accountant to confirm codes |
| Gate 2 B offline | Counts follow ADR 0006 (branch-owned, `SC-<branch>-000001`, steps decided at the branch); node + sync are their own plan | User accepted |
| Gate 2 C freeze | Chosen at start, default on; blocks every posting changing a frozen location + SKU from start to approve/cancel; count.approve lifts early with reason | User accepted |
| Gate 2 D reservations | New reservations allowed during a freeze; picking waits | User accepted |
| Count differences account (user 2026-12-15) | 5150 Stock count differences (expense) in place of 5100; 1200 Inventory; journal STK Stock (adjustment); entry kept gross (losses and gains on separate lines); no entry when the value is zero; a line with no known cost counts as zero; dated today (EAT) | 5100 is already Purchase price variance; user accepted |
| Ledger kind and links | Enum value in its own migration; each ≤500-line chunk has its own source id (`stock_count` / new uuid), linked by `stock_count_postings`; postings carry `document {kind, id, reference}` | The ledger allows one posting per source; Movements can open the count |
| Column name | `frozen` (not `freeze`) | `freeze` is a reserved word in Postgres |
| Who does what | Start: count.post or count.approve; count and submit: count.post; recount, approve, cancel, lift freeze: count.approve. Recount and approve refused (`SELF_APPROVAL`) for anyone who counted a line or submitted; the starter is not excluded; cancel has no four-eyes rule | Four eyes on what posts; cancel posts nothing |
| Line saves | Versioned per line (count version changes only on steps); save and found return the line, not the whole count | Several counters save in parallel without conflicts |
| History | Every save kept (all rounds) in `stock_count_line_counts`; the previous counter is returned for the same-counter warning | Reviewer sees what changed between rounds |
| Whole-site scope | Resolved at start to active locations except transit and dispatch staging; sheet = balances above zero; at most 20,000 lines (`COUNT_TOO_LARGE`) and 2,000 chosen SKUs | Staging stock belongs to transfers and orders |
| Found stock | Must be in the count's locations and SKUs; an existing lot resolves to its batch (expiry mismatch refused); expired batch counted in the expired bucket; duplicate → `COUNT_LINE_EXISTS` | One line per balance |
| Reserved check | At approval under the stock locks; lists line numbers and `SO-` orders | Same lock as reservations (ADR 0015) |
| Freeze enforcement | Service check in the shared posting path (all kinds, reversals included) plus trigger `inventory_entries_frozen`; `count` postings exempt; reservations unaffected | Every writer is covered |
| Month end | Listed item `stock_counts` (information, not blocking) | Counts are not a close blocker |
| Unit cost | Branch average (`branch_sku_costs`) else organization average (`sku_costs`) | BD-43, BD-44 |

## Not yet specified
- Phase 2: printable count sheet (PDF): proposed out of scope (gate Q10).
- Phase 4: whether an approved count should also lift a batch's expired/damaged status beyond
  the bucket move it posts: fog, researched at pickup.
- Phase 4b: the accountant's confirmation of account codes 1200 / 5100 (seeded as a proposal,
  changeable through the account mapping, A3).

## Always / Never
- Always: blind counting for counters; second person approves; every variance has a reason;
  every step audited, idempotent and versioned; branch scope on every read and write.
- Never: editing or deleting ledger or finance entries; automatic release of other people's
  reservations; scheduled cycle-count planning (ABC).

## Progress
| Phase | Status |
| --- | --- |
| Gate | approved 2026-12-15 |
| 1 Rules and schema | done 2026-12-15 |
| 2 Start and count | 2.1 API done 2026-12-15; 2.2 UI done 2026-12-15 |
| 3 Submit, review, recount | 3.1 API done 2026-12-15; 3.2 UI done 2026-12-15 |
| 4 Approve and post | 4.1 API done 2026-12-15; 4.2 UI done 2026-12-15 (Movements Count kind and link, My Tasks) |
| 4b Freeze, finance, offline-ready | done 2026-12-15 (backend) |
| 5 Docs and testing guide | backend docs done 2026-12-15 (ADR 0018, data dictionary, access model, BD-53, OpenAPI); testing guide stock take section, `modules.ts` and placeholder removed 2026-12-15 |
