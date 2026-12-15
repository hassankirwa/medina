# Medina: developer testing guide (state of `main`, 7 Dec 2026)

How to run Medina on your machine, who to sign in as, what is built, what changed recently,
and a click-by-click test for each feature.

Everything here is **local development data**: synthetic users, branches, suppliers and
products. No real stock, staff or customers. The passwords below work only against the
local Keycloak started by Docker.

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
# 1. Postgres (:5433) + Keycloak (:8180)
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
> another port, sign-in fails with a redirect error.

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

**Bigger demo data (optional):** `cargo run -p medina-cli -- dev demo-data --catalogue <file>`
loads the client's real product list with demo packs, prices and stock. The file is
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
| `warehouse@medina.test` | Warehouse operator | MAIN | Stock, batches; drafts catalogue records; dispatches transfers |
| `head.main@medina.test` | Head of branch (branch manager) | MAIN | Approves catalogue records and imports; stock adjustments; approves transfers |
| `head.a@medina.test` | Head of branch (branch manager) | BR-A | Same as above for BR-A; requests and receives transfers |
| `director@medina.test` | Director | All | Approves purchase orders, price changes, pricing settings; sees cost |
| `finance@medina.test` | Finance officer | All | Pricing settings, price changes, price list import/export; sees cost |
| `receiving@medina.test` | Receiving clerk | MAIN, BR-A | Records and posts goods receipts |
| `verifier@medina.test` | Receiving verifier | MAIN, BR-A | Releases or holds quarantined stock |
| `auditor@medina.test` | Auditor | All | Read-only everywhere, including history and cost |
| `agent.a@medina.test` | Telesales agent | BR-A | Product search with stock and price; sales screens not built yet |
| `supervisor@medina.test` | Sales supervisor | All | Product search; sales screens not built yet |
| `branch.b@medina.test` | Branch operator | BR-B | Sees BR-B only (no stock there) |
| `outsider@medina.test` | *(none, Keycloak only)* | none | Should land on **"Your account isn't set up yet"** |

Branches: **MAIN** (Main Warehouse), **BR-A** (Branch A), **BR-B** (Branch B).
People with more than one branch work in one at a time: switch the **working branch** in
the app bar. Receiving, quarantine, adjustments and transfers follow the working branch.

**Maker-checker everywhere:** whoever made or submitted a document can never approve it.
The Approve button is disabled with the reason. Test approvals with a second user.

The full permission matrix is generated from the database:
[Backend/docs/access_model.md](../../Backend/docs/access_model.md).

---

## 4. What changed recently

### Inventory is its own module (15 Dec)

Stock moved out of Products. **Products** is what we sell (catalogue, prices); **Inventory** is
how much we hold and where; **Warehouse** stays the floor work (pick, pack, receive).

| Screen | Was | Now |
|---|---|---|
| Batches & expiry, Lookup, Stock adjustments, Transfers, Stock take | Products tabs | **Inventory** tabs |
| Product stock by branch, batches, movements | Product detail tabs | **Inventory → product** (`/inventory/p/:id`); the product page keeps a stock card |
| Overview, Stock on hand, Movements | — | **New** in Inventory |

Old `/products/...` stock links redirect. Stock take is still a placeholder (its own plan).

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
| Old `/products/batches`, `/products/lookup`, `/products/adjustments`, `/products/transfers…` links | Redirect to the Inventory screens |
| **Procurement**: purchase orders, goods receipts, suppliers, quarantine | `/procurement/...` |
| Sales, Customers, Telesales, Warehouse, Dispatch, Accounts, Reports, User admin, Audit, Settings, Stocktake | Placeholder "planned" page. **Sales is the next module** |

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
  | 2 | received | SYN-SUP-01 | BR-A | View |
  | 3 | partly received | SYN-SUP-02 | MAIN | Receive the rest |
  | 4 | issued | SYN-SUP-02 | MAIN | Record a goods receipt |
  | 5 | submitted | SYN-SUP-01 | MAIN | Director approves or returns |
  | 6 | draft | SYN-SUP-02 | BR-A | Buyer edits and submits |

- **Stock:** MAIN has Paratestamol 2,900 available + 100 damaged, Synthamox 2,000,
  Syringes 500, and **Ibusynth 3,000 in quarantine** (waiting for release). BR-A has
  Ibusynth 400, Synthamox 500, Syringes 100. BR-B has none.
- **Cost:** every received line is costed, so each SKU has an average cost.
- **Pricing settings:** in force (finance proposed, director approved).
- **Not seeded:** selling prices, branch prices and transfers. Create them in tests J–L below.

---

## 7. Test scripts, one feature at a time

"Expect" is what a pass looks like.

### A. Sign-in and access

- [ ] Open http://localhost:5173 → you are sent to the Medina sign-in page (Keycloak).
- [ ] Sign in as `outsider@` → **expect** "Your account isn't set up yet".
- [ ] Sign in as `buyer@` → **expect** Products and Procurement tiles, and a working-branch
      choice between MAIN and BR-A.
- [ ] Sign in as `agent.a@` → **expect** Telesales / Sales tiles that open a "planned" page.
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
   price → save draft. [ ] Decimals kept exactly.
2. [ ] Edit PO **6** (draft, BR-A) → **Submit**.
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
   subject, email reference, customer PO and **Received by**, and attach a PDF. [ ] A `.txt`
   file is refused. Add a line → **Save draft** → [ ] the file shows with **View**. → Review
   → Confirm. [ ] Provenance shows the subject, PO, received by, entered by and the file.
   [ ] Searching the list for the PO finds the order.
5. **Edit delivery.** Sales orders → the **⋯** menu on SO-00038 → **Edit delivery address**
   → pick "Mtwapa outlet". [ ] Delivery shows "Customer · Mtwapa outlet". [ ] Event history
   shows "Delivery changed". [ ] The menu item disappears once the order is on a delivery
   run.
6. [ ] No discount appears anywhere: Subtotal = Total (BD-47).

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
