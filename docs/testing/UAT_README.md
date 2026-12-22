# Medina UAT: demo guide

A ready-made Medina for demos and user acceptance testing. It has a staff list for each site
and 50 real medicines as sold in Kenya, already stocked and priced. Use it to show the system
from one person's view to the next: buying, receiving, quality release, transfers, selling
and approvals.

Everything runs on this machine. The people are fictional, their emails end in
`@medinaremedies.test` and can never receive mail, and suppliers, quantities and prices are
test values.

---

## 1. Before the demo

You need Docker, Rust and Node (see `docs/testing/TESTING_GUIDE.md` §1B for first-time setup).

```bash
# 1. Database and sign-in (from Backend/)
cd Backend
docker compose -f deploy/compose.dev.yml up -d --wait postgres keycloak

# 2. Schema, the UAT staff and the 50 medicines (safe to run again: it adds nothing twice)
cargo run -p medina-cli -- migrate run
cargo run -p medina-cli -- dev uat-seed

# 3. Sign-in accounts for the UAT staff. Needed once if Keycloak was set up before they existed.
./scripts/uat-keycloak-users.sh

# 4. API and worker, in two terminals (from Backend/)
cargo run -p medina-api
cargo run -p medina-worker

# 5. Web app (from Frontend/)
npm install
npm run dev
```

Open **http://localhost:5173** and sign in. Use a private browser window for each person, so
you can switch between people without signing out.

Check it is ready: http://127.0.0.1:8080/health/ready says `"status":"ready"`.

---

## 2. Who to sign in as

Everyone uses the password **`Medina-UAT-2026`**.

### Head office (all branches)

| Person | Job | Email | What they do in the demo |
|---|---|---|---|
| **Margaret Wairimu** | Managing Director | `margaret.wairimu@medinaremedies.test` | Overall manager: approves purchase orders, price changes, credit limits and write-offs; sees every branch and the cost of stock |
| Lucy Njeri | Finance Officer | `lucy.njeri@medinaremedies.test` | Proposes prices, invoices, payments, statements |
| Grace Achieng | Sales Supervisor | `grace.achieng@medinaremedies.test` | Oversees orders at every branch, backorders, price overrides |
| Samuel Kiprono | Procurement Officer | `samuel.kiprono@medinaremedies.test` | Suppliers and purchase orders; adds new products to the catalogue |
| Daniel Mutua | Internal Auditor | `daniel.mutua@medinaremedies.test` | Sees everything, changes nothing |
| Brian Otieno | IT and Systems Administrator | `brian.otieno@medinaremedies.test` | Users, roles and settings |
| Faith Wambui | Operations Administrator | `faith.wambui@medinaremedies.test` | Second administrator: approves what Brian sets up |

### Nairobi (main warehouse)

| Person | Job | Email |
|---|---|---|
| James Mwangi | Branch Manager | `james.mwangi@medinaremedies.test` |
| Kevin Ochieng | Warehouse Operator | `kevin.ochieng@medinaremedies.test` |
| Mercy Wanjiku | Receiving Clerk | `mercy.wanjiku@medinaremedies.test` |
| Joseph Kariuki | Quality Verifier | `joseph.kariuki@medinaremedies.test` |
| Esther Nyambura | Telesales Agent | `esther.nyambura@medinaremedies.test` |

### Mombasa

| Person | Job | Email |
|---|---|---|
| Halima Omar | Branch Manager | `halima.omar@medinaremedies.test` |
| Zainab Said | Warehouse Operator | `zainab.said@medinaremedies.test` |
| Rashid Mwinyi | Receiving Clerk | `rashid.mwinyi@medinaremedies.test` |
| Mwanaisha Juma | Quality Verifier | `mwanaisha.juma@medinaremedies.test` |
| Salim Abdalla | Telesales Agent | `salim.abdalla@medinaremedies.test` |

### Kisumu

| Person | Job | Email |
|---|---|---|
| Moses Onyango | Branch Manager | `moses.onyango@medinaremedies.test` |
| Collins Omondi | Warehouse Operator | `collins.omondi@medinaremedies.test` |
| Beatrice Adhiambo | Receiving Clerk | `beatrice.adhiambo@medinaremedies.test` |
| Victor Ouma | Quality Verifier | `victor.ouma@medinaremedies.test` |
| Diana Akinyi | Telesales Agent | `diana.akinyi@medinaremedies.test` |

People only see the branches they work at: Halima sees Mombasa, Moses sees Kisumu, and
Margaret and the head-office staff see all three. Nobody can approve their own work, so most
approvals in the demo need two people.

---

## 3. What is already in the system

**Medicines.** 50 real products in 11 groups (antimalarials, antibiotics, heart, diabetes,
pain, and so on), as sold in Kenya: Coartem, Amoxil, Augmentin, Panadol Advance and Extra,
Glucophage, Nexium, Ventolin, Humulin 70/30, Xalatan and more. Each one shows its brand,
active ingredients and strength, pack size, storage, and whether it needs a prescription
(41 do). 22 show their Pharmacy and Poisons Board registration number. Insulin and the
glaucoma eye drops are marked cold chain.

