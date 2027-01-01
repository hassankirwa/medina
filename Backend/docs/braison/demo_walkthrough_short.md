# Demo walkthrough (short)

A cue sheet to rehearse and demo from. Full version: [demo_walkthrough.md](demo_walkthrough.md).
Click-by-click tests: [TESTING_GUIDE.md](../../../docs/testing/TESTING_GUIDE.md).

## Users

All emails end in `@medina.test`. Password for all: `medina-dev-password`

| Login | Who | Branch |
| --- | --- | --- |
| `buyer` | Procurement officer | Nairobi |
| `director` | Director | All |
| `receiving` | Receiving clerk | Nairobi |
| `verifier` | Quality verifier | Nairobi |
| `finance` | Finance officer | All |
| `supervisor` | Sales supervisor | Nairobi |
| `warehouse` | Warehouse operator | Nairobi |
| `head.main` | Head of Nairobi | Nairobi |
| `head.a` | Head of Kakamega | Kakamega |
| `agent.a` | Sales agent | Kakamega |
| `warehouse.a` | Warehouse operator | Kakamega |

**Branches:** Nairobi is the main warehouse (`MAIN`), Kakamega is Branch A (`BR-A`), Mombasa is Branch B (`BR-B`).
Eight more branches are listed with no stock or staff yet.

## The whole demo

**A. Buying (core, always show)**

> **Buyer** orders any medicine *from* a supplier *to* Nairobi
> → **Director** approves (or returns it with a reason)
> → **Buyer** sends it to the supplier and records it as sent
> → **Receiving** takes the delivery into quarantine
> → **Verifier** releases the good stock, holds the damaged
> → **Finance** sees the new cost

**B. Pricing**

> **Finance** proposes a selling price → **Director** approves → **Kakamega agent** sees the price, not the cost

**C. Transfer (optional)**

> **Head of Kakamega** requests stock *from* Nairobi *to* Kakamega
> → **Head of Nairobi** approves → **Warehouse** dispatches → **Head of Kakamega** receives

**D. Selling**

> **Supervisor** takes a customer's order
> → **Head of Nairobi** approves, *only if* the price or credit is unusual
> → **Warehouse** picks → **Head of Nairobi** checks the packing → **Warehouse** delivers

**E. Money**

> **Finance** invoices the customer → records their payment → chases late payers → pays our suppliers;
> **Director** approves the exceptions

**The one idea behind all of it:** whoever creates something never approves it.

## Login order

| Part | Log in as, in order |
| --- | --- |
| A. Buying | `buyer` → `director` → `buyer` → `receiving` → `verifier` → `finance` |
| B. Pricing | `finance` → `director` → `agent.a` |
| C. Transfer | `head.a` → `head.main` → `warehouse` → `head.a` |
| D. Selling | `supervisor` → `warehouse` → `head.main` → `warehouse` |
| E. Money | `finance` → `director` |

## Follow the order, not the medicine

Use any medicine and any amounts. Note these as you go:

| Note | Where you get it | Used for |
| --- | --- | --- |
| **Purchase order** (`PO-…`) | After saving it (A1) | Finding it as director, buyer and receiving |
| **Item code** (`SKU-…`) | Under the medicine's name on the order | Finding it in Products |
| **Lot number** | You make it up when receiving (A5) | Recognising your stock later |
| **Sales order** (`SO-…`) | After saving it (D1) | Picking, packing, delivery and invoice |

**From an order to its product:** copy the `SKU-…` code and paste it into the Products search. You get one result.

**Choosing amounts:**

- **Order** a round number, such as 10 boxes. **Receive fewer**, so it shows *Part received*.
- **Hold** 1 box, release the rest. **Transfer and sell fewer** than you released.
- **Lot:** anything new, such as today's date. **Expiry:** any future month.
- **Check the unit when selling:** a strip is not a box.

---

## Before the demo (20 minutes ahead)

Start Docker Desktop, then run these from `medina/`.

| Command | What it does |
| --- | --- |
| `docker compose up -d --build` | Starts everything and applies migrations. |
| `docker compose ps -a` | Shows status: all `Up`, except `cli`, which should be `Exited (0)`. |
| `docker compose run --rm cli medina dev demo-seed` | Adds missing demo data; silent for about 4 minutes on an empty database. |

