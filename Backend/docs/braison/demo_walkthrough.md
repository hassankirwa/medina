# Demo walkthrough: order → approve → send → receive → release, in the web app

The prototype story is shown in the browser, on `main` as of 14 Dec: the procurement screens
(PR #8), Hassan's products, pricing, branch prices and stock transfers (PRs #9–#18), and his
customers, sales orders, warehouse, delivery and finance modules (PRs #19–#25).
Sections 1–6 are the core story. If there is time, section 7b adds pricing and transfers, and
section 7c tours sales and finance on the seeded data. Each step is
done by the person whose job it is. Terminal checks along the way
show the same thing in the database and the tests. Commands are PowerShell, run from the repo root
(`medina/`) unless a step says otherwise.

| Who                                   | Signs in as                                 | Does                                                     |
| ------------------------------------- | ------------------------------------------- | -------------------------------------------------------- |
| Buyer (procurement)                   | `buyer@medina.test`                       | drafts the order, submits it, records it as sent         |
| Director                              | `director@medina.test`                    | approves (or returns) the order                          |
| Receiving clerk                       | `receiving@medina.test`                   | receives the delivery on a phone, posts it to quarantine |
| Receiving verifier                    | `verifier@medina.test`                    | releases or holds what arrived                           |
| Finance (optional)                    | `finance@medina.test`                     | sees cost and margin; proposes prices; invoices, payments and bills (sections 6b, 7b, 7c) |
| Heads of branch, warehouse (optional) | `head.main@`, `head.a@`, `warehouse@` | approve, dispatch and receive a transfer (section 7b); pick, pack and deliver (section 7c) |
| Sales (optional)                      | `supervisor@`, `agent.a@`               | take orders at the main warehouse and at Branch A (section 7c) |

The password for all of them is `medina-dev-password`. These are local Keycloak test users only.
`steward@` and `steward2@` no longer exist (PR #17, 7 Dec): `buyer@`, `warehouse@` and heads of
branch now draft catalogue records, and heads of branch approve them. The full user list is in
`docs/testing/TESTING_GUIDE.md` section 3.

The data comes from one command, `medina dev demo-seed`. It loads, in this order:

1. **Users and settings** (what `dev seed` loads): the dev organization, branches, users,
   pricing and finance settings, four made-up products and five customers named "… (dev)".
2. **Products and stock** (what `dev demo-data` loads): the client's real product list, with
   **demo** packs, prices and stock, and demo suppliers named "… (demo)". Stock entered only
   through orders and receiving.
3. **Sales and finance** (new): demo selling prices, five customers named "… (demo)", 22 sales
   orders left at every stage from draft to delivered, delivery runs, invoices, payments, credit
   notes, old debt, supplier bills and an M-Pesa statement. Section 7c lists where each shows.

Every pack size, price, customer and document is a demo value; say so if asked. Branch prices
and transfers are **not** seeded: section 7b creates them live.

---

## 0. Before the demo (about 20 minutes ahead)

### 0.1 Start everything: one command (terminal 1)

Docker Desktop must be running. From `medina/` (or `Backend/`, `Backend/deploy/`, `Frontend/`):

```powershell
docker compose up -d --build
```

This starts the database, Keycloak, the migrations, the API, the background worker and the web
app, in that order. `--build` recompiles the backend if a pull changed it; otherwise it takes
seconds. **Migrations are applied on every `up`**, so a pull needs no separate migrate step. How
it works and every related command: [dev.md](dev.md), "Start everything".

```powershell
docker compose ps -a
```

Expect:

- `postgres` and `keycloak`: `Up … (healthy)`.
- `cli`: `Exited (0)`, meaning the migrations were applied.
- `api`, `worker` and `web`: `Up`.

Then check (expect `200` twice):

```powershell
(Invoke-WebRequest http://127.0.0.1:8081/health/ready -SkipHttpErrorCheck).StatusCode
```

```powershell
(Invoke-WebRequest http://localhost:5173/health/ready -SkipHttpErrorCheck).StatusCode
```

The first checks the API directly. The second goes through the web app's proxy, so it proves the
web app reaches the API.

Open **http://localhost:5173**. The address must be `localhost`, not `127.0.0.1`: Keycloak only
accepts sign-ins from that origin.

Don't also run `cargo run -p medina-api` or `npm run dev`: they would clash with the containers
on ports 8081 and 5173.

### 0.2 Demo data (needed after a pull that adds features, and before showing anyone)

Pick one:

- **A. Keep the data:** top up users and settings, and add whatever demo data is missing (on a
  database loaded with the older `dev demo-data`, this adds the sales and finance data):

  ```powershell
  docker compose run --rm cli medina dev demo-seed
  ```

  Receipts posted before 6 Dec have **no cost**, so those products show no average cost on the
  Pricing tab and get no demo selling price. For users and settings only, `dev seed` still
  works and takes seconds.
- **B. Fresh demo data (recommended before showing anyone):** wipe and reload. Every demo receipt
  is then costed, and order numbers start clean. **This deletes everything in `medina_dev`.**
  Keycloak users are kept. Stop the API and worker first, then wipe:

  ```powershell
  docker compose stop api worker
  ```

  ```powershell
  docker compose exec -T postgres psql -U medina -d postgres -c "DROP DATABASE medina_dev WITH (FORCE)" -c "CREATE DATABASE medina_dev OWNER medina"
  ```

  Then reload: `up` re-applies the migrations to the empty database, and `demo-seed` fills it.

  ```powershell
  docker compose up -d
  ```

  ```powershell
  docker compose run --rm cli medina dev demo-seed
  ```

`demo-seed` reads `KB/pharmacy_catalog_normalized.csv`. That file is confidential: it stays on
this machine and is never committed. **After `dev seed complete` it prints nothing for about
4 minutes** while it submits and approves the product list. It is working; don't press `Ctrl+C`. (On a database that already has the product list, the whole command takes under a minute.)
It then prints `demo SKUs: 300 (…)` and `stock: …`, then the sales and finance counts
(`sales orders: 22 (…)`, `invoices: 5 issued, 1 draft, …`), and ends with
`dev demo-seed complete`. The command is safe to run again; a second run changes nothing, except
that it holds stock afresh for the two orders waiting for approval (a hold lasts four hours).

On a machine without the client's file, add `--no-catalogue`: the sales and finance data then
use only the four made-up products. The older `dev seed` and `dev demo-data` still work on their
own; `demo-seed` runs both.

### 0.3 Watch for errors (terminal 2)

Leave this running during the demo. It prints only problems: errors, warnings, every
`4xx`/`5xx` response, and Vite errors. Each hit is followed by the request's path and
`request_id`:

```powershell
docker compose logs -f --no-color --since 1m api worker web | Select-String -Pattern ' ERROR | WARN |status: [45]\d\d|\[vite\].*error' -Context 0,2
```

A `401` right after sign-in, or a `404` while a screen probes for optional data, can be normal.
Look closer at what repeats, and at anything `5xx`.

### 0.4 Full logs of one part

The API and web app start with 0.1; there is no separate terminal for each any more. To read
everything one part prints (`api`, `worker`, `web`, `keycloak` or `postgres`):

```powershell
docker compose logs -f api
```

### 0.5 Run the checks once (terminal 3)

These take a few minutes, so run them before the audience arrives. During the demo, run only
the short tests in section 7.

Frontend, in `Frontend`:

```powershell
npm run typecheck; npm run lint; npm run test; npm run build
```

Expect `Tests  187 passed (187)` (count on 7 Dec) and `✓ built`. On a busy machine a few
whole-app tests can hit the 5-second test timeout, and which ones varies from run to run (seen
7 Dec). If so, rerun the failing file on its own, e.g.
`npx vitest run src/features/products/products.test.tsx`; a real failure fails every time. For the formatting check, use
`npx prettier --check --end-of-line auto .`. Plain `npm run format:check` fails on Windows line
endings across the whole repo, which is a known issue not caused by this work.

Backend, in `Backend` (Git Bash, because `check.sh` is a bash script):

```bash
$env:DATABASE_URL="postgres://medina:medina_dev_only@localhost:5433/medina_dev"; $env:AWS_LC_SYS_PREBUILT_NASM="1"; & "C:\Program Files\Git\bin\bash.exe" ./scripts/check.sh
```

Expect `all checks passed`. The tests create and drop their own databases, so the demo data is
safe. If the only failure is `docs/api/openapi.json is stale`, see the line-ending note in
`docs/runbooks/local-development.md`.

### 0.6 Browser setup

- **One person per browser session.** Plain tabs in one browser share one sign-in: the login
  server (Keycloak) keeps one cookie per browser. Signing in as someone else in a new tab signs
  the first tab out within 5 minutes (tested 9 Dec).
- **Easiest: Firefox with Multi-Account Containers** (a free add-on made by Mozilla). Each
  container is a separate cookie jar, so each tab can be a different user:
  1. Make one container per person: Buyer, Director, Receiving, Verifier.
  2. Right-click the **+** (new tab) button → choose a container.
  3. Open `http://localhost:5173` and sign in as that person.
     Tabs are coloured by container, so you can see who is who at a glance.
- **Without the add-on:** keep four sessions side by side, each with its own sign-in: a Chrome
  window, a Chrome incognito window, Edge and Firefox. Chrome profiles also work (profile icon →
  **Add**), but each profile opens in its own window, not a tab. Or sign out and back in between
  steps (avatar → Sign out).
- **Phone view for receiving:** in the clerk's browser, open DevTools (`F12`) and press
  `Ctrl+Shift+M`, then pick a phone size (375 px wide, e.g. iPhone SE). A real phone can't be
  used: the sign-in service only answers on this computer's `localhost`.
- After signing in, choose **Main Warehouse (dev)** as the working branch. Receiving,
  quarantine, adjustments and transfers follow the working branch.
- Use a **separate private window per user**, or sign out between users: otherwise Keycloak
  signs you straight back in as the previous person.

### 0.7 Terminal helpers (paste once into terminal 3, from `medina/`)

These are for checking things during the demo. Each call signs in as the user you name.

```powershell
$Api = "http://127.0.0.1:8081/api/v1"
function Get-MedinaToken($User) {
  (Invoke-RestMethod -Method Post "http://localhost:8180/realms/medina/protocol/openid-connect/token" `
    -Body @{ grant_type = "password"; client_id = "medina-dev-tools"; username = "$User@medina.test"; password = "medina-dev-password" }).access_token
}
function Invoke-MedinaGet($User, $Path) {
  $r = Invoke-RestMethod "$Api$Path" -Headers @{ Authorization = "Bearer $(Get-MedinaToken $User)" } -SkipHttpErrorCheck -StatusCodeVariable sc
  Write-Host "GET $Path as $User -> $sc" -ForegroundColor Cyan; $r
}
function Invoke-MedinaSql($Sql) { docker compose exec -T postgres psql -U medina -d medina_dev -c $Sql }
```

To look around the database by hand instead (`\dt` lists tables, `\q` quits):

```powershell
docker compose exec postgres psql -U medina -d medina_dev
```

---

## 1. Opening: where things live (buyer@)

1. Sign in as **buyer@**, choose Main Warehouse (dev). The workspace shows module tiles.
2. Click **Procurement**. Inside a module the app now fills the window (PR #12): a full-width top
   bar with the module's tabs attached under it, underlined when active: **Purchase orders**,
   **Goods receipts**, **Suppliers**, **Quarantine**. **Planning** and **Requests** are greyed out
   with **Soon**: they come with the next backend increment. Products uses the same layout.
3. Open **Suppliers**. Search `demo`, then filter **Blocked** and **Inactive** to show that
   suppliers can be stopped, with a reason. Open **Demo Pharma Distributors (demo)**: its
   contacts, payment terms and the items it sells, about 100 in the demo data.

   Say: *an order can only list items set up for that supplier, in a pack the supplier sells.*

## 2. Draft and submit the order (buyer@)

1. **Purchase orders** → **New order**
2. Supplier **Demo Pharma Distributors (demo)**. Blocked and inactive suppliers are not offered.
   Deliver to **Main Warehouse (dev)**, and pick an expected date.
3. Add an item: **Paracetamol 500 mg tablet, box (demo)**, quantity `6`, unit price `850.50`.
   The line total and the order total update as you type.
4. **Save draft**. Note the order number (e.g. `PO-00022`); this script calls it **PO-N**.
5. **Edit**, change the quantity to `8`, and save. The total becomes **KES 6,804.00**.
6. **Submit for approval**. The status becomes **Awaiting approval**.
7. Point out that **Approve** is disabled for the buyer, with the reason shown: the person who
   drafted, edited or submitted an order can't approve it (four eyes).

**Check in the terminal:**

```powershell
Invoke-MedinaSql "SELECT number, status, updated_at::timestamp(0) FROM purchase_orders ORDER BY number DESC LIMIT 3"
```

## 3. Approve (director@)

1. In the director's browser: **Procurement** → filter **Awaiting approval** → open **PO-N**.
2. Optional: show **Return for changes**. The button stays disabled until a reason is typed.
   Cancel it.
3. **Approve**. The status becomes **Approved**. The director has no **Record as sent**: that is
   procurement's step.

**Check, who did what** (the audit trail):

```powershell
Invoke-MedinaSql "SELECT a.occurred_at::timestamp(0), u.email, a.action FROM audit_events a LEFT JOIN users u ON u.id = a.actor_user_id WHERE a.object_type = 'purchase_order' ORDER BY a.occurred_at DESC LIMIT 6"
```

## 4. Record as sent (buyer@)

1. Back in the buyer's browser, open **PO-N** and refresh. It now reads **Approved**.
2. **Record as sent**: method **Email**, reference `Emailed to orders desk`. The status becomes
   **Sent to supplier**.
3. Point out the **Soon** buttons: **Send by email or WhatsApp** and **Download PDF**. For now
   Medina records how the order was sent; sending it from Medina comes later.
4. Search: type `PO-N` (e.g. `PO-00022`) in the order search. Searching by the number as shown
   works, and so does a supplier name such as `pharma`.

## 5. Receive on a phone (receiving@, phone view)

1. Clerk's browser, in phone view (0.6). Go to the **Warehouse** tile, which opens **Goods receipts**.
   **Expected deliveries** lists PO-N.
2. **Receive**. This opens a three-step stepper (**Items → Review → Post**), with the buttons
   pinned to the bottom of the screen.
3. **Items:**
   - Delivery note: `DN-DEMO-001`. Received on: today. Put away at: **Main warehouse floor**.
   - Batch 1: received `6`, free/bonus `1`, lot `DEMO-LOT-1`, expiry **Sep** / **2028**. If the
     pack shows a full date, tick **Pack shows the day**.
   - Optional mistake on purpose: enter `20` received and press **Review**. The screen refuses
     more than is still to come, before anything is sent. Put it back to `6`.
4. **Review**: one table of what arrived. **Continue** saves a **draft** receipt (e.g.
   `GRN-00010`, called **GRN-N** below). Nothing is lost if the clerk stops here.
5. **Post**: the screen says **Posting adds 700 base units** (7 boxes of 100 tablets) **in
   quarantine**. Press **Post to quarantine**.
6. The receipt page shows **Posted** and *700 base units are in quarantine, waiting for a
   verifier.*
7. Open **Quarantine**. The clerk can see the queue, but has no buttons: *Releasing or holding
   stock needs the verifier role at this branch.*

**Check, stock is on hand but not sellable:**

```powershell
Invoke-MedinaSql "SELECT b.lot_number, l.code AS location, sb.bucket, sb.quantity FROM stock_balances sb JOIN batches b ON b.id = sb.batch_id JOIN locations l ON l.id = sb.location_id WHERE b.lot_number = 'DEMO-LOT-1' ORDER BY sb.bucket"
```

Expect `quarantine | 700`. Also check the receipt, and that a month expiry is stored as the 1st
with month precision:

```powershell
Invoke-MedinaSql "SELECT gr.number, gr.status, l.quantity, l.bonus_quantity, l.lot_number, l.expires_on, l.expiry_precision FROM goods_receipts gr JOIN goods_receipt_lines l ON l.goods_receipt_id = gr.id ORDER BY gr.number DESC LIMIT 2"
```

## 6. Quality release (verifier@)

1. Verifier's browser, Main Warehouse (dev) → **Quality** tile, which opens **Quarantine**.
   **GRN-N** is at the top, at **7 box waiting**.
2. **Hold** → quantity `1`, unit **box**, hold as **Damaged**, reason `Crushed carton`. **Hold**
   stays disabled until a reason is given. Now 6 boxes are waiting.
3. **Release all**. GRN-N leaves the queue.
4. Open GRN-N (Goods receipts → GRN-N): **600 released, 100 held, 0 waiting**. The
   **Quality decisions** list shows who decided each one and why.
5. Open PO-N: **Part received**, 7 of 8 boxes in.

**Check: the stock buckets and who decided:**

```powershell
Invoke-MedinaSql "SELECT b.lot_number, sb.bucket, sb.quantity FROM stock_balances sb JOIN batches b ON b.id = sb.batch_id WHERE b.lot_number = 'DEMO-LOT-1' ORDER BY sb.bucket"
```

Expect `available 600`, `damaged 100` and `quarantine 0`.

```powershell
Invoke-MedinaSql "SELECT gr.number AS grn, qd.outcome, qd.bucket, qd.base_quantity, qd.reason, u.email FROM quality_decisions qd JOIN goods_receipts gr ON gr.id = qd.goods_receipt_id JOIN users u ON u.id = qd.decided_by ORDER BY qd.decided_at DESC LIMIT 4"
```

**Check: the API refuses the clerk too, not just the screen** (expect `403`):

```powershell
$R = (Invoke-MedinaGet receiving "/goods-receipts?limit=1").items[0]
$h = @{ Authorization = "Bearer $(Get-MedinaToken receiving)"; "Idempotency-Key" = [guid]::NewGuid().ToString() }
Invoke-RestMethod -Method Post "$Api/goods-receipts/$($R.id)/lines/1/decisions" -Headers $h -ContentType "application/json" -Body '{"outcome":"release","quantity":1}' -SkipHttpErrorCheck -StatusCodeVariable sc | Out-Null; $sc
```

## 6b. What the receipt did to cost (finance@ or director@)

Since pricing phase 2 (PR #10), posting a receipt also costs it: the order's price becomes a
landed cost per base unit, and the product's weighted-average cost moves. Only `pricing.manage`
and `pricing.approve` holders (finance, director, super admin) see cost (BD-43).

1. As **finance@** (or director@): **Products** → search `Paracetamol 500` → open it → **Pricing**
   tab. It shows **Last receipt cost** (with GRN-N), **Weighted-average cost**, and **Transfer
   price to branches** (main cost + 2%). Costs are per base unit, excluding VAT.
2. As **buyer@** or **receiving@**, open the same product: no cost or margin anywhere.

**Check:**

```powershell
Invoke-MedinaSql "SELECT gr.number AS last_grn, sc.average_cost, sc.last_receipt_cost, sc.last_received_on FROM sku_costs sc JOIN goods_receipts gr ON gr.id = sc.last_goods_receipt_id ORDER BY sc.updated_at DESC LIMIT 3"
```

The top row should name GRN-N. This step is from the code and `TESTING_GUIDE.md` (G6, J); it was
not yet run on this machine after the 7 Dec pull.

## 7. Tests during the demo (short, live)

These show that the rules on screen are also tested in code. Each takes seconds to a minute once
built; run them in terminal 3.

**Frontend: the procurement screens against the mock API** (in `Frontend`, 11 tests):

```powershell
npx vitest run src/features/procurement
```

**Backend: four eyes on receiving and release** (in `Backend`, against real Postgres):

```powershell
$env:AWS_LC_SYS_PREBUILT_NASM = "1"; $env:DATABASE_URL = "postgres://medina:medina_dev_only@localhost:5433/medina_dev"
cargo test -p medina-e2e --test goods_receipts the_verifier_is_never_the_receiver
```

**Backend: the whole story over HTTP**, from a new supplier to stock that telesales can sell:

```powershell
cargo test -p medina-e2e --test walkthrough
```

**Backend: the order lifecycle and approval by a second person:**

```powershell
cargo test -p medina-e2e --test purchase_orders an_order_is_approved_by_a_second_person_and_issued
```

**Backend: transfers and branch cost** (Hassan's, PR #16):

```powershell
cargo test -p medina-e2e --test transfers a_second_person_decides_and_other_branches_never_see_it
```

Also in `transfers.rs`: `a_transfer_is_dispatched_received_short_and_damaged_then_found` and
`a_branch_price_is_checked_on_what_the_branch_paid`. Pricing tests are in `pricing.rs` and
`prices.rs`.

Other good ones, in `tests/e2e/tests/goods_receipts.rs`: `only_one_receipt_takes_the_last_units`
(two clerks posting at once never over-receive), `simultaneous_releases_never_exceed_the_line`
and `an_expired_batch_is_held_not_released`. Run all procurement tests with
`cargo test -p medina-e2e --test purchase_orders --test goods_receipts --test suppliers`.

---

## 7b. Optional: the rest of the platform (Hassan's modules, PRs #9–#18)

Short versions of `docs/testing/TESTING_GUIDE.md` sections B, J, K and L, joined to the story
above: the paracetamol just released at MAIN gets a price and moves to Branch A. Not yet run on
this machine after the 7 Dec pull; rehearse it once.

**7b.1 Products (any user, e.g. auditor@).** Products → search `Para` → open Paracetamol
500 mg: tabs **Stock & batches** (stock per branch and bucket, batches by expiry, including
`DEMO-LOT-1`), **Movements**, **Audit log**. **Products → Batches** shows the 12-month expiry chart.

**7b.2 A selling price (finance@ proposes, director@ approves).**

1. As **finance@**: open the product → **Change price** → wholesale and retail per unit → submit.
   Cost and margin show while typing. A price below the minimum is flagged and needs an override
   reason; a price already in force is refused. The seed gives up to ten products a DEMO price
   (cost plus 30% and 50%); if this product has one, enter a different price.
2. As **director@**: **Products → Price lists** → open the request → **Approve**. The price list
   shows it from its effective date. finance@ can't approve their own request.
3. As **agent.a@** (BR-A): the product shows the selling price, but no cost or margin.

**7b.3 Move stock to Branch A (transfer).**

1. As **head.a@** (working branch BR-A): **Products → Transfers** → **New** → a few boxes of
   paracetamol from MAIN → submit.
2. As **head.main@** or **director@**: **Approve**. head.a@ can't approve their own request.
3. As **warehouse@** (MAIN): **Dispatch** → pick batch `DEMO-LOT-1`. Stock leaves MAIN into
   *in transit*; the price is fixed at dispatch (organization average + 2%). Dispatch is refused
   with `NO_COST` if the product has no cost: use a fresh database (0.2 B).
4. As **head.a@** (BR-A): **Receive**. Stock appears at BR-A. A short receipt shows on the list
   as "unsettled short".
5. As **finance@**: the transfer shows value at main cost, the transfer charge and value at
   transfer price. head.a@ sees no cost.

**Check: the transfer and where the stock is now:**

```powershell
Invoke-MedinaSql "SELECT number, status, updated_at::timestamp(0) FROM transfers ORDER BY number DESC LIMIT 3"
Invoke-MedinaSql "SELECT l.code AS location, sb.bucket, sb.quantity FROM stock_balances sb JOIN batches b ON b.id = sb.batch_id JOIN locations l ON l.id = sb.location_id WHERE b.lot_number = 'DEMO-LOT-1' AND sb.quantity <> 0 ORDER BY l.code, sb.bucket"
```

---

## 7c. Optional: sales and finance, on the seeded data

Nothing here needs to be created live: `dev demo-seed` left a record at every stage. Each row
says who to sign in as, where to click, and what the seed left there. The working branch is
**Main Warehouse (dev)** unless the row says Branch A. Every name ends in "(demo)" and every
order's reference starts with `DEMO`.

**Sales and warehouse**

| Sign in as    | Where                                       | What is there                                                                                                                                         |
| ------------- | ------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `supervisor@` | **Sales Orders → Orders**                   | 19 orders at the main warehouse, at every status: draft, awaiting approval, confirmed, picking, packed, dispatched, delivered and cancelled.            |
| `head.main@`  | **Sales Orders → Awaiting approval**        | One order sold under the list price, with the seller's reason. The head of branch approves or rejects it; the seller cannot.                            |
| `supervisor@` | **Sales Orders → Backorders**               | One order waiting for stock: Ibusynth is still in quarantine at the main warehouse.                                                                    |
| `warehouse@`  | **Warehouse → Board**                       | Two orders to pick, one open pick list, and two orders at the packing check, one of them sent back by the head ("One carton is dented").              |
| `head.main@`  | **Warehouse → Board** → the order to pack   | The packing check. The head packs what `warehouse@` picked; the picker never packs their own work.                                                      |
| `warehouse@`  | **Dispatch & Delivery → Ready to dispatch** | Two packed orders: one waiting for a run, one already on the planned run.                                                                               |
| `warehouse@`  | **Dispatch & Delivery → Delivery runs**     | Four runs: two completed (every stop signed for, with a scan kept), one on the road with two stops, one planned.                                        |
| `agent.a@`    | Branch A: **Sales Orders**, **Telesales**   | Three orders (a draft, one confirmed, one over the customer's credit limit and waiting for `head.a@`), one call that took an order, one callback due the day after loading. |

**Finance** (sign in as `finance@`; `director@` approves)

| Where                                         | What is there                                                                                                                            |
| --------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| **Finance → Invoices**                        | Five issued invoices and one draft.                                                                                                      |
| **Finance → Invoices → Ready to invoice**     | One delivered order (two lines) still waiting for its invoice.                                                                           |
| **Finance → Invoices → Credit notes**         | One posted (a short delivery) and one waiting for the director (damage, raised by `supervisor@`).                                        |
| **Finance → Payments**                        | Four receipts: a bank transfer that paid an invoice in full, an M-Pesa payment for half of one, a cheque, and cash taken at the counter. |
| **Finance → Payments → M-Pesa matching**      | A statement of three lines: one matched to the M-Pesa payment, one from a known customer's phone, one from an unknown phone.             |
| **Finance → Payments → Cheques**              | The cheque, received and not yet banked.                                                                                                 |
| **Finance → Payments → Opening invoices**     | One applied file: three old invoices for **Ngong Road Pharmacy (demo)**, approved by the director.                                       |
| **Finance → Credit control** (Ageing)         | Ngong Road Pharmacy owes the three old invoices; the oldest is 70 days overdue.                                                          |
| **Finance → Credit control → Collections**    | Its collector (`supervisor@`), a promise to pay 20,000 a week after loading, and a note.                                                 |
| **Finance → Credit control → Write-offs**     | A request to write off the oldest invoice, with a letter attached, waiting for the director.                                             |
| **Finance → Statements**                      | Customer statements; one statement run, with Ngong Road's marked as sent by email.                                                       |
| **Finance → Bills**                           | Three supplier bills: one paid, one posted and unpaid, one with a price difference waiting for the director.                             |
| **Finance → Bills → Payment runs**            | One run, proposed by finance, approved by the director and paid from the bank.                                                           |
| **Finance → Month end → Adjustments**         | One manual adjustment (M-Pesa charges) waiting for the director. No month is closed.                                                     |

Two approvals make a good live moment, because a second person has to decide:

1. As **director@**: **Finance → Invoices → Credit notes** → the one waiting for approval →
   **Approve**. It is posted and the invoice's balance drops.
2. As **head.main@**: **Sales Orders → Awaiting approval** → the Westlands order → approve it.
   The order becomes **Confirmed** and joins the warehouse board.

**Check in the terminal: what the seed left, by status:**

```powershell
Invoke-MedinaSql "SELECT status, count(*) FROM sales_orders GROUP BY status ORDER BY 1"
Invoke-MedinaSql "SELECT status, count(*) FROM sales_invoices GROUP BY status ORDER BY 1"
Invoke-MedinaSql "SELECT method, count(*) FROM customer_payments GROUP BY method ORDER BY 1"
```

Expect 22 orders (7 delivered, 2 dispatched, 2 packed, 3 picking, 3 confirmed, 2 awaiting
approval, 2 draft, 1 cancelled), invoices `draft 1` and `issued 5`, and one payment per method.

The data and these counts are checked by the command's own tests (section 7). On 14 Dec each
row above was also confirmed through the API, signed in as the user named, on a database loaded
with `dev demo-seed`. The screens themselves were not walked through in the browser on this
data; rehearse this section once before showing it.

---

## 8. Quick checks (any time, read-only)

**Pending work by who has to act:**

```powershell
Invoke-MedinaSql "SELECT status, count(*) FROM purchase_orders GROUP BY status ORDER BY 1"
```

```powershell
"Director: to approve"; (Invoke-MedinaGet director "/purchase-orders?status=submitted").items | Select-Object number, supplier_name, total | Format-Table
"Verifier: to release"; (Invoke-MedinaGet verifier "/goods-receipts?awaiting_release=true").items | Select-Object number, purchase_order_number, supplier_name | Format-Table
```

**Last orders and receipts:**

```powershell
Invoke-MedinaSql "SELECT po.number, po.status, s.name AS supplier FROM purchase_orders po JOIN suppliers s ON s.id = po.supplier_id ORDER BY po.number DESC LIMIT 5"
Invoke-MedinaSql "SELECT gr.number AS grn, po.number AS po, gr.status, gr.supplier_document FROM goods_receipts gr JOIN purchase_orders po ON po.id = gr.purchase_order_id ORDER BY gr.number DESC LIMIT 5"
```

**The last 10 things anyone did:**

```powershell
Invoke-MedinaSql "SELECT a.occurred_at::timestamp(0), coalesce(u.email, a.actor_label) AS who, a.action, a.object_type FROM audit_events a LEFT JOIN users u ON u.id = a.actor_user_id ORDER BY a.occurred_at DESC LIMIT 10"
```

**Who am I, with roles and branches:**

```powershell
Invoke-MedinaGet verifier "/me" | Select-Object email, display_name, roles, all_branches
```

**Last API errors** (terminal 2 from 0.3 shows them live; this looks back over the last 30 minutes):

```powershell
docker compose logs --no-color --since 30m api worker | Select-String -Pattern ' ERROR | WARN |status: [45]\d\d' -Context 0,2 | Select-Object -Last 5
```

Every error the screen shows comes from a response with a `request_id`. In the browser, open
DevTools → **Network**, click the failed request and read its response. Then search the log for
that id:

```powershell
docker compose logs --no-color api | Select-String -Pattern "<request_id>" -Context 3,0
```

## 9. If something goes wrong

| What you see                                                                             | Likely cause                                                                                   | Fix                                                                                                             |
| ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| The page says **Loading…** forever, or requests return `502`/`504` in Network | The API container is down or still starting                                                    | `docker compose ps -a`; `docker compose logs api`; `docker compose up -d`                                 |
| `docker compose up` says port `5173` or `8081` is already allocated                | A local `npm run dev` or `cargo run -p medina-api` is still running                        | `Ctrl+C` it (or `Get-NetTCPConnection -LocalPort 5173 \| Select-Object OwningProcess`), then `up -d` again |
| `cli` shows `Exited (1)`, and `api`/`worker` don't start                         | A migration failed                                                                             | `docker compose logs cli`                                                                                     |
| A pulled backend change doesn't show                                                     | The image was not rebuilt                                                                      | `docker compose up -d --build`                                                                                |
| `/health/ready` returns `503` with pending migrations                                | The database is behind                                                                         | `docker compose up -d` (the `cli` service applies them)                                                     |
| Sign-in loops, or `401` on every request                                               | Keycloak down, or opened via `127.0.0.1` instead of `localhost`                            | `docker compose ps -a`; use `http://localhost:5173`                                                         |
| `ACCOUNT_NOT_PROVISIONED`                                                              | The Medina database has no users (fresh database without the seed)                             | `docker compose run --rm cli medina dev demo-seed` (or `dev seed`)                                          |
| `dev demo-seed` seems stuck after `dev seed complete`                                | It is submitting and approving about 2,700 records, silently                                   | Wait about 4 minutes; don't `Ctrl+C`                                                                          |
| Sales, warehouse or finance screens are empty                                            | The database was loaded with `dev seed` or `dev demo-data` only                            | `docker compose run --rm cli medina dev demo-seed`                                                          |
| `dev demo-seed` stops with "… has no sale unit or no cost"                             | The stock came from receipts posted before costing existed (6 Dec)                             | Reload the data (0.2 B)                                                                                         |
| An order **Awaiting approval** says its stock hold has expired                           | A hold lasts four hours                                                                        | Run `dev demo-seed` again: it holds the stock afresh                                                          |
| **No access to Procurement**                                                       | Wrong user for that screen                                                                     | Use the user from the table at the top                                                                          |
| Goods receipts or Quarantine shows nothing                                               | The working branch is Branch A                                                                 | Switch the branch (top bar) to Main Warehouse (dev)                                                             |
| The order form offers no items                                                           | The supplier has no items set up                                                               | Use Demo Pharma Distributors (demo), or add the item on the supplier page first                                 |
| `medina-api.exe` locked when rebuilding with `cargo`                                 | A local API is still running (not the Docker one)                                              | `Ctrl+C` it first                                                                                             |
| `cargo test` says `DATABASE_URL must be set`                                         | Missing environment variable                                                                   | Set `$env:DATABASE_URL` as in section 7                                                                       |
| `steward@` can't sign in                                                               | The steward role and users were removed (PR #17)                                               | Use `buyer@` to draft and `head.main@` to approve catalogue records                                         |
| The Pricing tab shows no cost, or transfer dispatch says `NO_COST`                     | You lack a pricing role, or the stock came from receipts posted before costing existed (6 Dec) | Sign in as finance@/director@; or reload the data (0.2 B)                                                       |
| After a pull, screens fail or `/health/ready` is `503`                               | New migrations not applied, or the backend image is old                                        | `docker compose up -d --build`, then `docker compose run --rm cli medina dev demo-seed` (0.1, 0.2 A)        |

## Known gaps to mention if asked

- **Planning** and **Requests**, sending orders by email or WhatsApp, PDF orders and photos at
  receiving are shown as **Soon**. They are visible so the direction is clear, but they can't be
  clicked.
- The `quality_officer` role can release stock but can't read the receipt list yet, so the
  receiving verifier runs the demo.
- The demo data includes some controlled painkillers (e.g. tramadol, morphine). Stick to
  paracetamol on screen.
- All packs, prices and stock are demo values. The client's real export replaces them.
- The seeded customers, selling prices, orders, invoices, payments and bills are demo values
  too. Selling prices are simply cost plus 30% (wholesale) and 50% (retail).
- The seed does not load a bounced cheque, a VAT return or a closed month. Orders at Branch A
  stop before picking, because no dev user is a warehouse operator there.

## After the demo

- `Ctrl+C` the error watch (terminal 2), then stop the stack with `docker compose down`. The
  data stays. Never add `-v` unless you want to lose the database and Keycloak users.
- The demo orders stay in `medina_dev`. Reset with 0.2 before the next run if you want clean
  numbers. Anything approved or changed in section 7c stays changed: `dev demo-seed` only adds
  what is missing, it does not put a record back to its seeded stage.
