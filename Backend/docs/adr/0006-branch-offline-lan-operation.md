# ADR 0006: Branch operation offline over the LAN

Status: accepted (2026-11-16, local-first convention approved by the product owner). Implements BD-21. Overrides the PRD's "online-first, no offline stock authority" assumption. Must be accepted before increment 3 (stock ledger), because the ledger's ownership rules depend on it.

## Requirement (BD-21, product owner)
A branch keeps working when its internet link is down, as long as its own devices reach each other over the branch LAN.

## What a "branch node" is
One ordinary computer at the branch (a mini PC is enough) with a UPS. It runs the Medina software and a local database. Every device in the branch (tills, laptops, tablets) opens Medina in a browser and talks to this computer over the LAN. If the branch has only one computer, that computer is both the node and the workstation.

## Convention: always local-first, sync in the background
The branch computer is **always** the place where that branch's sales and stock movements are recorded, online or offline. It pushes each change to the cloud within seconds whenever the internet is up, and catches up automatically after an outage.

We considered and rejected "use the cloud while online and switch to the local computer only when offline":
- **The switch happens at the worst moment.** The connection drops mid-sale, so nobody knows whether the sale reached the cloud. Flapping connections switch back and forth.
- **The local copy would be stale.** For the branch to sell offline, its computer must already hold current stock, so it has to sync continuously anyway.
- **Oversell risk.** During an outage the cloud still shows the branch's stock as available, and main could sell or reserve units the branch has already sold.
- **The offline path is rarely exercised.** It runs only during outages, so its bugs surface on the worst day. Local-first uses the same path every day.

With local-first, staff see no mode change. Main sees branch stock within seconds while online, and sees it clearly marked "last synced at …" during an outage.

Requests between sites (a branch requisition to main, a dispatch from main) are confirmed in seconds while online. While a site is offline, its requests wait as pending.

If the branch computer fails, the cloud holds everything up to the last sync. A replacement computer restores from the cloud, and only changes made during the outage and not yet synced are at risk, which local backups cover.

## Proposal: a branch node per branch
Each branch runs a **branch node**: the same `medina-api` and `medina-worker` binaries with a local Postgres, on a small server on the branch LAN. Branch devices talk to the node. The central deployment (main warehouse, telesales, reporting) is the hub. When the internet is up, nodes and hub sync continuously, so offline is the exception rather than a separate mode.

### Who owns what (no two places can change the same stock)
| Record | Authoritative system | Others see |
| --- | --- | --- |
| A branch's own stock: balances, its sales issues, counts, receipts at that branch | That branch's node | Synced copy with an `as_of` time, flagged stale when the link is down |
| Main warehouse stock, procurement, transfers dispatched from main | Hub | Synced copy |
| Catalogue, prices and settings, users, roles, branches | Hub (changes go through ADR 0007 approvals) | Read-only replica on each node, valid from its effective date |
| Customers | Hub; a node can create a provisional customer offline, merged on sync | Synced copy |

Because each stock balance has exactly one owner, a branch can sell its own stock offline without any risk of another site selling the same units. What does **not** work while a branch is offline:
- The hub (e.g. telesales at main) cannot reserve that branch's stock. It sees the last synced quantity marked stale.
- The branch cannot reserve main's stock.

Orders needing another site's stock queue as requests and are confirmed when the link returns.

### Sync
- Each node writes its own postings to its own ledger with a transactional outbox (already planned). Events carry stable IDs, the node ID and a per-node sequence number, and are applied idempotently at the hub. The idempotency design from increment 1 extends to this.
- Inter-site documents (transfers, branch-routed customer orders) have one owner per step. Dispatch is posted by the sender and receipt by the receiver, so dispatch and receipt never conflict.
- Settings, prices and catalogue flow hub → node with versions and effective dates. A node never edits them.

### Document numbers
Each node issues numbers from its own series with a branch prefix (e.g. `BR-A-SO-000123`), so offline numbering cannot collide.

