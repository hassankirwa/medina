# Medina: developer testing guide (state of `main`, 16 Dec 2026)

How to run Medina on your machine, who to sign in as, what is built, what changed recently,
and a click-by-click test for each feature.

Everything here is **local development data**: synthetic users, branches, suppliers and
products. No real stock, staff or customers. The passwords below work only against the
local Keycloak started by Docker.

---

**Known problems (16 Dec 2026).** Steps they block are marked ⚠ below. Remove each note when
its fix is merged.

| Problem | Where | Until it is fixed |
|---|---|---|
| ⚠1 Every supplier bill and payment run page crashes with "Something went wrong! Invalid time value" on the full stack. The API sends their dates in the wrong format. | Finance → Bills → open a bill; → Payment runs → open a run. Journal entries open, but show a garbled *Posted by* time. | Test these pages in mock mode only. The lists work. |
| ⚠2 Saving or importing a customer **without a KRA PIN** fails with "internal error" when it shares a phone or name with a customer who has one. | Customers → New customer; Customers → Import | Give the new customer a KRA PIN. |

---

## 1. Two ways to run it

### A. Mock mode: web app only, no backend (fastest)

```bash
cd Frontend
npm install
npm run dev:mock            # http://localhost:5173 → pick a persona, no password
```

The API is mocked in the browser (MSW). Good for UI work and design review. Data resets
on reload. Personas use the design's sample sites (Nairobi HQ, Mombasa, Kisumu).

### B. Full stack: Postgres, Keycloak, Rust API, worker, web app

Prerequisites: Docker, [rustup](https://rustup.rs), Node 22.13 or newer.

```bash
# 1. Postgres (:5433) + Keycloak (:8180) + Mailpit (SMTP :1025, web :8025)
cd Backend
cp .env.example .env        # first time only; the binaries read .env themselves
docker compose -f deploy/compose.dev.yml up -d --wait

# 2. Migrations + seed data (safe to re-run; it never duplicates anything)
cargo run -p medina-cli -- migrate run
cargo run -p medina-cli -- dev seed

# 3. API and worker (two terminals, both from Backend/)
cargo run -p medina-api     # http://127.0.0.1:8080
cargo run -p medina-worker  # runs the import steps; needed for the Import tabs

# 4. Web app (from Frontend/)
npm install
npm run dev                 # http://localhost:5173, proxies /api to the API
```

> Keycloak only accepts sign-ins from **http://localhost:5173**. If you run the web app on
> another port, sign-in fails with a redirect error. If another project holds 5173, add your port
> in the Keycloak admin console (realm `medina` → Clients → `medina-web` → redirect URIs, web
> origins and post-logout URIs). If 8080 is taken too, start the API with
> `API_BIND_ADDR=127.0.0.1:8081` and the web app with
> `MEDINA_API_URL=http://127.0.0.1:8081 npm run dev`.

**Sales and finance data (needed for tests P to S):**

```bash
cargo run -p medina-cli -- dev demo-seed --no-catalogue
```

It runs `dev seed`, then adds selling prices, customers, orders at every stage, delivery runs,
invoices, payments and supplier bills (section 6). It needs no confidential file, and re-running
it changes nothing.

**Starting clean** (recommended if your database or Keycloak is older than 7 Dec):

```bash
cd Backend
docker compose -f deploy/compose.dev.yml down -v   # wipes Postgres AND Keycloak data
docker compose -f deploy/compose.dev.yml up -d --wait
cargo run -p medina-cli -- migrate run
cargo run -p medina-cli -- dev seed
```

Keycloak imports its users only when its volume is new, so an old volume will not have
`finance@` and will still have the removed `steward@` users. If you can't wipe, see
[local-development runbook](../../Backend/docs/runbooks/local-development.md),
"New dev users after a realm change".

**Real product list (optional):** `cargo run -p medina-cli -- dev demo-data --catalogue <file>`
loads the client's real product list with demo packs, prices and stock; `dev demo-seed` without
`--no-catalogue` does that and the sales and finance data together. The file is
confidential and **not in the repo**, so ask the team for it. Never commit it.

---

## 2. Where things run

| What | URL | Notes |
|---|---|---|
| **Web app** | **http://localhost:5173** | |
| API | http://127.0.0.1:8080 (also at `localhost:5173/api`) | Health: `/health/ready` |
| API spec (OpenAPI JSON) | http://127.0.0.1:8080/api-docs/openapi.json | Also in `Backend/docs/api/openapi.json` |
| Keycloak (sign-in) | http://localhost:8180 | Admin console `/admin`: `admin` / `admin_dev_only` |
| Postgres | `localhost:5433`, db `medina_dev` | User `medina` / `medina_dev_only` |
| Worker | no URL | Runs catalogue and price list import steps |
| Mailpit (catches every email the API sends) | http://localhost:8025 | SMTP on `localhost:1025`; nothing leaves your machine |

---

## 3. Users and passwords (full stack)

**Every user's password is `medina-dev-password`.**

Use a **separate private/incognito window per user**, or sign out between users. Otherwise
Keycloak signs you straight back in as the previous person.

| Email | Role(s) | Branches | Use it to test |
|---|---|---|---|
| `admin@medina.test` | System admin + super admin | All | Every module. Never approves their own work |
| `admin2@medina.test` | System admin + super admin | All | Second admin: approves what `admin@` made |
| `buyer@medina.test` | Procurement officer | MAIN, BR-A | Suppliers, purchase orders; drafts catalogue records, stages imports |
| `warehouse@medina.test` | Warehouse operator | MAIN | Picks, dispatches and records deliveries; stock and batches; counts stock; drafts catalogue records; dispatches transfers |
| `head.main@medina.test` | Head of branch (branch manager) | MAIN | Checks the packing; approves order exceptions, catalogue records, imports and transfers; stock adjustments; takes counter payments |
| `warehouse.a@medina.test` | Warehouse operator | BR-A | Picks and dispatches at Branch A; `head.a@` does the packing check, never the picker |
| `head.a@medina.test` | Head of branch (branch manager) | BR-A | Same as above for BR-A; requests and receives transfers |
| `director@medina.test` | Director | All | Approves purchase orders, price changes, credit limits, agreements, credit notes, write-offs, bills and adjustments; sees cost |
| `finance@medina.test` | Finance officer | All | Invoices, payments, statements, credit control, bills, month end; pricing settings and price changes; sees cost |
| `receiving@medina.test` | Receiving clerk | MAIN, BR-A | Records and posts goods receipts |
| `verifier@medina.test` | Receiving verifier | MAIN, BR-A | Releases or holds quarantined stock |
| `auditor@medina.test` | Auditor | All | Read-only everywhere, including history and cost |
| `agent.a@medina.test` | Telesales agent | BR-A | Call desk, callbacks, orders, customers, collections; never sees cost |
| `supervisor@medina.test` | Sales supervisor | All | Orders at every branch, backorders, price overrides, credit notes for damage |
| `branch.b@medina.test` | Branch operator | BR-B | Sees BR-B only (no stock there) |
| `outsider@medina.test` | *(none, Keycloak only)* | none | Should land on **"Your account isn't set up yet"** |

Branches: **MAIN** (Nairobi, the main warehouse), **BR-A** (Kakamega), **BR-B** (Mombasa), and eight
more with no stock or staff: Malindi, Migori, Nakuru, Nandi, Narok, Bomet, Kericho, Garissa. This guide
still says Main Warehouse, Branch A and Branch B in places: they are the same branches.
People with more than one branch work in one at a time: switch the **working branch** in
the app bar. Receiving, quarantine, adjustments and transfers follow the working branch.

**Maker-checker everywhere:** whoever made or submitted a document can never approve it.
The Approve button is disabled with the reason. Test approvals with a second user.

The full permission matrix is generated from the database:
[Backend/docs/access_model.md](../../Backend/docs/access_model.md).

---

## 4. What changed recently

### Product search on purchase orders (18 Dec)

- Procurement → New order (and Edit on a draft): each **Item** is a search box. Type part of the
  name, the `SKU-…` code or the supplier's own code, then pick with the mouse, or the arrow keys
  and Enter.
- Only the chosen supplier's items are listed, and now all of them, not just the first 200.
- Zeros in a code don't matter: `sku-23` finds SKU-000023.
- When this supplier doesn't sell it, the list says who does, with **Switch supplier** (new orders
  only). Items already chosen are removed, after a question. Try DEMO-SUP-01 and `sku-23`.