- [ ] Run `demo-seed` within 4 hours of the demo: orders waiting for approval lose their stock hold after that.
- [ ] Open **http://localhost:5173** (not `127.0.0.1`).
- [ ] Give each user their own Firefox container or separate browser. Tabs in one browser share a login.
- [ ] Sign everyone in and set their working branch.
- [ ] Pick a supplier ending in **(demo)** and an everyday medicine; avoid strong painkillers such as morphine, tramadol and codeine.
- [ ] Open **http://localhost:8025** in a tab: it catches every email Medina sends.
- [ ] Put `receiving` in phone view: `F12`, then `Ctrl+Shift+M`.

**Clean start (optional). This deletes all data in `medina_dev`:**

```powershell
docker compose stop api worker
docker compose exec -T postgres psql -U medina -d postgres -c "DROP DATABASE medina_dev WITH (FORCE)" -c "CREATE DATABASE medina_dev OWNER medina"
docker compose up -d
docker compose run --rm cli medina dev demo-seed
```

---

## A. Buying

| # | User | Find it by | Do | Say |
| --- | --- | --- | --- | --- |
| 1 | `buyer` | Procurement → **New order** | Pick a supplier. In **Item**, type part of the medicine's name and pick it (**Switch supplier** if another one sells it). Enter quantity and price. Submit. Note the `PO-…` and `SKU-…`. | "Only the main warehouse buys; branches are supplied from it." |
| 2 | `buyer` | Same page | Point at the disabled **Approve**. | "I can't approve my own order." |
| 3 | `director` | `PO-…` | Show **Return for changes**, then **Approve**. | "Sending it back needs a reason." |
| 4 | `buyer` | `PO-…` | Show **View document**, send it with **Email**, then **Record as sent**. | "The supplier gets a proper PDF. Now we wait for the delivery." |
| 5 | `receiving` | Procurement → **Goods receipts** → Expected deliveries | **Receive** fewer than ordered, with lot and expiry. Post. | "It's in the building, but can't be sold yet." |
| 6 | `verifier` | **Quality** tile → your receipt | **Hold** 1 box with a reason, then **Release all**. | "A second person decides what is fit to sell." |
| 7 | `finance` | Products → paste `SKU-…` | Open the **Pricing** tab. | "The delivery updated our cost automatically." |

**What to expect:** the order shows *Part received*. Stock and cost are per tablet (or other single unit), not per box.

## B. Pricing

Stay on the product from A7. Part D needs this price.

| # | User | Find it by | Do | Say |
| --- | --- | --- | --- | --- |
| 1 | `finance` | Same page | **Change price**: above cost, and different from the current price. Submit. | "Margin shows as you type." |
| 2 | `director` | **My Tasks**, or Products → Price lists | Open the request, **Approve**. | "Finance can't approve its own price." |
| 3 | `agent.a` | Products → paste `SKU-…` | Show the price. | "Sales sees the price, never the cost." |

## C. Transfer

Needs part A finished: only released stock can move. Stock only goes from Nairobi to a branch, never between branches.

| # | User | Find it by | Do | Say |
| --- | --- | --- | --- | --- |
| 1 | `head.a` | Inventory → **Transfers** → New | Request a few boxes of your medicine. Submit. | "The branch asks." |
| 2 | `head.main` | Inventory → **Transfers** | **Approve**. | "Nairobi decides, because it's Nairobi's stock." |
| 3 | `warehouse` | Inventory → **Transfers** | **Dispatch** the suggested lot. | "Earliest expiry goes first. Now it's in transit." |
| 4 | `head.a` | Inventory → **Transfers** | **Confirm received**. | "Now it's Kakamega's stock." |

## D. Selling

Sell the medicine you bought and priced. Working branch: Nairobi.

| # | User | Find it by | Do | Say |
| --- | --- | --- | --- | --- |
| 1 | `supervisor` | Sales → **Sales orders** → New order | Pick **Kilimani Chemist (demo)**, your medicine and a quantity. **Review order**, then **Confirm order**. Note the `SO-…`. | "Medina checks price, stock and credit before we promise anything." |
| 2 | `warehouse` | **Warehouse** → tick `SO-…` | **Make a pick list**, enter the lot it names, **Confirm pick**. | "The system says which batch to take." |
| 3 | `head.main` | **Warehouse** → the pick list | **Check packing**, enter the count, **Packed: counts match**. | "The picker never checks their own work." |
| 4 | `warehouse` | **Dispatch & Delivery** → Ready to dispatch → tick `SO-…` | **Plan the run**, **Dispatch: vehicle left**, then **Record outcome** with who signed. | "We know who received it, and when." |

