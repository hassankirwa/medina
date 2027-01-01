# Plan: imports for the four Medina templates

Written 29 Dec 2026. Status: **steps 1 and 2 (customers, suppliers) built on branch `template-imports` step 3 (employees) on `employee-import`, and steps 4 and 5 (products without prices) on `product-import`; none merged. Prices, buying price and VAT (step 6) wait.** Templates are in `templates/`.

**Goal:** Medina fills in four Excel files, someone uploads each one, sees every problem row by row, and a person with approval rights loads it. No retyping, no renaming of columns.

## 1. Where we start

| File | Import today | Work needed |
| --- | --- | --- |
| Customers | Works, with the example row refused | Done |
| Suppliers | Works: "Import" on the Suppliers page | Done |
| Employees | Works: "Import employees" in User Administration | Done |
| Products | Works: "Product template" on the Import catalogue page. Prices, buying price and VAT stay with the file | Step 6 |

## 2. Rules for all four

These copy how the customer import already works.

1. **Check first, load second.** Uploading creates nothing. The person sees each row as ready, possible duplicate, already there, or error, then loads it.
2. **All or nothing** for customers, suppliers and employees: one database transaction. Products are too many steps for that, so they load in stages (section 6).
3. **Safe to repeat.** The same file cannot load twice. A code or email already in the system is skipped, never overwritten.
4. **Columns are found by name**, on the first sheet, first row. `How to fill` is ignored.
5. **Example rows are refused.** Today the customer example would load as a real customer. Rows whose code or name starts with `EXAMPLE` become errors that say "delete the example row".
6. **Existing rules stay.** Rows go through the same checks as the forms, and anything that needs a second person still does.

**Shared code:** move the file reading and column matching out of `customer_import.rs` into one module that all four use. Customer behaviour must not change; its current tests prove that.

**Storage:** one new table of import runs for suppliers and employees, with a `kind` column, modelled on `customer_import_runs`. Products keep the existing `import_runs` tables.

## 3. Customers (change)

- Refuse example rows.
- Accept the template exactly as sent, as a permanent test, so a later change to either side is caught.
- Show a **"Request credit limits"** step after loading, if the screen does not already lead there. The backend has it: it raises one limit request per customer, and a director approves.
- Test the load into a real database.

## 4. Suppliers (new)

| Column | Becomes |
| --- | --- |
| Supplier code | Code. Letters, numbers, `-` and `_`, up to 20. Blank: we make one (`SUP-0001`) |
| Supplier name | Name. The same name as an existing supplier is a possible duplicate |
| Contact person, Contact's job, Phone, Email | One contact. No contact person: use the supplier name |
| Days to pay | Payment terms, 0 to 365 |
| Still buying from them? | "No" loads the supplier as inactive |

- **Who:** checking needs `imports.stage` and `procurement.supplier.manage`; loading needs `imports.approve`.
- **Screen:** "Import" on the Suppliers page, built from the customer import screen.
- Heads of branch, catalogue stewards and system administrators hold `imports.approve`, and heads cannot see Procurement. The page still opens for them from its link, so the buyer sends the link of a checked file.
- Loaded suppliers are marked as real, not practice data. That mark can never change, so test files must never go into the real system.

## 5. Employees (new)

| Column | Becomes |
| --- | --- |
| Full name, Email | The invitation. An email already in the system is skipped |
| Branch | Branch access. "All branches" gives every branch, including future ones |
| Role in the system | One of the 12 roles, matched by name. "Does not use the system" is skipped and counted |
| Phone, Department, Job title | Kept with the import only; a profile has nowhere for them. See decision 2 |
| Joining the January training? | Shown on the check screen as a filter, so trainees can be loaded first |

- The roles guide on the right of the sheet must be ignored: a row with nothing in the employee columns is blank, even if the guide has text there.
- **Who:** `identity.user.manage`, as for a single invitation.
- Rows giving Director, Finance officer or System administrator are listed separately, and the person must tick them. One wrong cell must not hand out full access.
- Any row with "All branches", and a name already in the system or earlier in the file, needs a tick too.
- Branches are matched by name, never by code.
- **Loading emails each person a link (added 2027-01-01).** It creates the invitation, then the worker creates their Keycloak login if they have none and has Keycloak email them a link to choose a password. The Users screen shows who was emailed and has **Resend invitation** and **Reset password**. Only where the server is set up for it (`runbooks/local-development.md`, "Login emails on a server"); elsewhere each person still needs a Keycloak account made by hand.

## 6. Products (large change)

One row has to become up to seven linked records: ingredient, formulation, brand, product, stock item (SKU), sale unit and supplier link. Products, stock items and units each need approval by a second person before they can be used.

**As built (stages A to D):**
- **Three presses since 2027-01-01:** Upload (the rows are checked at once), Create products (also sends them for approval), Approve by a second person (also links the suppliers).
- What each form in the template means is built in, listed below. Vague ones always go to review.
- A "Cold chain" column (Yes or No) marks the product. A blank VAT is allowed and means "Not sure".
- An item code already in Medina is linked, never changed. The same item and pack under two codes goes to review.
- The template has no bottle-size column, so two bottle sizes of one syrup go to review unless their brand names differ.
- Suppliers are linked after approval, in the name of whoever created the products. It can be run again after a missing supplier is added.
- The item code is kept with the stock item but cannot be searched yet.

**Built-in form meanings. A pharmacist should check this list once:**