- The API changed: rebuild it (`docker compose up -d --build`).

### Eleven branches (17 Dec)

- Run `dev seed` (or `dev demo-seed`) once. As `admin@`, the branch switcher lists eleven branches.
- Branch A is now Kakamega (it was Kisumu); its code is still BR-A. On an existing database its
  store is still called "Kisumu store" or "Branch A store".

### Payment run and bill times, growing note boxes, branch names (16 Dec)

- Finance → Bills → Payment runs: a run opens (it failed with "date value is not finite"), and
  so do supplier bills and journal entries, with their dates and times.
- Every note box grows as you type, then scrolls.
- The dev branches are named after towns instead of Main, A and B; their codes are unchanged. Run
  `dev seed` (or `dev demo-seed`) once to rename them on an existing database.

### Order totals, readable history, Branch A picking (16 Dec, PR #32)

- An order's review, page and printout show Subtotal, VAT and **Total incl. VAT**, matching the
  credit check and the invoice. Lists stay "excl. VAT".
- Event history names each stock reservation step in words.
- New user `warehouse.a@`: Branch A can pick and dispatch its own sales, and `head.a@` checks
  the packing. Heads of branch now see the **Warehouse** tile.

### Sales is one module (15 Dec, PR #28)

Telesales and Sales Orders were merged. **Sales** has the tabs My call desk, Sales orders,
Callbacks, Call history, Backorders and Customers, shown by role. Incoming calls are simulated
with **Log incoming call**.

### Inventory is its own module (15 Dec)

Stock moved out of Products. **Products** is what we sell (catalogue, prices); **Inventory** is
how much we hold and where; **Warehouse** stays the floor work (pick, pack, receive).

| Screen | Was | Now |
|---|---|---|
| Batches & expiry, Lookup, Stock adjustments, Transfers, Stock take | Products tabs | **Inventory** tabs |
| Product stock by branch, batches, movements | Product detail tabs | **Inventory → product** (`/inventory/p/:id`); the product page keeps a stock card |
| Overview, Stock on hand, Movements | — | **New** in Inventory |

Old `/products/...` stock links redirect. Stock take is built (next section).

### Stock take (15 Dec)

**Inventory → Stock take** replaces its placeholder (plan `plans/pending/stock-take.md`,
ADR 0018). Counters count blind on a phone or computer; a second person reviews and approves.
Approval posts the differences as `count` postings and one Stock journal entry. Movements has a
*Stock count* kind; My Tasks lists counts waiting for review.

### The catalogue steward role is gone (BD-46, PR #17, 7 Dec)

Medina runs on its own roles, so the separate `catalogue_steward` role was removed and its
work given to existing roles:

| Work | Was | Now |
|---|---|---|
| Draft catalogue records, stage CSV imports (`catalogue.draft`, `imports.stage`) | Catalogue steward | **Procurement officer, warehouse operator, head of branch** (and super admin) |
| Approve catalogue records and imports (`catalogue.approve`, `imports.approve`) | Catalogue steward | **Head of branch** (and super admin) |

- Users `steward@` and `steward2@` no longer exist (seed and Keycloak realm).
- `admin2@` is now a super admin like `admin@`, so the two admins can check each other.
- In the seeded walkthrough, `buyer@` drafts the catalogue and `head.main@` approves it.
- Existing databases: migration `20261210000001_remove_catalogue_steward.sql` moves anyone who
  held the steward role. System admins become super admin; everyone else becomes procurement
  officer. Nobody silently gains approval rights.
- Catalogue approval is organization-wide: the head of **any** branch can approve.
- Decision record: BD-46 in
  [BUSINESS_DECISIONS.md](../../Backend/docs/BUSINESS_DECISIONS.md) (supersedes BD-38).

### Purchase orders: main warehouse only, documents, PDF, email and WhatsApp (15 Dec)