**Stock.**

- **Nairobi:** 60 packs of each medicine were bought from *UAT Test Wholesaler (test)* and
  received. 45 are released and ready to sell. Five are still **waiting for quality release**:
  Ciprobay 500 mg, Angilock 50 mg, Humulin 70/30, Voltaren Emulgel and Xalatan.
- **Mombasa:** 10 packs each of 25 medicines, sent from Nairobi. Among them: Coartem 20/120,
  P-Alaxin, Augmentin, Trogyl, Glucophage, Ventolin Evohaler, Panadol Extra, Nexium 20 mg.
- **Kisumu:** no stock yet. That makes it a good place to show a transfer.

**Prices.** Every medicine has a retail and a wholesale price, approved by Margaret. Retail
starts from a Kenyan pharmacy's shelf price; wholesale and cost are worked back from it.
All prices are test values.

**Customers.** Ten customers, each at the branch of their town:

- **Nairobi:** Westlands Pharmacy, Kilimani Chemist, Ngong Road Pharmacy, Uhuru Clinic,
  Eastleigh Medical Centre.
- **Mombasa:** Coast Care Pharmacy, Nyali Health Clinic.
- **Kisumu:** Lakeview Chemists, Jamii Dispensary.
- **Cash walk-in:** for over-the-counter sales at any branch.

They have delivery routes, credit limits, and some have price agreements.

**Earlier sample records.** Four made-up products (Synthamox, Paratestamol, Ibusynth, a
syringe), six earlier purchase orders and 22 sales orders at different stages, some
invoiced and paid. They were made by the developer test accounts, so their history names
those accounts, not the UAT staff. Invoices printed before the clean-up keep the old customer
names, as a real invoice would.

---

## 4. A demo in eight steps (about 30 minutes)

Each step names who signs in. Choose the working branch at the top of the screen when asked.

1. **The catalogue** (any person, e.g. Daniel Mutua). Products → search **Coartem** or
   **losartan**. Open one: composition, pack, storage, prescription status, PPB number. Point
   out that Daniel sees but cannot change anything.

2. **Quality release** (Joseph Kariuki, Nairobi). Procurement → **Quarantine**. Five
   deliveries are waiting. Release **Humulin 70/30**, which is cold chain. Hold **Xalatan**
   with a reason. Mercy Wanjiku, the receiving clerk, has no Release button: the person who
   receives stock is never the person who releases it.

3. **Buying** (Samuel Kiprono, then Margaret Wairimu). Samuel: Procurement → **New order** →
   supplier *UAT Test Wholesaler* → add two or three medicines → **Submit**. Margaret: open it
   → **Approve**. Samuel: **Issue** it (by phone or email).

4. **Receiving** (Mercy Wanjiku, then Joseph Kariuki, Nairobi). Mercy: Procurement →
   **Goods receipts** → **New receipt** → that order → batch numbers and expiry dates →
   **Post**. The goods wait in quarantine until Joseph releases them.

5. **Stocking Kisumu** (Moses Onyango, James Mwangi, Kevin Ochieng). Moses (Kisumu):
   Inventory → **Transfers** → **New** → ask Nairobi for Panadol Advance and Coartem →
   submit. James: **Approve**. Kevin (Nairobi): **Dispatch**, picking the batches. Moses:
   **Receive**. Kisumu now has stock. Moses cannot approve his own request.

6. **Selling at Mombasa** (Salim Abdalla, Zainab Said, Halima Omar). Salim (Mombasa):
   Sales orders → **New order** for *Coast Care Pharmacy* or *Nyali Health Clinic* → find
   **Panadol Extra** → quantity → **Confirm order**. Zainab: **Warehouse** → make a pick
   list → confirm the pick (the earliest expiry comes first). Halima: **Check packing**.
   Zainab cannot check her own packing.

7. **A price change** (Lucy Njeri, then Margaret Wairimu). Lucy: open **Glucophage 500 mg** →
   **Change price** → new retail price → submit. Cost and margin show as she types. Margaret:
   **Approve**. Salim, the telesales agent, sees the new price but never the cost.

8. **The record** (Daniel Mutua or Margaret Wairimu). Open any medicine, order or transfer →
   history. Every step names the person who did it.

---

## 5. Good to know

- **Starting again:** `dev uat-seed` never deletes. To go back to a clean demo, ask the
  developer to reset the database, then run the steps in section 1 again.
- **Not shown in this data:** TB and HIV medicines (mostly supplied through public
  programmes) and controlled drugs.
- **Branch codes:** inside the system Mombasa is `BR-A` and Kisumu is `BR-B`. You only see
  these codes in exports and the developer guide.
- **Emails** the system sends (purchase orders, for example) go nowhere unless Mailpit is
  running. See `Backend/docs/runbooks/local-development.md`.
- **Where the medicine details came from:** the MYDAWA online pharmacy and the Pharmacy and
  Poisons Board's public register, read on 20 December 2026. See the notes at the top of
  `Backend/crates/cli/src/uat_seed.rs`.