**Selling at Kakamega, to a new customer:** working branch Kakamega.

| # | User | Find it by | Do | Say |
| --- | --- | --- | --- | --- |
| 1 | `agent.a` | Sales → **Sales orders** → New order | **Add new customer**, add a medicine, **Review order**, **Confirm order**. Note the `SO-…`. | "A new customer is added without leaving the order." |
| 2 | `head.a` | **My Tasks** → `SO-…` | **Approve**. Only appears if the price is below list. | "Sold below list price, so the head decides." |
| 3 | `warehouse.a` | **My Tasks**, or **Warehouse** → tick `SO-…` | **Make a pick list**, enter the lot it names, **Confirm pick**. | "The system says which batch to take." |
| 4 | `head.a` | **My Tasks**, or **Warehouse** → the pick list | **Check packing**, enter the count, **Packed: counts match**. | "The picker never checks their own work." |
| 5 | `warehouse.a` | **Dispatch & Delivery** → Ready to dispatch → tick `SO-…` | **Plan the run**, **Dispatch: vehicle left**, then **Record outcome** with who signed. | "We know who received it, and when." |

Login order: `agent.a` → `head.a` (only for a low price) → `warehouse.a` → `head.a` → `warehouse.a`.

**To show an approval:** as `head.main`, open **My Tasks** → the Westlands order (`SO-00017` on fresh data) → **Approve**.
Say: "Sold below list price, so the head decides." Your own order skips this, because it's at the normal price.

## E. Money

| # | User | Find it by (under **Finance**) | Do | Say |
| --- | --- | --- | --- | --- |
| 1 | `finance` | Invoices → **Ready to invoice** | **Draft invoices**, open yours, **Issue invoice**. | "Delivered, so it can be billed. The total matches the order." |
| 2 | `finance` | Payments → **Record payment** | Pick the customer, the amount and a new M-Pesa code. Save. | "The payment goes against their invoice." |
| 3 | `finance` | Payments → **M-Pesa matching** | Show it. | "Medina suggests whose payment it is." |
| 4 | `finance` | **Credit control** → Ngong Road Pharmacy | Show it. | "Who owes us, and for how long." |
| 5 | `finance` | Bills → **Payment runs** → open the run | Show it. | "Finance proposes, the director approves, then we pay." |
| 6 | `director` | **My Tasks** → the credit note | **Approve and post**. | "Goods arrived damaged, so the customer owes less." |

**Plain words:** invoice = the bill we send · payment = money we get · credit note = money off their bill · supplier bill = what we owe.

---

## Extra, if there's time

| Show | User | Where | Say |
| --- | --- | --- | --- |
| Phone orders | `agent.a` | Sales → **My call desk** → Log incoming call | "The caller's number finds the customer." |
| Stock overview | `head.main` | **Inventory** | "Everything we hold, and what needs attention." |
| Stock take | `warehouse` counts, `head.main` approves | Inventory → **Stock take** | "Counters don't see the expected number." |

## Test the four imports yourself (local Docker)

| Login | Used for |
| --- | --- |
| `admin@medina.test` | Everything except the two approvals |
| `admin2@medina.test` | The two approvals. Even an admin can't approve their own work |

Password for both: `medina-dev-password`. Use a second browser for `admin2`. Working branch: Nairobi.

**Files:** the four in [import_samples/](import_samples/). All made up. Load them in this order, because products look for their suppliers.