- **Only the main warehouse buys from suppliers** (BD-60). The order form delivers to the
  main warehouse only; branches are supplied by transfer from it. A new order for any other
  site is refused ("purchase orders are raised by the main warehouse; branches are supplied
  by transfer"). Orders made before this stay as they are and can still be received.
- The seed follows it: every purchase order is at MAIN, and BR-A's stock arrives by a transfer
  from MAIN (section 6). Reseed an older database to see this.
- **Purchase order documents** (BD-61), from *approved* onward (approved, issued, partly
  received, received, closed): **View document** (A4 screen, Print), **Download PDF**
  (`PO-<number>.pdf`), **WhatsApp** (opens a `wa.me` chat with the supplier contact and a
  ready message; attach the downloaded PDF by hand) and **Email** (Medina sends the email
  with the PDF attached). Kenyan local numbers such as `0711 222 333` become `254711222333`
  in the WhatsApp link.
- **Sending never changes the order.** Staff still click **Record as sent** (method now
  includes *WhatsApp*). Each email, sent or failed, is listed under **Emails** on the order.
- **Settings → Documents** (new): logo, address, phone, email, website, **brand colour** and
  **watermark**, with a live preview. Proposed by one person (`finance.manage`) and approved by
  another (`finance.approve`), as before. It replaces Finance → Settings → Document details,
  which now opens it. Purchase order and invoice PDFs and screens use the logo, colour and
  watermark; plain invoices (BD-58) stay plain.
- Full stack: `deploy/compose.dev.yml` now also starts **Mailpit**, and `.env.example` points
  the API at it (`SMTP_HOST=localhost`, `SMTP_PORT=1025`, `SMTP_TLS=none`, `MAIL_FROM`).
  Copy those lines into an older `.env`, or email stays switched off.

### Other changes merged since 5 Dec

| PR | What |
|---|---|
| #9 | Products phase 1: product profiles, new product, batches, stock adjustments, reorder rules; super admin role (BD-40) |
| #10, #11, #13 | Pricing: landed cost and moving average cost, governed pricing settings (finance proposes, director approves), price change requests, price lists |
| #12 | Modules fill the window (app bar + tabs) |
| #14 | Branch price lists: a branch's own price wins over the organization price (BD-44) |
| #15 | Price list import and export, Excel and CSV (BD-45) |
| #16 | Stock transfers MAIN → branch: request, approve, dispatch, receive, with transfer pricing |
| #17 | Catalogue steward role removed (above) |
| #27 | Inventory module (above) |
| #28 | Unified Sales (above) |
| #29, #30 | Purchase order documents; Medina Remedies' real address and contacts |
| #31 | Stock take (above) |
| #32 | Order totals with VAT, Branch A picking (above) |

Day-by-day detail: [Backend/docs/IMPLEMENTATION_STATUS.md](../../Backend/docs/IMPLEMENTATION_STATUS.md).

---

## 5. What is built

| Area | Screens |
|---|---|
| Sign-in, sign-out, session expiry, account not set up / suspended | `/sign-in`, `/signed-out`, `/session-expired`, `/account/*` |
| Workspace: module tiles by role, branch selection | `/workspace`, `/select-branch` |
| **Products → Browse**: search, product detail (stock card links to Inventory), SKUs, history | `/products`, `/products/p/:id` |
| **Products → New / edit product** | `/products/new`, `/products/p/:id/edit` |
| **Products → Catalogue**: record types, draft, submit, edit, retire | `/products/catalogue` |
| **Products → Review**: approve or return others' submissions | `/products/review` |
| **Products → Import**: CSV product list, dosage-form mappings | `/products/import` |
| **Products → Price lists**: price lists, change requests, pricing settings, import/export | `/products/price-lists`, `/products/price-lists/settings`, `/products/price-lists/import` |
| **Inventory → Overview**: stock figures, needs attention, transfers, latest movements, ledger check | `/inventory` |
| **Inventory → Stock on hand**: every product's stock, filters by status, branch, category | `/inventory/stock`, `/inventory/p/:id` |
| **Inventory → Batches & expiry**, **Lookup** (phone) | `/inventory/batches`, `/inventory/lookup` |
| **Inventory → Movements**: every posting at a branch, filters, posting detail, reversal | `/inventory/movements` |
| **Inventory → Adjustments** | `/inventory/p/:id/adjust`, `/inventory/adjustments` |
| **Inventory → Transfers**: MAIN → branch | `/inventory/transfers` |
| **Inventory → Stock take**: start a count, count sheet (scan or type a lot), review, recount, approve, variance report | `/inventory/stock-take`, `/inventory/stock-take/new`, `/inventory/stock-take/:id` |
| Old `/products/batches`, `/products/lookup`, `/products/adjustments`, `/products/transfers…` links | Redirect to the Inventory screens |
| **Procurement**: purchase orders, goods receipts, suppliers, quarantine | `/procurement/...` |
| **Sales**: call desk, orders (entry, review, approval, print), callbacks, call history, backorders | `/sales`, `/sales/orders`, `/sales/backorders`, `/telesales/...` |
| **Customers**: list, customer page, import, price agreements, credit control and limit requests | `/customers`, `/customers/agreements`, `/customers/credit`, `/customers/import` |
| **Warehouse**: board, pick lists, packing check, delivery note | `/warehouse`, `/warehouse/pick-lists/:id`, `/warehouse/orders/:id/pack` |
| **Dispatch & Delivery**: ready orders, delivery runs, outcomes and signed notes | `/dispatch`, `/dispatch/runs` |
| **Finance**: invoices, credit notes, payments and matching, statements, credit control, bills (⚠1), month end, journals, settings | `/finance/...` |
| **My Tasks**: everything waiting for you: approvals to decide, and work to do (transfers to dispatch, orders to pick, pack and send out, deliveries expected) | `/tasks` |
| **Settings → Documents** | `/settings/documents` |
| Planning, Reports, User administration, Audit trail, Quality (beyond quarantine) | Placeholder "planned" page |

---

## 6. Seeded data (`dev seed`)

- **Catalogue (approved):** Synthamox 500 mg capsule, Paratestamol 500 mg tablet,
  Ibusynth 200 mg tablet, Synthetic Syringe 5 ml. Manufacturers: Synthetic Pharma Ltd (dev),
  Testwell Devices Ltd (dev).
- **Suppliers:** SYN-SUP-01 *Synthetic Supplies Ltd (dev)*, SYN-SUP-02 *Testwell Distributors (dev)*.
- **Purchase orders** (numbers are in creation order on a fresh database):

  | PO | Status | Supplier | Branch | Good for testing |
  |---|---|---|---|---|
  | 1 | received | SYN-SUP-01 | MAIN | View; close |
  | 2 | received | SYN-SUP-01 | MAIN | View; its goods went on to BR-A by transfer |
  | 3 | partly received | SYN-SUP-02 | MAIN | Receive the rest |
  | 4 | issued | SYN-SUP-02 | MAIN | Record a goods receipt |
  | 5 | submitted | SYN-SUP-01 | MAIN | Director approves or returns |
  | 6 | draft | SYN-SUP-02 | MAIN | Buyer edits and submits |

  Every order is at MAIN: only the main warehouse buys from suppliers (BD-60). Orders 1–4
  are approved onward, so they have a document, PDF, Email and WhatsApp (test N).
- **Stock:** MAIN has Paratestamol 2,900 available + 100 damaged, Synthamox 2,000,
  Syringes 500, and **Ibusynth 3,000 in quarantine** (waiting for release). BR-A has
  Ibusynth 400, Synthamox 500, Syringes 100, sent from MAIN by one transfer
  (requested by `head.a@`, approved by `head.main@`, dispatched by `warehouse@`, received by
  `head.a@`). BR-B has none.
- **Cost:** every received line is costed, so each SKU has an average cost.
- **Pricing settings:** in force (finance proposed, director approved).
- **Document details** (Settings → Documents): in force, proposed by `admin@` and approved by
  `admin2@`: the Medina logo, Medina Remedies' address (Along ICD Road, opposite Hifadhi House, Nairobi), phones +254 724 553 242 / +254 735 409 421, info@medinaremedies.co.ke, brand colour
  `#3957a6` and the watermark on.
- **Customers:** Coast Care Pharmacy (Branch A, KES 5,200 under its limit), Lakeview Chemists (on hold), Uhuru
  Clinic, Jamii Dispensary (blocked), Cash walk-in; a limit request and a price agreement waiting.
- **Not in `dev seed`:** selling prices, orders, invoices. Create prices in tests J–K, or run
  `dev demo-seed`.

### What `dev demo-seed` adds

Names end in "(demo)". Record numbers below are those of a **fresh database**.

| Area | Records |
|---|---|
| Selling prices | The four products, wholesale and retail |
| Customers | Westlands Pharmacy, Eastleigh Medical Centre, Kilimani Chemist, Nyali Health Clinic (Branch A), Ngong Road Pharmacy (on hold: 70 days overdue) |
| Orders | 22. MAIN: SO-00001 to SO-00019, at every stage. Branch A: SO-00020 draft, SO-00021 awaiting approval, SO-00022 confirmed |
| Warehouse | 2 orders to pick, 1 being picked, 2 to pack (1 of them sent back), 2 ready |
| Delivery runs | DR-00001 and DR-00002 completed, DR-00003 on the road, DR-00004 planned |
| Invoices | 5 issued and 1 draft; SO-00007 is delivered and not invoiced |
| Payments | RCP-2026-00001 to 00004: bank, M-Pesa, cheque, counter cash; 3 M-Pesa statement lines |
| Waiting for the director | Credit note, write-off, supplier bill, manual adjustment |

---

## 7. Test scripts, one feature at a time

"Expect" is what a pass looks like.

### A. Sign-in and access

- [ ] Open http://localhost:5173 → you are sent to the Medina sign-in page (Keycloak).
- [ ] Sign in as `outsider@` → **expect** "Your account isn't set up yet".
- [ ] Sign in as `buyer@` → **expect** Products and Procurement tiles, and a working-branch
      choice between MAIN and BR-A.
- [ ] Sign in as `agent.a@` → **expect** Sales, Customers, Products, Inventory and Finance tiles;
      Sales opens the call desk, and Finance shows only Collections.
- [ ] Sign out → **expect** the signed-out page; Back does not show app data.
- [ ] Wrong password → Keycloak error, no entry to the app.

### B. Products: browse (any user, e.g. `auditor@`)

- [ ] Products → search "Para" → **expect** Paratestamol 500 mg tablet as you type.
- [ ] Open it → **expect** SKUs, stock per branch and bucket (available / damaged),
      batches, and history.
- [ ] As `branch.b@` → **expect** stock limited to BR-B (empty).
- [ ] As `auditor@` → **expect** no Catalogue / Review / Import actions (read only).
- [ ] As `agent.a@` → **expect** no cost or margin anywhere. As `finance@` → cost shows.

### C. Catalogue: draft → submit → approve

1. As **`buyer@`**: Products → **Catalogue** → pick *Ingredients* → **New** → fill in →
   save as draft. [ ] **Expect** status *draft*.
2. [ ] Edit the draft → saved. [ ] **Submit** → status *in review*.
3. [ ] Still as `buyer@`, open **Review** → **Approve is disabled** with the reason.
4. As **`head.main@`** → **Review** → [ ] **Approve** → *approved*, now in Browse and pickers;
   or [ ] **Return** with a comment → `buyer@` sees it as a draft with the comment.
5. [ ] Repeat as `warehouse@` (drafts) and `head.a@` (approves). Approval works from any branch.
6. [ ] Repeat for other record types: Manufacturers, Brands, Formulations, Products, SKUs,
       Units, Barcodes, Aliases.
7. [ ] **Retire** an approved record → it leaves the active lists.
8. [ ] Save with required fields empty, or strength `abc` → field errors.
9. [ ] Copy a filtered URL (`/products/catalogue?collection=skus&status=draft`) into a new
       tab → same view.
10. [ ] As `director@` or `auditor@` → no draft or approve actions.

### D. Catalogue import (worker must be running)

Use [sample-import.csv](sample-import.csv) (synthetic rows).

1. As **`buyer@`** → Products → **Import** → upload the CSV.
   [ ] **Expect** a run that is staged, then parsed by the worker (progress updates by itself).
2. [ ] Unknown dosage form ("caps") → **Mappings** → propose "caps" → capsule.
3. [ ] As **`head.main@`** → approve the mapping (the proposer cannot).
4. [ ] Continue the run → drafts created → submit for review.
5. [ ] As **`head.main@`** → approve → products appear in Browse.
6. [ ] Upload a CSV missing a required column → clear "missing columns" error.

### E. Suppliers (`buyer@`)

- [ ] Procurement → **Suppliers** → SYN-SUP-01 → contacts and supplier items show.
- [ ] Create a supplier with a contact; search finds it as you type.
- [ ] Add a supplier item (link one of our SKUs to the supplier's code).
- [ ] As `auditor@` → visible, read only.

### F. Purchase orders

1. As **`buyer@`** (MAIN) → Procurement → **New order** → supplier, lines, quantity, unit
   price → save draft. [ ] Decimals kept exactly. [ ] **Deliver to** shows Main Warehouse
   only, with the note that branches are supplied by transfer; there is no branch to pick.
   [ ] **Item**: typing part of a name or code narrows the list; a word no item has says so,
   and **Switch supplier** moves the order to one that sells it.
2. [ ] Edit PO **6** (draft, MAIN) → **Submit**.
3. As **`director@`** → PO **5** → [ ] **Approve**; on another submitted order
   [ ] **Return** with a comment → buyer sees it as draft with the comment.
4. [ ] As `buyer@` → **Issue** the approved order (method + reference) → *issued*.
5. [ ] **Cancel** an order not yet received, with a reason.
6. [ ] **Close** PO **1** → *closed*.
7. [ ] `buyer@` has no Approve; `director@` has no New order.
8. [ ] Filter the list, reload → filters stay (they live in the URL).

### G. Goods receiving (`receiving@`)

1. Working branch **MAIN** → Procurement → **Goods receipts** → **New receipt** → PO **4**.
   [ ] Quantities, batch number, expiry per line, delivery-note number → save draft.
2. [ ] **Post** → *posted*; PO 4 becomes *received* or *partly received*.
3. [ ] Receive the rest of PO **3** → *received*.
4. [ ] Receive more than ordered → clear error.
5. [ ] Switch to **BR-A** → MAIN orders are not offered.
6. [ ] As `finance@`, open the receipt → landed cost per line shows. As `buyer@` → no cost.

### H. Quarantine (`verifier@`)

1. MAIN → Procurement → **Quarantine** → [ ] Ibusynth 200 mg (3,000) waiting, plus what you received.
2. [ ] **Release** a batch → *available* on the product's stock view.
3. [ ] **Hold** a batch with a reason → stays out of available stock.
4. [ ] As `receiving@` → no Release button.

### I. Stock adjustments (`head.main@`, working branch MAIN)

- [ ] Product → **Adjust stock** → quantity and reason → posted; stock and history update.
- [ ] Inventory → **Adjustments** lists it; Inventory → **Movements** shows it, and its drawer
  offers **Reverse**.
- [ ] As `buyer@` → no Adjust action.

### J. Pricing settings and price changes

1. As **`finance@`** → Products → **Price lists** → **Settings** → [ ] settings in force show.
   Propose a change → as **`director@`** approve it. [ ] `finance@` cannot approve their own.
2. As **`finance@`** → open Synthamox → **Change price** → wholesale and retail prices per
   unit → submit. [ ] Cost and margin show while you type.
3. [ ] Enter a price below the minimum → flagged; it needs an override reason.
4. [ ] Enter the price already in force → refused ("no change").
5. As **`director@`** → open the request → [ ] **Approve** → price list shows the new price
   from its effective date. [ ] Or **Reject** with a comment.
6. [ ] As `agent.a@` → the product shows the selling price but no cost or margin.

### K. Branch prices, import and export (`finance@`)

1. [ ] Create a price change on the **BR-A** list for a product that has an organization
   price → after approval, BR-A shows its own price; BR-B still shows the organization price.
2. [ ] Price lists → **Export** (Excel and CSV) → amounts exact, cost columns present for
   finance only.
3. [ ] Download the **template**, change a few prices, **Import** → preview flags errors
   and below-minimum rows → submit → director approves.
4. [ ] As `agent.a@` (BR-A) → export of the BR-A list has **no cost columns**; no import or
   change actions. `auditor@` has no pricing rights, so no export.

### L. Transfers MAIN → BR-A

1. As **`head.a@`** (working branch BR-A) → Inventory → **Transfers** → **New** → lines from MAIN
   → submit. [ ] Status *submitted*, step track shows the route.
2. As **`head.main@`** or **`director@`** → [ ] **Approve** (or Reject with a reason).
   [ ] `head.a@` cannot approve their own request.
3. As **`warehouse@`** (MAIN) → [ ] **Dispatch**: pick batches → stock leaves MAIN into
   *in transit*; prices are fixed at dispatch.
4. As **`head.a@`** (BR-A) → [ ] **Receive** → stock appears at BR-A. Try a short receipt
   → the shortage shows on the list ("unsettled short" filter).
5. [ ] As `finance@` → transfer shows value at main cost, internal transfer charge and value
   at transfer price. As `head.a@` → no cost.

### L2. Inventory module (`head.main@`, then `director@`)

1. Workspace → **Inventory** → [ ] the overview opens (not a "planned" page): figure cards,
   *Needs attention*, *Transfers*, *Latest movements*, *Ledger check* (each branch *Balanced*).
2. [ ] Click **Below reorder level** → *Stock on hand* opens filtered to that status.
3. [ ] Stock on hand → click a product → its stock by branch, batches in pick order and movements.
4. [ ] **Movements** → filter *Kind: Adjustment* and a date range → the URL keeps the filters;
   open a posting → lines show; an adjustment not yet reversed offers **Reverse** (head only).
5. [ ] **Products** shows only Products, Price lists, Categories & units (no stock tabs); the
   product page's *Stock* card links to Inventory.
6. [ ] Open an old link such as `/products/batches` → lands on `/inventory/batches`.
7. [ ] At a phone width (375 px): tables turn into cards, nothing scrolls sideways. At 1920 px
   the tables use the full width.

### L3. Stock take (`warehouse@` counts, `head.main@` or `director@` reviews)

Who does what: `warehouse@` counts (sees no expected quantities); `head.main@` counts and
reviews at MAIN; `director@` reviews everywhere and sees values at cost. Whoever counted a line
or submitted a count can never send it back or approve it.

1. As **`head.main@`** → Inventory → **Stock take** → **Start count**. [ ] *Freeze* is ticked
   and says what it blocks. Choose **Part of the branch** → one location → **Start count**.
   [ ] The count opens with its number (`SC-MAIN-…`), *0 of N lines counted*, and a blue
   *frozen* note.
2. [ ] Start another count over the same location → refused: "already in another open count".
3. As **`warehouse@`** → open the count. [ ] No *Expected* figures anywhere.
   [ ] *Submit for review* is greyed out and says how many lines still need a count.
4. [ ] Type (or scan) a lot number from the sheet and press Enter → its line opens. Enter a
   quantity, pick a unit (e.g. *box*), **Save count** → the next line opens by itself.
5. [ ] Press **None found** on a line → it shows *None found*.
6. [ ] Type a lot that is not on the sheet → "not on this sheet" → **Add as found stock** →
   product, expiry, quantity → the line appears as *Found*.
7. [ ] Count every line → **Submit for review** → "A reviewer now checks the differences".
8. As **`head.main@`** → open the count (or from **My Tasks**). [ ] Expected, counted and
   difference per line; differences first. [ ] Filters *Differences only*, *Moved since
   counted*, *Short of reserved stock* work. [ ] **History** shows each count of a line.
9. [ ] Tick a line → **Send for recount** → the count goes back to *Counting*.
10. As **`warehouse@`** → recount that line. [ ] A yellow note: "You counted this line last
    time". Submit again.
11. As **`head.main@`** → [ ] the line shows *Recounted by the same person*. **Approve and
    post** without a reason → asks for one. Give one reason for all (or per line) → *Posted*.
12. [ ] **See the stock movements** → Movements filtered to *Stock count*, the posting links
    back to the count. The count stays readable as a variance report with the reasons.
13. [ ] As `warehouse@`, try to approve your own count → no approve button; as a reviewer who
    counted a line → buttons greyed out with "someone else reviews it".
14. [ ] A count where a line would cut into stock reserved for orders → approving is refused
    with a plain message naming the orders.
15. [ ] On an open frozen count, as `head.main@`: **Lift freeze** asks why; the note changes to
    "Freeze lifted by …". **Cancel count** asks why; nothing is posted.
16. [ ] While a count is frozen, an adjustment or pick of that stock is refused: "frozen for a
    stock count".
17. [ ] At a phone width (375 px): the list and review are cards, the count sheet stacks, nothing
    scrolls sideways. At 1280 px: tables.

Mock mode: counts are seeded (SC-MAIN-000003 waits for review with a reserved shortfall,
SC-MAIN-000004 is counting and frozen). Switching persona keeps the counts for the browser tab.

### Sales: order entry and the call desk (mock mode: **Amina Yusuf**, Nairobi HQ)

Order entry is one page for every channel (designs U1–U6). In mock mode, sign in as **Amina
Yusuf** and choose **Nairobi HQ**.

1. **Incoming call.** Sales → **My call desk** → **Log incoming call** → type `0712 000 412`.
   [ ] "Existing customer matched": Coast Care Pharmacy, Amina Hassan. → **Answer & open
   order**. [ ] The green call bar is on top. [ ] The page title is "New sales order" with the
   chip "Phone · Incoming call". [ ] The available credit is shown.
2. **Find medicines** → `Panadol` → set the quantity → **Add**. [ ] It shows a line priced at
   KES 320.00 a box. [ ] Choosing a row shows its stock at every location. →
   **Review order** → **Confirm order**. [ ] The order is confirmed and the call bar stays on
   top. → **End call**. [ ] The outcome is "Order taken". [ ] Source & provenance lists the
   call.
3. **Callback.** On the desk, click **Call now** on "Confirm Mtwapa delivery days". [ ] The
   page title is "Callback order" with the reason. Add a line → **Save draft**. [ ] "Draft
   SO-… saved" appears and the call bar stays. → **End call**. [ ] The callback leaves the
   desk.
4. **Email order.** Sales orders → **New order** → channel **Email**. Fill in the customer,
   subject and email reference, and attach a PDF. [ ] **Delivery location** starts with the
   customer's saved address; retype it for this order. [ ] A `.txt` file is refused. Add a
   line → **Save draft** → [ ] the file shows with **View**. → Review → Confirm.
   [ ] Provenance shows the subject and the file; Delivery shows the place typed.
   [ ] Searching the list for the email reference finds the order. [ ] The customer's page
   now lists the new place as an address. [ ] Ticking **Customer will collect** switches the
   location box off.
4a. **New pay-first customer.** Sales orders → **New order**. [ ] There is no "Walk-in sale"
   button and no "Walk-in" channel. → **Add new customer** → name, type, phone, delivery
   location → **Add customer**. [ ] The customer is on the order with that location. Add a
   line → **Review order**. [ ] It says the customer pays first. → **Confirm & send to finance**.
   [ ] The order shows **Awaiting payment** and holds its stock. As **`finance@`** → My Tasks
   → the order → type a **Payment reference** → **Confirm paid in full**. [ ] The order is
   confirmed, and only now does the warehouse see it as an order to pick. [ ] A head of
   branch or the director cannot confirm the payment. [ ] A customer on credit terms
   confirms as before.
5. **Edit delivery.** Sales orders → the **⋯** menu on SO-00038 → **Edit delivery address**
   → pick "Mtwapa outlet". [ ] Delivery shows "Customer · Mtwapa outlet". [ ] Event history
   shows "Delivery changed". [ ] The menu item disappears once the order is on a delivery
   run.
6. [ ] No discount appears anywhere (BD-47). Review, the order page and the printout show
   Subtotal + VAT = **Total incl. VAT**, and the credit check's "this order" is the same
   amount. Lists and the current order say "excl. VAT". VAT is 0 until tax settings are
   approved.
7. [ ] Event history reads "Stock reserved", never a code such as
   `inventory.reservation.reserved`.
8. [ ] At Branch A, `warehouse.a@` picks an order; `head.a@` opens **Warehouse**, sees no
   pick checkboxes, and checks the packing.

Automated: `e2e/sales-entry.spec.ts`, `sales-orders.spec.ts`, `telesales.spec.ts`,
`sales-unified.spec.ts`.

### M. Cross-checks

- [ ] After G, H, I, L → product stock shows the new quantities per branch and bucket.
- [ ] History on products, orders and transfers shows each step.
- [ ] Double-click a Submit / Post button → only one action happens.
- [ ] Two windows edit the same record → the second save gets "someone changed this,
      reload".
- [ ] Leave a tab open past the session timeout → "session expired"; signing in returns
      you to the same page.

### N. Purchase order documents, PDF, email and WhatsApp

**Mock mode** (`npm run dev:mock`; data resets on reload, so do each step in one go):

1. Persona **Brian Kiptoo** (procurement) → **New order** → [ ] Deliver to is *Nairobi HQ*
   only, with the "branches are supplied by transfer" note.
2. Persona **Grace Wanjiku** (director) → Procurement → **PO-00002** → **Approve** →
   [ ] **View document**, **Download PDF** and **WhatsApp** appear; no **Email** (a director
   approves, procurement sends).
   - [ ] **View document** → A4 "PURCHASE ORDER": number, supplier, Deliver to *Nairobi HQ*,
     lines with supplier codes, total *KES 12,500.00* "excl. VAT".
   - [ ] **Download PDF** → saves `PO-00002.pdf`.
   - [ ] **WhatsApp** → opens `https://wa.me/254…?text=…` naming PO-00002; the hint says to
     download the PDF and attach it in WhatsApp.
3. Persona **Brian Kiptoo** → **PO-00003** (issued) → **Email** → "Email purchase order
   PO-00003":
   - [ ] **To** has the supplier's order address as a chip; **Cc** empty; typing shows the
     supplier's contacts as suggestions. Add an address with Enter, comma or semicolon;
     × removes it.
   - [ ] **Subject** "Purchase order PO-00003 from …"; **Message** starts "Dear Orders desk,"
     and can be edited.
   - [ ] Attachment chip **PO-00003.pdf** opens the PDF.
   - [ ] Type `not-an-address` in Cc → "Not an email address" and **Send** is disabled until
     you remove it.
   - [ ] **Send** → back on the order with "Email sent to …"; **Emails** lists it as *Sent*
     with when, by, To and subject. [ ] The order's status has **not** changed.

**Full stack** (Mailpit running: `docker compose -f deploy/compose.dev.yml up -d mailpit`):

1. Check `Backend/.env` has `SMTP_HOST=localhost`, `SMTP_PORT=1025`, `SMTP_TLS=none` and
   `MAIL_FROM`, then restart the API. If something else already holds 1025 or 8025, start
   Mailpit with `MAILPIT_SMTP_PORT=1026 MAILPIT_UI_PORT=8026 docker compose -f
   deploy/compose.dev.yml up -d mailpit`, set `SMTP_PORT=1026` and use
   http://localhost:8026 below.
2. As **`buyer@`** (MAIN) → [ ] PO **5** or **6** (not approved) shows no document, PDF,
   Email or WhatsApp. New order → [ ] delivers to Main Warehouse only.
3. Open PO **4** (issued) → [ ] **View document** shows the logo, brand colour band and a
   faint logo watermark; **Print** keeps the colours. [ ] **Download PDF** → `PO-00004.pdf`
   looks the same.
4. [ ] **WhatsApp** → `wa.me` chat with the supplier contact's number (a local `07…` number
   becomes `2547…`); attach the PDF by hand. With several contacts you pick one.
5. **Email** → check To, Cc, subject and message → **Send**. [ ] "Email sent to …" on the
   order; **Emails** lists it. Open **http://localhost:8025** → [ ] the email is there, from
   `MAIL_FROM`, with **PO-00004.pdf** attached; it opens.
6. [ ] The order is still *issued*. On an *approved* order, the hint says to use
   **Record as sent**; do it with method **WhatsApp** or **Email** → *issued*.
7. Stop Mailpit (`docker compose -f deploy/compose.dev.yml stop mailpit`) and send again →
   [ ] the screen shows the SMTP error and **Emails** lists a *Failed* row with the reason.
   Start Mailpit again.
8. Unset `SMTP_HOST` and restart the API → [ ] the Email screen says email is not set up and
   **Send** is disabled. Put it back.
9. [ ] As `director@` → no Email button. As `auditor@` → sees the document and the Emails
   list, cannot send.

### O. Settings → Documents (logo, brand colour, watermark)

**Mock mode:** persona **Joyce Otieno** (finance) → workspace → **System Settings** →
Documents. [ ] *In force* shows the address, "Brand colour #0b4fd1 · watermark on" and a
preview. In **Propose a change** → upload `Frontend/public/medina-logo.png`, pick a colour,
switch the watermark → [ ] the live preview changes and the contrast note updates.
Submit. [ ] Persona **Peter Kamau** (auditor) reads but cannot propose. (Approval needs a
second person; the mock resets on reload, so test approval on the full stack.)
[ ] `/finance/settings/documents` opens `/settings/documents`.

**Full stack:**

1. As **`admin@`** → Settings → **Documents** → change the brand colour (e.g. `#0b6e4f`),
   upload a logo (PNG or JPEG, up to 500 KB and 2000 × 2000 px), switch the watermark →
   **Submit for approval**. [ ] `admin@` cannot approve their own proposal.
2. As **`admin2@`** (another private window) → Settings → Documents → the pending proposal →
   [ ] **Approve** → it is in force. (`finance@` proposes and `director@` approves works too.)
3. [ ] PO **4** document screen and **Download PDF** use the new logo, colour and watermark.
4. [ ] A branded invoice (Finance → Invoices → open one → Print / Download PDF) uses them too,
   titled "TAX INVOICE". [ ] A plain customer's invoice has no logo, colour or watermark.
5. [ ] Watermark off → no faint logo behind the PO and invoice.
6. [ ] Upload a file over 500 KB or not an image → clear error, nothing proposed.

### P. Customers and credit (full stack, `dev demo-seed`)

1. As **`head.a@`** (Branch A) → **Customers** → search `0700 000 412` → [ ] only Coast Care
   Pharmacy is listed. Clear it and tick **Over limit** → [ ] only Lakeview Chemists, over by
   KES 11,200.00; the filter is in the URL.
2. As **`agent.a@`** → Customers → **New customer**: name `Guide Test Chemists`, home branch
   Branch A (the only choice), 30-day terms, KRA PIN `P05123`, a contact with phone
   `0700 000 412`, an address → **Save customer**. [ ] "KRA PIN is 11 characters: a letter, 9
   digits, a letter." Change it to `P051234999Z` and save → [ ] *Possible duplicate*: same phone
   number as Coast Care → **It is a different customer** → [ ] the customer page opens.
   ⚠2: leave the PIN in.
3. As **`head.a@`** → open the new customer → **Put on hold** without a reason → [ ] "Give a
   reason." Add one → [ ] *On hold* with the reason → **Release hold** with a reason → active.
4. On the same page: [ ] **Add contact** (purpose accounts, *Receives invoices*). [ ] **Documents**
   → **Upload document** → a PDF is kept. [ ] **History** lists every step.
5. **Credit limit.** As **`finance@`** → Customers → Credit control → **Limit requests** →
   CLR-00005 → [ ] Approve is disabled: "You created this. Another approver must decide." As
   **`director@`** → the same request → comment → **Approve** → [ ] Credit control shows Coast
   Care's limit as 130,000.00.
6. **Price agreement.** As **`director@`** → Customers → **Price agreements** → AG-0001 →
   [ ] **Approve price change** is disabled until you tick *Approve below the minimum markup*, and
   then asks for a comment. Approve → [ ] 125.00 a strip is in force, marked as an override.
7. [ ] As `agent.a@`, AG-0001 shows the agreed price but no *Minimum* or *Margin* column.
8. [ ] As `finance@`, Coast Care → **Pricing** → *What this customer pays* → pick Paratestamol →
   KES 62.00 a strip, from the *Organization list*.
9. **Import.** As **`head.a@`** → Customers → **Import** → [sample-customers.csv](sample-customers.csv)
   → **Check file** → [ ] one *Ready*, one *Possible duplicate*, one *Error* (KRA PIN). Choose
   **A different customer: create it** → **Create 2 customers** → [ ] "2 customers created, 1 row
   left out."
10. [ ] `director@` sees no **New customer**, but can **Unblock** Jamii Dispensary.
    [ ] `warehouse@` opening `/customers` → "No access to Customers".

Automated: `e2e/customers*.spec.ts`, `customer-hub.spec.ts`.

### Q. Order approval, warehouse and delivery (full stack, `dev demo-seed`)

Working branch **Main Warehouse**. Do the steps in order.

1. **Price override.** As **`head.main@`** → **My Tasks** → SO-00017 → [ ] list 162.00, requested
   150.00, the seller's reason, the customer's credit and *Order total incl. VAT* KES 839.84.
   **Approve** → [ ] *Order confirmed*.
2. **Backorder.** As **`supervisor@`** → Sales → **Backorders** → [ ] SO-00016 waits for 5 strips
   of Ibusynth. As **`verifier@`** → Procurement → Quarantine → GRN-00003 → **Release all**. As
   **`supervisor@`** → **Allocate now** → [ ] "5 strip … reserved" and nothing is waiting.
3. **Pick.** As **`warehouse@`** → **Warehouse** → tick SO-00015 → **Make a pick list (1)**.
   [ ] Each line names the lot to take, earliest expiry first. Type the lot (`SYN-LOT-P1`) →
   [ ] "Held for this line." → **Confirm pick**. To pick fewer, enter the quantity and a reason.
   [ ] The picker cannot do the packing check on that order.
4. **Packing check.** As **`head.main@`** → Warehouse → PL-00011 → **Check packing** (SO-00012).
   [ ] There are no pick checkboxes on the board. Enter a wrong count → [ ] "does not match what was
   picked". Enter 3 and 2 → **Packed: counts match** → [ ] "Packed by Dev Head of Nairobi".
   **Send back…** on another order asks for a reason.
5. **Record a delivery.** As **`warehouse@`** → **Dispatch & Delivery** → **Delivery runs** →
   DR-00003. Stop 1 → **Record outcome** → save with no name → [ ] "Say who signed for it." Enter a
   name → **Save the outcome** → [ ] *Delivered*. Stop 2 → *Not delivered* → customer closed →
   [ ] the run is *Completed*, and SO-00009 is back under *Ready to dispatch*.
6. [ ] On stop 1, **Keep the signed note** accepts a PDF or JPEG and refuses a text file.
7. **Plan a run.** *Ready to dispatch* → [ ] **Delivery note** for SO-00011 prints batch, expiry and
   a signature line. Tick SO-00011, enter vehicle and driver → **Plan the run** → [ ] *Planned* →
   **Cancel run** with a reason → [ ] *Cancelled*, and the order is ready again.

Automated: `e2e/warehouse.spec.ts`, `dispatch.spec.ts`, `sales-orders-approval.spec.ts`.

### R. Finance (full stack, `dev demo-seed`)

As **`finance@`** unless the step says otherwise. `director@` approves.

1. **Invoices.** Finance → Invoices → **Ready to invoice** → **Draft invoices** → tick every draft
   → **Issue … selected** → [ ] "… of … issued" with the invoice numbers. [ ] Open one: net, VAT by
   code, total and its journal entry; there is no edit, only **Raise credit note**.
2. **Record a payment.** Payments → **Record payment** → Kilimani Chemist, M-Pesa, 1,000, code
   `QDEMO10001` → **Save payment** → [ ] "already recorded" with a link to RCP-2026-00002. Change the
   code to `QTEST00001` → save → [ ] a receipt, matched to the oldest invoice first.
3. **M-Pesa matching.** [ ] **Confirm Kilimani Chemist (demo)** → *Matched* goes up. Under
   *Unmatched* → **Set aside** → "Bank or M-Pesa charges" → [ ] *Set aside* is 1.
4. **Cheques.** Cheque 000451 → **Mark banked** → Save → [ ] **Mark cleared** appears.
5. **Counter.** As **`head.main@`** → Finance → [ ] only *Counter receipt* shows, with today's
   takings. Take a cash payment → **Save & print receipt** → [ ] a receipt with no account codes.
6. **Credit note.** As **`director@`** → My Tasks → the Eastleigh credit note → **Approve and post**
   → [ ] CN-2026-00002, KES 83.52, applied to INV-2026-00002.
7. **Collections.** Credit control → **Collections** → Ngong Road Pharmacy → log a call (outcome *No
   answer*). Open a promise → [ ] it says it replaces the open promise of 20,000.00.
8. **Write-off.** As **`finance@`**, the Ngong Road request cannot be approved. As **`director@`** →
   Credit control → Write-offs → [ ] Dr 6100 Bad debts, Cr 1100 Receivables, KES 18,500.00 →
   **Approve & post write-off** → [ ] WO-2026-00001, *Posted*.
9. **Statements.** Statements → Ngong Road → [ ] a running balance, closing at KES 55,050.00 after the
   write-off. Statement runs → SR-00001 → **Mark sent** → [ ] "2 of 3 sent".
10. **Bills.** [ ] The list shows two posted bills and a draft awaiting approval; **Supplier ageing**
    shows KES 15,138.00 owed. ⚠1: opening a bill or a run crashes, so test entry, approval, posting
    and payment runs in mock mode: **Joyce Otieno** (finance) enters and posts, **Grace Wanjiku**
    (director) approves.
11. **Adjustment.** As **`director@`** → Month end → Adjustments → MA-2026-00001 → **Approve** →
    [ ] *Approved, not posted*. As **`finance@`** → **Post** → [ ] *Posted*, with its journal entry.
12. **Month end.** [ ] Nov 2026 lists its checks; "Earlier months are closed" is red and **Ask the
    director to close** is blocked. [ ] Journal export → **Download CSV** → the history calls it a
    preview, because the month is open.
13. [ ] `auditor@` reads payments and has no **Record payment**. [ ] `agent.a@` → Finance opens
    Collections only.

Automated: `e2e/finance-*.spec.ts`.

### S. One product from purchase to invoice (full stack, `dev demo-seed`)

The main workflow, with the right person at each step. About 15 minutes by hand.

| # | Who | Branch | Do | Expect |
|---|---|---|---|---|
| 1 | `buyer@` | MAIN | Procurement → **New order**: SYN-SUP-01, Paratestamol, 20 boxes at 250 → Save draft → **Submit for approval** | "Waiting for an approver." |
| 2 | `director@` | MAIN | **Approve** it | **View document** appears |
| 3 | `buyer@` | MAIN | View document, then **Record as sent** | Total KES 5,000.00; status *issued* |
| 4 | `receiving@` | MAIN | Goods receipts → **Receive**: delivery note, 20 boxes, lot `TEST-PARA-01`, expiry June 2028 → Review → Continue → **Post to quarantine** | GRN number; stock in quarantine |
| 5 | `verifier@` | MAIN | Quarantine → **Release all** | The receipt leaves the list |
| 6 | `head.a@` | BR-A | Inventory → Transfers → **New**: 8 boxes → Save draft → Submit | *Awaiting approval* |
| 7 | `head.main@` | MAIN | **Approve transfer** | *Ready to dispatch* |
| 8 | `warehouse@` | MAIN | **Dispatch** | The earliest-expiry lot is suggested |
| 9 | `head.a@` | BR-A | **Confirm received** of 8 | *Received* |
| 10 | `agent.a@` | BR-A | Sales → **New order**: WhatsApp, Nyali Health Clinic, 20 strips → **Review order** → **Confirm order** | 1,440.00 + VAT 230.40 = **KES 1,670.40** |
| 11 | `warehouse.a@` | BR-A | Warehouse → tick the order → make a pick list → type the lot → **Confirm pick** | "Took 20 strip" |
| 12 | `head.a@` | BR-A | Warehouse → the pick list → **Check packing** → 20 → **Packed: counts match** | "Packed by …" |
| 13 | `warehouse.a@` | BR-A | Dispatch → tick it → vehicle, driver → **Plan the run** → **Dispatch: vehicle left** → **Record outcome** | Run *Completed* |
| 14 | `finance@` | any | Ready to invoice → **Draft invoices** → open the draft → **Issue invoice** | Invoice total **KES 1,670.40**, the same as the order |

- [ ] At the end, Inventory → Paratestamol: of the new lot's 2,000 tablets, 1,200 are at MAIN, 600 at
  Branch A and 200 sold.
- [ ] The order's event history reads in plain words. (`finance@` cannot open sales orders; use
  `agent.a@` or `head.a@`.)

If the lot suggested in step 8 or 11 is an older one, use that lot: earliest expiry goes first.

---

## 8. Automated checks

```bash
# Backend (from Backend/, migrates the dev database, same as CI)
set -a; . ./.env; set +a
./scripts/check.sh

# Web app (from Frontend/)
npm run check                                   # API drift, types, lint, format, unit tests, build

# Browser tests against mock mode
npx vite --mode mock --port 5174 &              # leave running
E2E_BASE_URL=http://localhost:5174 npx playwright test
```

Run these on a quiet machine, one at a time. Don't run two backend test runs at once against
the same Postgres: their test databases collide.

---

## 9. Reporting a problem

For each bug note: **user**, **working branch**, **URL**, what you clicked, what you
expected, what happened, and a screenshot. API errors carry a `request_id`, so include it.
The API terminal log helps too.