### Sign-in while offline (decided: BD-24, option 1)
Access-token verification already works offline: the node verifies tokens against cached Keycloak keys. New sign-ins need Keycloak, though. Options:
1. **Longer branch sessions.** Staff sign in while online. During an outage, the node accepts tokens until a configurable offline grace period (e.g. one shift). No new sign-ins until the link returns. Simplest option.
2. **Keycloak on each branch node**, replicated from the hub. Full offline sign-in, but every branch then runs and backs up a Keycloak.
3. **Node-local PIN unlock** for staff who already signed in on that device within N days. A middle ground, but more security design.

Decision: option 1, with the grace period as a governed setting. Revisit 2 or 3 only if measured outages exceed a shift.

### Revocation offline
Suspensions and revocations made at the hub reach the node only when the link returns. The offline grace period bounds that exposure, and a branch manager on the node can suspend locally.

## Consequences
- Increment 3 (ledger) adds a site/node identity on every posting, per-node sequences and ownership checks.
- Each branch needs a server, a UPS, local backups and a remote update process. The hub needs a sync monitor (lag per node, stuck events).
- Testing must cover offline periods: sell offline, reconnect, reconcile, plus duplicate and out-of-order event delivery.
- Increments 1–2 need no rework. Users, roles and branches stay hub-owned and replicate down.

## Structure (accepted)

### 1. Sites
Every physical site runs a node, **including the main warehouse** (its internet can fail too). A site is a branch: the existing `branches` table gains the site role, and each location belongs to exactly one branch, so ownership of every stock balance is already defined. The cloud **hub** is not a site. It aggregates, holds master data, serves remote users and reporting, and monitors sync.

```
                         CLOUD HUB  (medina-api + worker + Postgres + Keycloak)
                         master data · all-site reporting · sync monitor
                                ▲  outbound HTTPS only, started by each node
          ┌─────────────────────┼─────────────────────┐
     MAIN node              BR-A node              BR-B node
     PC + Postgres          PC + Postgres          PC + Postgres
     owns main stock        owns BR-A stock        owns BR-B stock
       ▲   ▲   ▲              ▲   ▲                  ▲
     browsers on LAN        browsers on LAN        browsers on LAN
```

### 2. One codebase, two modes
The same binaries and migrations run everywhere, configured with `SITE_MODE=hub|node`, `SITE_BRANCH_ID` and `HUB_URL`. A node holds three kinds of data:
- **Owned:** its site's ledger, sales, receipts, counts and documents. Read/write; the authority.
- **Replicated master data:** catalogue, approved settings and prices, users, roles and grants, branches, customers, suppliers. Read-only on the node; changed only at the hub, through ADR 0007 change requests (which can be drafted offline and are submitted when online).
- **Other sites' stock snapshots:** read-only, shown with "as of" times.

The posting service refuses any stock change for a location whose owning site is not this node. This is a database-backed check, like the organization isolation in increment 1.

### 3. Identifiers and numbers
IDs are UUIDv7, generated anywhere without coordination (already used). Human document numbers come from a per-site series: `MAIN-SO-000123`, `BRA-SO-000045`.