| # | User | Find it by | Do | You should see |
| --- | --- | --- | --- | --- |
| 1 | `admin` | Procurement → **Suppliers** → **Import** | Choose `sample_suppliers.xlsx`, **Check file**. | 2 ready, 1 possible duplicate. Nothing is created yet. |
| 2 | `admin` | Same page | **Create 2 suppliers**. | *2 suppliers created, 1 row left out.* The one without a code gets a `SUP-…` code. |
| 3 | `admin` | **Customers** → **Import** | Choose `sample_customers.xlsx`, **Check file**, **Create 3 customers**. | *3 customers created.* The credit limit waits for approval; it is not set. |
| 4 | `admin` | **User Administration** → **Import employees** | Choose `sample_employees.xlsx`, **Check file**. | 2 ready, 1 needs your tick (a director), 1 left out (doesn't use the system). |
| 5 | `admin` | Same page | Tick **This is right: invite**, then **Invite 3 people**. | *3 people invited, 1 row left out.* |
| 6 | `admin` | **Products** → **Import** → **Dosage-form mappings** | **Propose all**. | *All proposed.* Needed once per system. |
| 7 | `admin2` | Same page | **Approve all**. | Nothing left waiting. |
| 8 | `admin` | **Products** → **Import** | Choose `sample_products.xlsx`, **Upload**, **Read the rows**. | 4 ready, 1 in review: its strength says `500` with no unit. |
| 9 | `admin` | Same page | **Make drafts**, then **Submit drafts for review**. | 4 stock items and 4 pack sizes. |
| 10 | `admin` | Same page | **Approve drafts**. | *Nothing new approved*: these are your own drafts. |
| 11 | `admin2` | **Products** → **Import** → `sample_products.xlsx` | **Approve drafts**. | Everything approved. |
| 12 | `admin` | Same page (refresh) | **Link suppliers**, then open *1 not linked*. | 3 linked. 1 names a supplier Medina doesn't have. |
| 13 | `admin` | Procurement → **Suppliers** → **New supplier** | Code `SAMPLE-S4`, name `Sample Missing Supplier (demo)`. | The supplier is in the list. |
| 14 | `admin` | Back on the import page | **Link again**. | *1 item linked to a supplier; 3 linked before.* |

**Check the result**

- [ ] Products → search `Samplebrand`: one product, two packs (100 and 10 tablets), no price, no stock.
- [ ] Suppliers → **Sample Pharma Ltd (demo)**: both packs are listed, ready to order.
- [ ] Upload `sample_products.xlsx` again: *This file was uploaded before*. Nothing is added twice.

**Good to know**

- Prices, buying price and VAT stay in the file. They are not loaded yet.
- Invited people can't sign in until someone makes their Keycloak login.
- Suppliers and customers can't be deleted. To practise again from the start, do the clean start above.
- To try your own rows, fill in a blank file from [templates/](templates/) and delete the example rows.

---

## If it goes wrong

| You see | Do |
| --- | --- |
| Button missing or "No access" | Wrong user: check the login order. |
| Order not in Expected deliveries, or empty quarantine | Wrong branch: switch to Nairobi. Then check the order says *Sent to supplier*. |
| Too many products, or rows saying "No SKU yet" | Search by the whole `SKU-…` code from the order. |
| Sales order can't be confirmed | No selling price yet: finish part B. |
| Some of the sale is on backorder | Not enough released stock: carry on with what is reserved, or sell less. |
| Transfers page not where you expect | It moved from Products to **Inventory**. |
| Branches still called Main and Branch A | Run `demo-seed` again. |
| Suddenly someone else, or signed out | Two users share one browser: separate them. |
| Sign-in loops | Use `localhost`, not `127.0.0.1`. |
| `warehouse.a` can't sign in | Older Keycloak data: add the user with the command in `Backend/docs/runbooks/local-development.md`, then run `dev seed`. |
| Stuck on Loading… | `docker compose up -d` |
| Nothing starts, and `docker compose logs cli` says migration `20261227000001` is missing | Your data is from before the pay-first change was removed. Do the clean start. |
| "Stock hold has expired", or empty sales and finance screens | Run `demo-seed` again. |
| No cost, or `NO_COST` on dispatch | Old data: do the clean start before the next demo. |
| Anything else | `docker compose logs --since 10m api` shows recent API errors. |

## Practise

**Learn it**

1. Read the outline, cover it, and say it aloud. Repeat until you don't peek.
2. Write the login order for part A from memory, then B to E.
3. Learn each chain as a question: "Who acts next, and why not the same person?"
4. Memorize the **Say** lines, not the clicks. The screen will remind you of the clicks.

**Rehearse it**

5. Run part A with this file open, then closed. Add B to E one at a time.
6. Use a different medicine and different amounts each time, so you learn the flow and not the values.
7. Talk out loud every time, even alone, and say who you are at every switch: "I'm now the director."
8. Time yourself. Part C is the first to drop if you run late; nothing after it depends on it.
9. Record one run and watch it back. Practise only the spots where you paused.

**Practise recovering**

10. Open a screen as the wrong user on purpose, then fix it calmly.
11. If you get lost, open the order and read its status. The status tells you who acts next.
12. If something breaks, give it one try, then move to the next part.

**On the day**

13. Do one full run, then a clean start: approvals you practised stay approved.
14. Open with: "I'll follow one medicine from our supplier to our customer, and then to the money."
15. Finish on: "Whoever creates something never approves it."

After the demo: `docker compose down` stops everything and keeps the data. Never add `-v`.