| Form in the template | Read as |
| --- | --- |
| Tablet | Tablet, by mouth, immediate release |
| Tablet (slow release) | Tablet, by mouth, extended release |
| Capsule | Capsule, by mouth, immediate release |
| Syrup; Suspension; Oral drops | That form, by mouth |
| Eye drops | Drops, in the eye |
| Ear drops | Drops, in the ear |
| Injection into a vein (IV); into a muscle (IM); under the skin (SC) | Injection, by that route |
| Cream; Ointment; Gel; Lotion | That form, on the skin |
| Inhaler | Inhaler, breathed in |
| Suppository | Suppository, rectal |
| Pessary | Pessary, vaginal |
| Not a medicine | Other goods |
| Powder; Other; Nasal drops or spray; Injection (more than one way) | Always needs a person |

### Stage A: read the template
- Accept Excel as well as CSV, with the template's column names.
- Split strength into number and unit: `500 mg`, `125 mg/5 ml`, `500/125 mg`. Anything unclear goes to review, never guessed.
- `GENERIC NAME` with `+` becomes several ingredients, with one strength for each.
- Form wording uses the existing approved mapping list.

### Stage B: create the products
- Reuse today's flow: draft, submit, approve in batches.
- New: save the brand as a brand, not only inside the product's name.
- Products without a known manufacturer stay marked "manufacturer unverified", as now.

### Stage C: create stock items and pack sizes
- New: one stock item per row, keeping the Pharmacore **item code** so stock and invoices can be matched later.
- "Box of 100 tablets" becomes base unit tablet, sale unit box = 100. Only the box is sold, because splitting packs is off.
- Same batch approval by a second person.

### Stage D: main supplier
- Link to the supplier by exact name. **Suppliers must be loaded first.** No match: the row is listed, and the product still loads.

### Stage E: prices and VAT
- **Selling price** becomes a draft price change that finance and a second person handle. Our system stores prices **without VAT**, so a 16% price is divided by 1.16. Rows marked "Not sure" get no price until VAT is known.
- **No cost yet means the system cannot check the minimum price**, so each such price needs an override with a reason. Loading prices after opening stock avoids this.
- **Buying price** has nowhere to go until opening stock is loaded. Keep it with the row for that import.
- **VAT** is kept with the row but not applied. Hassan's F4 adds VAT classes that need a customs (HS) code and a second person. Building our own now would clash.

## 7. Changes to the templates

Make these **before** Hassan approves them, because each one changes what Medina fills in.

| File | Change | Why |
| --- | --- | --- |
| Products | Split "Selling price" into **wholesale** and **retail** | The system keeps two, and never uses one in place of the other |
| Products | Make Form more exact: eye drops, ear drops, oral drops; injection (vein, muscle, under skin) | "Drops" and "Injection" do not say how it is given, so every such row would need a person |
| Products | Add **Manufacturer** (if known) | Without it, products stay "unverified" |
| Products | Say what a "piece" is, e.g. tablet, sachet | Needed for the base unit |
| Suppliers | State the allowed code characters | Avoids errors on loading |

## 8. Testing

**For each import**
1. **Row tests:** good rows, each kind of bad value, blanks, two phone numbers, example rows, the roles guide.
2. **Template test:** the real blank template, plus a filled copy with made-up `SYN-` data, must read with every column recognised.
3. **Database tests:** loads everything or nothing; the same file twice is refused; a second file skips what exists; two people loading at once creates one set.
4. **Permission tests:** the wrong role is refused, and nobody approves their own products.
5. **Screen tests:** check, errors, confirm, load.

**In Docker, by hand**
- Use a **separate copy of the stack** with its own data and ports. Suppliers and customers can never be deleted, so testing in the normal practice data would leave rubbish in it for good.
- Load in the real order: suppliers, products, customers, employees.
- Then prove the data works: sign in as an imported employee, buy an imported product from an imported supplier, and sell it to an imported customer.
- Load 5,000 products and 5,000 customers, and note the time.

**Before each PR:** formatting, clippy, backend tests, frontend tests with `--maxWorkers=2`, regenerated API file, and a work-log row.

## 9. Order of work

| Step | What | PR |
| --- | --- | --- |
| 0 | Agree section 7 and the decisions below | |
| 1 | Shared file reader, customer fixes, database test | 1 |
| 2 | Suppliers: import, screen, tests | 2 |
| 3 | Employees: import, screen, tests | 3 |
| 4 | Products stages A and B | 4 |
| 5 | Products stages C and D | 5 |
| 6 | Products stage E, after opening stock is planned | 6 |
| 7 | Full run in Docker with all four files | |

- New branch from `main`. New migrations dated after Hassan's latest (`20261226000020`), so both sets can merge.
- **For training on 3 or 4 January:** none of this is strictly needed. UAT has practice medicines, and a few trainees can be invited by hand. If time is short, do steps 1 to 3 and leave products until after the first training week.

## 10. Decisions needed

| # | Question | Suggested answer | Who |
| --- | --- | --- | --- |
| 1 | Do we make the template changes in section 7? | Yes, before sending | Braison, Hassan |
| 2 | Store phone, department and job title for employees? | Yes, three optional fields. Department gives no access; only the role does | Hassan |
| 3 | Who creates the Keycloak logins? | By hand for the trainees, automatic later | Hassan |
| 4 | Is the single "Selling price" wholesale or retail, if we do not split it? | Split it | Medina |
| 5 | Load prices before or after opening stock? | After | Hassan |
| 6 | Wait for F4 before importing VAT? | Yes | Hassan |

## 11. Not in this plan

Opening stock (batch, expiry, cost), money owed to suppliers, open orders and past sales. The switch from Pharmacore needs these too, and opening stock should come straight after this.