### 4. Sync protocol
- **Up (node → hub):** every committed change writes an outbox event in the same transaction, with `event_id`, `site_id`, a gap-free `site_seq`, type, payload version and payload. The node's worker pushes batches to `POST /sync/v1/push`. The hub applies them in `site_seq` order with a unique `(site_id, site_seq)` key, so retries and duplicates are harmless, and acknowledges the high-water mark. Delivery is at least once and application is idempotent.
- **Down (hub → node):** the hub keeps an ordered change feed (`hub_seq`) of master-data versions, revocations and other sites' stock snapshots. Nodes pull `GET /sync/v1/pull?after=<hub_seq>` (long-poll when online, so seconds of delay) and store their cursor.
- **Cross-site requests** follow Medina's supply chain: branches request stock from main, main allocates and dispatches from its own stock, and main buys from suppliers based on branch sales and estimates. Each step is posted by the site that owns the stock involved:
  - a **branch requisition** is created at the branch and sent to main;
  - main approves/allocates and **dispatches** (main's node posts it; stock moves to transit);
  - the branch **receives** (the branch node posts it);
  - a **customer order routed through a branch** (the Mombasa example) reserves main stock at main and travels with the dispatch.

  These are messages to the other site's inbox. Online they take seconds; offline the request stays "pending" and is never assumed confirmed. Telesales sell from main's stock; branch stock is shown to them read-only (BD-27).
- **Node authentication to the hub:** a Keycloak client-credentials service identity per node (the `service` actor type already exists in audit). Branches need no inbound ports, so nodes work behind ordinary routers and 4G.

### 5. Conflicts are prevented by ownership, then handled by process
| Situation | Rule |
| --- | --- |
| Same record edited at two sites | Impossible: each record has one owning site, and master data is edited only at the hub |
| Offline sale used a price version superseded at the hub meanwhile | The sale keeps the version it used (snapshot) and appears in a "sold on outdated price" exception report |
| Customer created offline at two branches | Provisional customers sync up; the hub flags likely duplicates for merge review |
| Truck arrives while the branch is offline and the dispatch hasn't synced | The branch records a provisional receipt in quarantine (not sellable), matched automatically when the dispatch arrives. Later: a QR code on the delivery note carries the dispatch data |
| User suspended at the hub while the branch is offline | Applies when the link returns; bounded by the offline grace period (BD-24) |

### 6. What runs at a branch
A mini PC (Linux) with a UPS, running Docker Compose: Postgres, `medina-api` in node mode (it also serves the web app), `medina-worker` (sync agent and local jobs), and a local HTTPS proxy. Devices open `https://medina.<branch>.local` (local certificate authority installed once per device). Backups (see below) cover the node's database and the changes not yet synced. Updates are pulled from the hub and applied by a supervised script, never automatically mid-shift.

### 6a. Backups (no BullMQ or Redis)
Backups are a PostgreSQL concern, not a job-queue concern. BullMQ would add a Node.js runtime and Redis to every site, which the PRD and agent instructions rule out, and the existing Postgres job queue (ADR 0003) already covers scheduling and retries.
- **Tool:** pgBackRest (or WAL-G; final choice and versions verified during the pilot-controls increment) with continuous WAL archiving, so the database can be restored to any point in time, not just last night.
- **Node:** two repositories. A local disk is always available, even offline. Cloud object storage is pushed when online. Business data also reaches the hub through sync within seconds, so the backup mainly covers the not-yet-synced gap and fast local recovery.
- **Hub:** managed PITR from the hosting provider, or the same tool to object storage, plus a retained copy in a separate account.
- **Scheduling and visibility:** systemd timers or the tool's own scheduler run the backups. A `backup.verify` job in our existing queue checks the age of the latest backup and WAL, and reports per-site status to the hub monitor, with an alert when a site is behind.
- **Restore drills:** a scheduled restore into a scratch database with a row-count and checksum comparison. A backup that has never been restored doesn't count (PRD pilot controls).

### 7. Monitoring and reconciliation
The hub shows each node's last contact, sync lag (events and age), stuck events and version. A periodic job compares each node's balances with the hub's copy using checksums per SKU/location. Any difference raises an alert. Nothing is overwritten silently.

### 8. Rollout without blocking the pilot
Where a site's authority lives is configuration: **hosted at the hub** (no node yet) or **at its node**. The pilot can start with every site hosted at the hub, all online, using the same ownership checks. A site moves to its own node through a handover: freeze the site's postings, sync, switch authority, unfreeze. Sites move one at a time, so hardware can arrive gradually.

### 9. Build sequence
1. Increment 3 (ledger): `site_seq` outbox, per-site document series and owning-site checks from day one, while everything is still hosted at the hub.
2. Sync increment (new, after 3): push/pull endpoints, node mode, change feed, cross-site request inbox, handover command. Tests run two Postgres databases with simulated outages, duplicates and out-of-order delivery.
3. Pilot one branch node with real outage drills before adding more.
