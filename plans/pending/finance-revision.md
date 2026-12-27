# Medina finance revision: customer balances and payments

Changes to how Medina handles customer balances, branch payment accounts and daily reconciliation.

- **Status:** draft for approval. Written 24 Dec 2026.
- **Based on:** the `UAT` branch of `hassankirwa/medina` at commit `cd6e14c`. The code was read, not run.
- **Separate from** `docs/warehouse/plan.md` (the warehouse and GS1 plan), but built on the same branch (`plan.md` D21). The two meet only where section 9 says so.
- **Put this file at** `plans/pending/finance-revision.md`.

---

## 0. Instructions for coding agents

1. Read this file, `Backend/AGENTS.md`, `plans/pending/finance.md` and ADR 0017 (finance sub-ledger) first.
2. Work on the git branch `GS1-Medina` (owner's decision, 24 Dec 2026: both plans are built there; see `plan.md` D21), one phase per PR from a branch such as `GS1-Medina-finance-F1`. Do not commit to `UAT` or `main`.
3. Reuse what exists. The ledger, matching, statement import and approval patterns are sound. **Do not rebuild them.**
4. Keep the project's rules: append-only migrations, one transaction per command, no floats for money, `Idempotency-Key` on commands, an audit event for every change, four eyes on anything that gives money away.
5. A posted entry is never edited. Fix by reversal.
6. Record the decisions in section 2 in `BUSINESS_DECISIONS.md` (the next free number at the commit above is BD-62), and write one new ADR for balance holds.
7. Money rules marked **accountant** in section 10 use the stated default and must be easy to change.

---

## 1. Why sales staff should not wait for finance

**Question from the owner:** if a customer wants to use their balance on the next purchase, why must it go to finance when sales staff are the ones selling?

**Answer: it should not.** Finance's job is to confirm that the money arrived. Once that is done, spending it is part of the sale.

| Question | Who answers it | When |
|---|---|---|
| Did the money really arrive? | Finance, the statement or the M-Pesa system | Once, when it is paid |
| Does the customer want to use it on this order? | Sales staff, with the customer | At the sale |
| Is it being used at another branch? | A second person at the selling branch | At the sale |
| Should it be paid back? | Finance, with a director's approval | Only when asked |

Today only finance can do it, for two reasons in the code:

- Using a balance means re-allocating the old payment, and that needs `finance.manage`, which sales roles do not hold.
- The invoice does not exist at the time of the sale. It is drafted from the delivery, and finance issues it later. So there is nothing to put the balance on yet.

**The fix: a balance hold.** Sales staff set the money aside for the order. When the invoice is issued, Medina applies it automatically. Finance does nothing.

### The new flow

1. A salesperson opens an order for a chemist. Medina shows: **"KES 2,000 available to use"**.
2. They ask the customer, choose the amount and press **Use balance**. They record who at the customer agreed.
3. Medina holds KES 2,000 for that order. Nobody else can use it.
4. The order goes out as normal. The customer pays only the difference.
5. When finance issues the invoice, Medina puts the KES 2,000 on it in the same step.
6. If the order is cancelled, the money goes back to the customer's available balance.

---

## 2. Decisions

| ID | Decision | Source |
|---|---|---|
| FR1 | A balance is never used by itself. A staff member confirms each use | Owner |
| FR2 | Sales staff can do this at the sale, without finance | Owner's question; section 1 |
| FR3 | A balance made at one branch can be used at another, with a confirmation | Owner |
| FR4 | Each branch has its own Safaricom till | Owner |
| FR5 | One Gulf paybill for all branches, with a separate account for each branch | Owner |
| FR6 | One customer has one account across the company, as today | Existing code |
| FR7 | Only confirmed money can be used by sales staff | Proposed |
| FR8 | The FR3 confirmation is given by whoever holds the **Balance approver** role at the selling branch. Heads of branch have the right by default; an admin can also give the role to a salesperson. The branch that received the money is told, but does not have to approve | Owner |
| FR9 | M-Pesa payments are checked in two stages: first a small app on Medina's own phones reads the confirmation messages; later Safaricom Daraja does it for the tills | Owner |
| FR12 | On a delivery, the driver sends no codes. The payment reaches the company phone, the seller clicks **Confirm**, and the driver sees **Paid** | Owner |
| FR11 | Most sales are paid **on delivery**; some customers have credit terms. Deposits are rare | Owner |
| FR10 | At the counter, the seller asks the customer for the M-Pesa code as the final confirmation. On a delivery the code is needed only when a payment could belong to more than one order (FR12) | Owner |

---

## 3. What UAT does today

| Area | Today | Change |
|---|---|---|
| One account per customer, all branches | Works | Keep |
| One payment clearing invoices from several branches | Works, oldest first | Keep |
| Overpayment kept on account | Works | Keep |
| Using it on the next invoice | Finance must re-allocate by hand | **Build holds** (section 4) |
| Payment screen text | Says the money "is used against the next invoice" | **Correct it.** `RecordPaymentPage.tsx` |
| Cash | One cash till for each branch | Keep, add daily closing |
| M-Pesa | One account for the whole company | **One per branch** (section 5) |
| Bank | One account for the whole company | **One Gulf account per branch** |
| Statement import, matching, splits | Works per account | Keep, add branch |
| Branch on money matched from a statement | The customer's home branch | **The branch that owns the account** |
| Repeated payment code | Stops and asks | Keep |
| Checking a code typed at the counter | Trusted until a statement arrives | **Show as unconfirmed** |
| Refund | None. One screen mentions it, but it cannot be done | **Build** |
| Till counting and banking | None | **Build** |
| Payment on delivery | Nothing records money collected at the door | **Build** |
| Cash customer collecting before paying | No check found | **Build** |
| VAT class | An unclassified product takes the default class | **Remove the silent default** |

Two facts to design around:

- The database allows a branch only on **cash** accounts and journals (`finance_accounts_cash_branch`, `finance_journals_cash_branch`). Both checks must be widened for M-Pesa and bank.
- When no account is chosen, a payment uses the **first** active M-Pesa or bank account (`pick_journal`). With 11 tills that would be wrong most of the time.

---

## 4. Balance holds

### 4.1 Which money can be used

| Payment | Confirmed when |
|---|---|
| Cash | The branch records it and prints the receipt |
| M-Pesa to a till, or through the Gulf paybill | Medina has its own proof of the money (the payment checker app, a Safaricom notice or a statement line) **and** the seller has matched it to the customer's code (section 5A). If the app is down, a second person checks (4.5) |
| Direct bank transfer | It matches a line on that branch's Gulf statement |
| Cheque | The cheque is marked **cleared**. Received or banked is not enough |
| Credit note left on account | It is approved and posted |

Work this out from existing records (`statement_lines`, `statement_line_payments`, `cleared_on`). Do not store a second copy that could disagree.

Show the customer's money as three figures:

- **Available:** confirmed, and not held.
- **Held:** set aside for named orders.
- **Waiting for confirmation:** recorded, but not yet seen in a statement.

### 4.2 Rules

1. A hold names one customer, one order, one amount and the payment or credit note it comes from. One order may draw on several.
2. Holds on a payment can never exceed what is left of it. Two people cannot hold the same money, even at the same moment.
3. The hold is at most the value of the order including VAT.
4. When the invoice is issued, the hold is applied in the **same transaction**, up to what the invoice owes. If the order is invoiced in parts, the rest waits for the next invoice.
5. Anything left after the last invoice is released.
6. Cancelling or reducing the order releases the hold in the same transaction.
7. Finance cannot re-allocate held money without releasing the hold first, with a reason.
8. Reversing a payment that has a hold shows which orders depend on it and asks finance to confirm. The hold ends and the order goes back to its credit or payment check. If the goods have left, the amount simply becomes owed.
9. If the customer has an **overdue** invoice, show it before the hold is made. Using the money on a new order instead needs the head of branch's approval and a reason.
10. Holding a balance does not raise the credit limit. The credit check already counts money on account, so do not count it twice.
11. A draft order's hold ends after 4 hours, the same as stock held for approval. A confirmed order keeps it until invoiced or cancelled. The time is a setting.

### 4.3 Using it on an invoice that already exists

If the customer has an unpaid invoice, the salesperson can use the available balance on it at once. The same confirmation and branch rules apply. This makes a normal match, with no hold.

### 4.4 Using it at another branch

Example: the chemist overpaid in Mombasa and is buying in Nakuru.

1. Nakuru sees: "KES 2,000 available, received at **Mombasa** on 12 Dec, receipt RCP-2026-00877".
2. The salesperson asks to use it.
3. A Balance approver at Nakuru confirms. By default that is the head of branch. A salesperson who has been given the role may confirm their own request, as a separate step; it is logged as self-confirmed and shown on the head of branch's daily list.
4. Mombasa gets a notice. It has nothing to approve.
5. The hold works as in 4.2.

**No money moves between bank accounts.** The cash stays in Mombasa's account and the customer's debt in Nakuru is settled. Both are the same company. Add a monthly report, **"Balances used at another branch"**, so branch results can be explained.

A setting, `balance.approver_must_differ`, can require a different person. Default: off, because the money is the customer's own, is already confirmed, and stays in the company. It never applies to refunds, which always need two people.

### 4.5 When the payment checker app is not working

A customer has paid and wants the goods now, but Medina has not seen the money. Someone other than the person who recorded the payment checks Medina's own till messages, or the bank account, then marks it **checked**. They must see the money in Medina's till, not on the customer's phone, because payment messages can be faked.

The payment is still matched to the statement later. If it never appears, it goes on the exceptions list (section 7).

### 4.6 Proposed data

`customer_balance_holds`: id, organization, customer, order, source line (the credit's open item), amount, applied amount, status (`awaiting_approval`, `held`, `applied`, `released`), receiving branch, selling branch, customer's person who agreed, requested by and when, approved by and when, release reason, version.

Guards in the database:

- Live holds on a source line never exceed its balance due.
- The hold's customer matches the source line and the order.
- A hold across branches needs an approver who holds the right at the selling branch; the row records whether they were also the requester.
- `finance_matches` refuses to use held money except through its own hold.

Hook points: `issue_invoice` in `infrastructure/src/postgres/invoicing.rs` (use the existing `match_in`), order cancel and change in `sales_orders.rs`, `reallocate` and `reverse_payment` in `customer_payments.rs`.

---

## 5. Branch payment accounts

### 5.1 What each branch has

| Account | Type | What the customer enters | Where it appears |
|---|---|---|---|
| Branch cash till | Cash | Nothing | Medina receipt |
| Branch Safaricom till | M-Pesa Buy Goods | Till number and amount only | That till's statement |
| Branch Gulf account | Bank, paid through the shared paybill | The paybill, then **that branch's account number** | That account's bank statement |

**Known so far (from the owner):** paybill `985050`; Nairobi branch Gulf account `0900364801`. Load these as Nairobi's settings. The other branches stay `DEMO`.

For 11 branches that is 33 accounts. The warehouse does not sell, so it has none. In the UAT code Nairobi is still the site `MAIN`; if the warehouse plan splits it, the accounts belong to the **Nairobi branch**.

### 5.2 Customers cannot type their Medina code

- **A till has no account field.**
- **On a bank's paybill, the account field holds the bank account number.** If the customer types their Medina code there, the payment may fail or go astray.

So the code-based automatic matching in UAT will rarely work with these accounts. Medina needs other ways to know who paid:

| Order of trust | How |
|---|---|
| 1 | The **M-Pesa code** the customer gives the seller, matched to the payment Medina received (section 5A). This is the main method |
| 2 | An open order for exactly that amount at that branch: **suggest**, never decide |
| 3 | The payer's phone or name matching a saved contact: suggest. Statements may hide part of the number |
| 4 | Finance picks the customer, or splits the money between several |

Two rules follow:

- Every sales role that talks to customers asks for the M-Pesa code and enters it on the order.
- Save the phone numbers a customer usually pays from. One person may pay for several chemists, so a phone match is only ever a suggestion.

**Worth asking the bank or Safaricom:** can Medina have its own paybill where customers type their Medina code, or can Gulf add a customer code after the account number? Either would make most matching automatic.

### 5.3 Settings, managed by an admin

Settings → **Branch payment accounts**: branch, type, name shown to staff, till number or bank account number, paybill, active, start date.

- A change needs a second person's approval. A wrong number sends customers' money to a stranger. Follow the existing proposal pattern used for pricing and finance settings.
- Demo values look real but cannot receive money, and are marked `DEMO` everywhere they appear.
- Invoices, quotations and WhatsApp messages print the **selling branch's** till and Gulf account. Refuse to print a `DEMO` number on a customer document in production.
- The paybill `985050` was confirmed by the owner. It belongs to Gulf African Bank and is shared by all its customers, so the **account number** is what sends the money to the right branch. Check every digit twice.

### 5.4 Changes in the code

1. Widen both branch checks so M-Pesa and bank accounts can name a branch.
2. Create a till and a Gulf account with journals for each branch, and for each new branch.
3. Keep the existing `MPESA` and `BANK` accounts as history. Close them to new payments after the change-over date. Journals cannot be edited, so add new ones; do not convert the old.
4. `pick_journal` picks the account of the **branch and method**. If there is none, refuse with a clear message. Never fall back to another branch.
5. Money matched from a statement takes the branch of the account, not the customer's home branch.
6. If a customer pays the wrong branch's till, record it where it arrived. It still counts on their one account.
7. Counter staff see only their own branch's accounts.

---

## 5A. Payment checker

### 5A.1 The idea

| Step | Who | What happens |
|---|---|---|
| 1 | Customer | Pays the branch's till or Gulf account |
| 2 | Payment checker app | Reads the message **Medina** receives and sends the code, amount, time and account to Medina |
| 3 | Medina | Shows "KES 2,040 received at Nairobi, 10:29. Waiting for a customer" |
| 4 | Seller | Asks the customer for the code and types it on the order |
| 5 | Medina | Checks code, amount, account and that it was never used before. Then: **Confirmed** |
| 6 | Finance | The daily statement proves it a second time |

Step 4 does two jobs: it is the sanity check, and it tells Medina **which customer** paid. A till payment cannot say that by itself.

### 5A.2 Whose message counts

There are two messages for each payment. They are not equal.

| Message | On whose phone | Can it prove payment? |
|---|---|---|
| "... Confirmed. Ksh2,040.00 **sent to** Gulf African Bank-Paybill for account ..." | The **customer's** | **No.** Text can be edited or faked. Use it only to read out the code |
| The notice that money was **received** | **Medina's** phone for that till or bank account | Yes, as first proof |

The sample supplied by the owner is the first kind. It is useful: it shows the code, amount, account and time a customer can give. **The app must be built on the second kind.**

- **Safaricom till:** Safaricom sends an SMS to the till's notification line for each payment. The app runs on the phone holding that line.
- **Gulf account:** the bank must send an SMS alert to a Medina phone when money arrives. **Confirm with Gulf that each branch account can have this**, and whether the alert carries the M-Pesa code. If it does not, the app can show only amount and time, and the statement remains the proof.

### 5A.3 The app

A small Android app, one phone for each branch. iPhones do not let apps read SMS.

1. An admin pairs the phone with one branch and its till and Gulf account. Pairing can be cancelled at any time.
2. It reads only messages from the approved senders, such as `MPESA` and the bank. It ignores all others and never uploads them.
3. It sends: code, amount, time, account and payer name if shown. **Remove the account balance** before sending or saving.
4. With no internet, it keeps messages and sends them later. The same message sent twice makes one record.
5. It checks in every few minutes. Medina warns the branch if the phone has been silent for 10 minutes during opening hours.
6. A message it cannot read goes to a "Not understood" list for finance. It never guesses.
7. Message patterns are kept on the server, so a change of wording does not need a new app.
8. The app cannot confirm a payment, choose a customer or spend anything.

**Installing it.** Google restricts apps that read SMS, and Android may block one that is downloaded from a link. Plan to give it out as a **private app through managed Google Play**, on phones Medina owns. Try this on one phone before building the rest.

**The phone matters.** It must be a company phone kept at the branch, with a screen lock. If a till's notification line is somebody's personal number, change the line first.

### 5A.4 The seller's check at the counter

For deliveries, use the shorter flow in section 6.

1. The seller types the code the customer reads out. Copying the customer's full message is allowed: Medina picks out the code, amount and account, then throws the rest away.
2. The seller sees that a payment is waiting and its amount, but **not its code**. Otherwise the check proves nothing.
3. Results:

| Result | What the seller sees |
|---|---|
| All agree | **Confirmed**, linked to this customer and order |
| Code found, amount differs | The real amount received, and what is left to pay or goes on account |
| Paid to another branch | Which branch received it. It still counts for the customer |
| Code already used | Refused, with who used it and when |
| Not received yet | "Not seen yet." Wait, or use 4.5. Never release goods on the customer's message alone |

4. After five wrong codes, the seller is stopped and the head of branch is told.
5. A payment with no customer by closing time goes to finance's list.

### 5A.5 Reading the messages

This pattern was tested on the owner's sample (customer's message, paybill). The fixture below has a made-up code and no balance:

```
QA00TEST01 Confirmed. Ksh2,040.00 sent to Gulf African Bank-Paybill for account 0900364801 on 6/10/26 at 10:29 AM ...

^([A-Z0-9]{10}) Confirmed\.\s*Ksh([\d,]+\.\d{2}) (?:sent|paid) to (.+?)(?: for account (\S+))?\.? on (\d{1,2}/\d{1,2}/\d{2}) at (\d{1,2}:\d{2} [AP]M)
```

The date is **day/month/year**: 6/10/26 is 6 October 2026. The transaction cost is paid by the customer and is not part of the payment.

**Still needed from the owner:** one real message *received* on a till's notification line, and one alert *received* from Gulf for account 0900364801. The receiving patterns must not be written from guesses.

### 5A.6 Later: Safaricom Daraja

| Account | Can Daraja report payments? | Long-term answer |
|---|---|---|
| Branch tills | Yes. Payment notices are registered against Medina's own till numbers | Daraja replaces the app for tills |
| Gulf paybill 985050 | **Not by Medina.** The paybill belongs to the bank, so only the bank can register it | Ask Gulf for a payment notification service or API. Keep the app until then |

Build one "payment received" record that the app, Daraja, the bank and statements all feed. Changing the source must not change the seller's screen.

---

## 6. Payment methods in one sale

One customer may pay for one order in several ways. Build one **Take payment** screen where staff add lines until the order is covered:

| Line | Example |
|---|---|
| Balance on account | KES 2,000, received at Mombasa |
| M-Pesa | KES 5,000, code matched |
| Cash | KES 3,000 |
| **Total** | **KES 10,000 of 10,000** |

- Each line becomes its own payment, saved together or not at all.
- Cash shows the change to give. If the customer leaves the change, it goes on account.
- One receipt lists every method and the balance left.
- Pressing the button twice must not record it twice.

**Money paid before the invoice.** Record it on the customer's account and hold it for the order, using section 4. Then one mechanism covers deposits, prepayment and old balances. See the VAT question in section 10.

### Payment on delivery (the normal case)

Rule: **goods may travel unpaid, but they are not handed over unpaid.**

| Step | Who | What happens |
|---|---|---|
| 1 | Customer | Checks the goods, then pays the branch's till or Gulf account |
| 2 | Company phone | Receives the message; the app sends it to Medina (5A) |
| 3 | Seller | Gets an alert: "KES 9,400 received. Matches **Al-Noor Chemist**, order SO-00483". Clicks **Confirm** |
| 4 | Driver | Sees **PAID** in green on the run page, and hands over the goods |

The driver sends nothing, and never relies on the customer's screen.

**How Medina picks the order**

| What Medina finds | What the seller does |
|---|---|
| One unpaid delivery out today from this branch, for exactly this amount | One click: **Confirm** |
| Two or more with the same amount | Chooses the order, and types the last 4 characters of the customer's code. The driver or customer reads them out |
| Amount too low | Confirms it. The driver sees "KES 500 still to pay" |
| Amount too high | Confirms it. The extra goes on account |
| No match | It stays in the waiting list. Search by customer |

- Show the payer's name or phone if the message has it, as a help only. The payer is often not the chemist's own name.
- Any seller on duty at the branch can confirm, so one busy person does not hold up a truck. An alert repeats after 2 minutes and goes to the head of branch after 5. Both times are settings.
- A payment can be confirmed for one order only. An undo needs a reason, and is refused after the goods are handed over.
- Medina suggests; a person confirms. Confirming exact matches automatically can be considered later, once a month of results shows no wrong matches.

**What the driver sees.** A page for that run, opened on the driver's phone from a private link or QR code. For each stop it shows the customer, the amount due, and **WAITING**, **PART PAID** or **PAID**. It updates by itself.

- No account or password is needed. The link works for one run only, ends when the run closes, and can be cancelled if a phone is lost.
- It is read-only and shows no phone numbers, balances, costs or other runs.
- This changes BD-49 slightly: drivers still do not sign in, and the branch still records delivery outcomes. Record the change as a new decision.
- With no signal, the driver calls the branch, and the seller reads the status from Medina.

**Other cases**

1. The customer refuses some goods: the branch changes the amount due first, so the driver sees the new figure before the customer pays.
2. **Cash:** the driver gives a numbered receipt and hands the money in the same day. The branch records it by customer. Medina shows the cash each driver should bring back and any shortage.
3. No payment: the goods come back. The head of branch may allow the delivery on credit, with a reason, before the driver leaves.
4. The app or phone is down: use the hand check in 4.5.
5. Record the outcome, issue the invoice for what was delivered and match the payment **on the same day**. Then delivery, invoice and payment share one VAT date.

UAT today: a delivery outcome does not record whether money was collected, and finance issues the invoice as a separate step. Build:

- "Collected" on each delivery stop: method, amount, code.
- A driver's run summary: expected, collected by method, difference.
- A same-day list for finance: delivered and paid, but not yet invoiced.

**Collected at the branch:** a customer on cash terms pays before the goods are handed over. Check this in `hand_over`, not only on screen. The head of branch may release early with a reason, and it appears on the daily exceptions list.

**Customers with credit terms** keep the existing credit check.

---

## 7. Daily reconciliation

### 7.1 Each branch, at closing

1. **Cash:** the cashier counts without seeing the expected amount first. Medina then compares:
   `opening + cash received − refunds − cash banked = expected`.
2. A difference needs a reason and the head of branch's approval. It is posted to a cash differences account.
3. **Banking:** record cash taken to the bank, with the deposit slip. It stays "in transit" until the Gulf statement shows it.
4. **Till:** compare M-Pesa payments recorded today with the till's statement.
5. The day closes when each account agrees or has an explained exception.

### 7.2 Finance, every morning

One page for all branches:

| Branch | Cash | Till | Gulf | Unmatched money in | Recorded but not in statement | Day closed |
|---|---|---|---|---|---|---|

Open items that need a person:

- Money in a statement with no customer.
- A payment recorded, but missing from the statement after one working day.
- A different amount from the one recorded.
- The same code used for two customers.
- Cash banked but not in the bank after two working days.
- Goods released before payment.
- Delivered and paid, but not invoiced.
- Cash still with a driver.

### 7.3 Moving money between Medina's own accounts

Moving till money to Gulf appears in **both** statements. Today finance can only set those lines aside. Build a simple **transfer between accounts**, which finance records once and Medina matches to both statement lines. Bank and till charges go to the existing Bank charges account. Neither is ever counted as a customer payment.

### 7.4 Month end

Extend the existing checklist: every branch day closed, no old unexplained exceptions, and each till and Gulf account agreeing with its statement's closing balance.

---

## 8. Refunds

1. Sales or finance requests it: customer, amount, reason and where to send it.
2. Only confirmed, unheld money can be refunded.
3. Warn if the customer has unpaid invoices, and offer to use the money there first.
4. Finance prepares it and the director approves. Nobody approves their own.
5. M-Pesa or bank refunds go to the customer's saved, checked number or account. Prefer the way they paid.
6. The refund is posted, matched to the original payment, and later matched to the statement as money out.
7. Refunds are never made by reversing the payment. Reversal is only for mistakes and bounced cheques.

A small cash refund limit for heads of branch can be a setting. Default: none.

---

## 9. Permissions, screens and links to other work

### Permissions (names are proposals)

| Action | Sales clerk, telesales | Head of branch | Finance officer | Director |
|---|---|---|---|---|
| See available balance | Yes | Yes | Yes | Yes |
| Use it at the branch that received it | Yes | Yes | Yes | – |
| Ask to use it from another branch | Yes | Yes | Yes | – |
| Confirm use from another branch | Only with the Balance approver role | Yes | – | Yes |
| Use a balance despite overdue invoices | – | Yes, not own request | – | Yes |
| Record cash or till payment | Clerk | Yes | Yes | – |
| Match a customer's code to a payment | Yes | Yes | Yes | – |
| Mark a payment checked by hand (4.5) | Not own | Not own | Yes | – |
| Pair or cancel a payment checker phone | – | – | Propose | Approve |
| Close the branch day | Count only | Yes | View | View |
| Import and match statements, re-allocate | – | – | Yes | – |
| Refund | Ask | Ask | Prepare | Approve |
| Change payment accounts | – | – | Propose | Approve |

New: `customers.balance.use` and `customers.balance.approve` (both per branch), `finance.till.close` (per branch), `finance.refund.request`. Sales roles still do **not** get `finance.manage`.

**How the role is given.** In UAT, a role's permissions are fixed in the database and there is no screen to edit them, but an admin can give a user more than one role and choose their branches. So add a small role, `balance_approver`, that holds only `customers.balance.approve`. Give that permission to `branch_manager` as well, for the default. No role editor is needed.

### Screens

| Screen | Change |
|---|---|
| Order form and review | Available balance, **Use balance**, amount still to pay |
| Take payment | New, sections 5A.4 and 6 |
| Payments waiting, with one-click Confirm | New, section 6 |
| Driver's run page | New, read-only, section 6 |
| Payment checker app and its status page | New, section 5A |
| Customer → Account | Available, held and waiting figures; which orders hold what |
| My Tasks | Requests to confirm for the head of branch |
| Payment recording | Correct the "next invoice" text; choose the branch's account |
| Close the day | New, for phone and desktop |
| Daily reconciliation | New, for finance |
| Refunds | New |
| Settings → Branch payment accounts | New |

### Links to the warehouse plan

- Both plans need the 11 real branches. The `real-branches` git branch has them and is not yet in `UAT`. **Combine those first**, then start both plans from the result.
- If Nairobi is split from the HQ warehouse, give the payment accounts to the Nairobi branch.
- Sales served from HQ stock are still paid to, and invoiced by, the Nairobi branch.

---

## 10. Questions

| # | Question | For | Default |
|---|---|---|---|
| 1 | Till numbers for all branches, and Gulf account numbers for the other 10? | Owner | `DEMO` values |
| 2 | One message **received** on a till's line and one alert **received** from Gulf, plus one statement from each, with names hidden? | Owner | Build the app's shell; do not go live |
| 3 | Can Gulf send an SMS alert for each branch account, with the M-Pesa code? Does it offer a payment notification API? | Owner, with the bank | Assume no; rely on statements for Gulf |
| 4 | Does each branch bank its cash into its own Gulf account? | Owner | Yes |
| 5 | Confirm the VAT rules in sections 10A and 10B, and approve a VAT class for every product | **Accountant** | Unclassified products cannot be sold |
| 6 | Which accounts should cash differences, cash in transit and refunds use? | **Accountant** | New accounts, listed in settings |
| 7 | Do branch profit reports need an entry when a balance crosses branches? | **Accountant** | Report only, no entry |
| 8 | Should an old unused balance expire? | Owner and accountant | Never |

---

## 10A. VAT on deposits and balances

**Accountant to confirm before F4.** This is the working rule, not tax advice.

KRA sets the VAT date (tax point) at the **earliest** of: goods delivered, invoice issued, or payment received for that supply, in whole or in part ([KRA](https://www.kra.go.ke/images/publications/VAT_8112023.pdf)).

| Case | Is it payment for a particular supply? | Working rule |
|---|---|---|
| Customer overpays by mistake; the extra stays on account | No order is named | No VAT, no invoice. It is money Medina owes the customer |
| Deposit for an order of **exempt** medicines | Yes | No VAT is due on exempt goods |
| Deposit for an order with **taxable** goods | Yes | VAT may be due on the day the deposit arrives. Invoice the same day, or follow the accountant's method |
| An old balance is held for a taxable order | It becomes payment for that order | Treat like the row above |

Build:

1. Keep two kinds of money apart: **on account** (no order) and **held for an order**.
2. When money is held for an order with taxable lines, show finance "VAT date may be today". Do not create an invoice by itself.
3. Report each month: money held for taxable orders that are not yet invoiced.
4. Aim to deliver and invoice in the same month as the deposit.
5. A quotation or pro forma is never shown as a tax invoice.

With payment on delivery as the normal case, these situations should be uncommon.

## 10B. VAT class of each product

**The class belongs to the goods, not to the seller.** The VAT Act exempts "the supply or importation" of the goods it lists, so an exempt medicine is exempt when an importer, a wholesaler or a chemist sells it.

| Class | VAT on the sale | Can Medina claim back VAT on its costs for these goods? |
|---|---|---|
| **Exempt** | None | No. That VAT becomes part of the cost |
| **Zero-rated** | 0% | Yes |
| **Standard** | 16% | Yes |

### The rules in short

1. Every product has one of three classes: exempt, zero-rated or 16%.
2. There is no automatic 16%. A new product is "Not classified" and cannot be sold until its class is approved.
3. Classify by HS code (the customs code), never by guessing from the name. The accountant checks one spreadsheet, and a second person approves it.
4. The invoice says "Exempt", not "VAT 0%".
5. One invoice may hold exempt and 16% lines. VAT is added only to the 16% lines.

Exempt and zero-rated look the same to the customer but are **not** the same in the books or in the VAT return.

KRA's [July 2026 list](https://www.kra.go.ke/images/publications/List-of-Goods-and-Services-Listed-in-First-and-Second-Schedule-of-the-VAT-Act-TIMS---July-2026.pdf) is by tariff (HS) code. In it, the medicines, vaccines, dressings, syringes and sanitary towels are marked **exempt**, and no medicine is zero-rated. Gloves and cosmetics were not found in it, so treat them as standard until the accountant says otherwise. Food supplements appear under one code only: check each product. **This was read through a summary; the accountant must check the list itself.**

### Today

UAT supports all three classes, with rates by date and exceptions for single products. The weak point is the **default class**: any product nobody has looked at takes it, and the demo default is 16%.

### Change

1. **No silent default.** A new product is "Not classified". It can be received and stored, but not sold or invoiced.
2. Each product stores: class, HS code, KRA item code, reason, who set it, who approved it, start date.
3. First load by spreadsheet: export all products, suggest a class from the HS code, the accountant reviews, a second person approves.
4. Never guess from the product's name.
5. Changing a class takes effect from a date. Issued invoices keep the class they were issued with; corrections go by credit note.
6. When KRA publishes a new list, compare it with the products and show the differences. If taxable goods become exempt while in stock, section 17A of the Act may require paying back VAT already claimed: warn finance.
7. An invoice shows each line's class and the totals for each class. Exempt lines say **"Exempt"**, not "VAT 0%".
8. eTIMS must receive the matching tax category. Test one invoice holding exempt and taxable lines.

### Cost and price

- VAT that cannot be claimed is part of the cost. UAT's landed cost leaves out "recoverable VAT", which is right, but staff must know that VAT on freight or clearing for exempt goods is **not** recoverable and belongs in the cost.
- **Example:** exempt medicine bought for KES 100,000, with transport of KES 5,000 plus KES 800 VAT. The true cost is **KES 105,800**, not 105,000. A price worked out from 105,000 loses the 800 on every delivery. ([Explanation of VAT on exempt supplies](https://smartvatkenya.co.ke/resources/vat-rates-kenya/))
- Build: when a landed cost is entered with VAT, Medina looks at the class of the goods. Exempt: add the VAT to the cost. Standard or zero-rated: keep it out. For a delivery with both, share the VAT in the same proportion as the transport cost.
- Selling prices are stored without VAT. For an exempt product, that price is the full price.
- VAT on shared costs such as rent and fuel can be claimed only in part: taxable sales ÷ all sales (section 17(6)). Give the accountant a monthly report of sales by class.

---

## 11. Phases

### F0: Prepare
- [x] Combine `UAT` and `real-branches` (done on `GS1-Medina`, 24 Dec 2026).
- [ ] Confirm section 3 by running the existing tests, and list corrections.
- [ ] Record decisions and write the ADR.

**Done when:** the owner approves the corrected facts.

### F1: Branch payment accounts
- [x] Section 5.3 and 5.4, with `DEMO` values for 11 branches.
- [x] Correct the "next invoice" text.
- [x] Owner's change (24 Dec 2026): every branch starts with dummy (`DEMO`) till and Gulf numbers, and the branch's head or manager sets the real ones in Settings, Branch payments, with a reason and a kept history. This replaces the two-person approval below; go-live stays refused while any `DEMO` number is left.

**Done when:** a Nakuru M-Pesa payment can only go to Nakuru's till; a missing account is refused, not redirected; old payments and totals are unchanged; one person cannot change a till number alone.

### F2: Payment checker and confirmed money
- [ ] Test on one phone first: can the app be installed and read the till and Gulf messages? (Owner: needs a company phone, managed Google Play and Gulf's SMS alerts.)
- [x] One "payment received" record, its status page, and the seller's code check (5A). Server side built (25 Dec 2026): phones proposed by finance and approved by the director with a one-time pairing code, approved senders, patterns kept on the server, the "not understood" list, the silent-phone warning, five wrong codes stop a seller (My Tasks for the head of branch). Until the Android app passes the one-phone test, `medina phone-sim` acts as the phone through the same calls.
- [ ] The Android app itself (5A.3): waits for the one-phone test above.
- [ ] The receiving patterns: need one real till "received" message and one real Gulf alert from the owner (5A.5). None are seeded; a pattern is saved only with a real message it reads.
- [x] Available, held and waiting figures; hand check for when the app is down (4.5). Held is 0 until F3.

**Done when:** a till payment shows in Medina within a minute; the seller's correct code confirms it and a second use is refused; a pasted customer message with no matching receipt never confirms; an uncleared cheque is not available; a silent phone raises a warning; messages from other senders never leave the phone.

### F3: Balance holds
- [x] Sections 4.2 to 4.6, order screens, My Tasks. Built 25 Dec 2026 (ADR 0019, BD-62). Notes: holds are made on confirmed orders and orders waiting for approval, not drafts (a draft has no value to hold); the 4-hour limit (4.2.11) is the order's own stock hold, so its expiry releases the holds; the receiving branch's notice (4.4 step 4) is the holds list filtered by receiving branch plus the monthly report, with no separate notification; finance's re-allocation is stopped by a database guard (`BALANCE_HELD`) and a payment reversal asks to release the named orders' holds (`PAYMENT_HAS_HOLDS`).

**Done when:**
- a salesperson without finance rights uses KES 2,000 on a KES 10,000 order, and the issued invoice shows KES 8,000 owed;
- two people trying to hold the same KES 2,000 at once: only one succeeds;
- cancelling the order makes it available again;
- a part-invoiced order uses the hold across both invoices, never more than its total;
- the Mombasa balance used in Nakuru needs someone with the Balance approver right; a salesperson can do it only after an admin gives them the role; and no money entry is posted between branches;
- finance cannot re-allocate held money by accident.

### F4: Take payment and payment on delivery
- [x] Section 6. Built 27 Dec 2026 (ADR 0021, BD-64, BD-65). Notes: the gate applies to customers on cash terms; payments taken for an order are held for it through balance holds (ADR 0019) and stay on account if undone; a driver's collection is recorded on the stop and taken in by the cashier later; alert levels are computed from the receipt's age, no task rows.
- [x] Payments waiting list with one-click Confirm, and the driver's run page (private link, no sign-in, polls every 5 s).
- [x] Product VAT classes (10B), BD-66. Unclassified products are refused once `vat.classes_required` is on (off until the accountant has classified every product; go-live blocked until then). Not built: checking HS codes against a KRA list.

**Done when:** one order is paid with balance, M-Pesa and cash in one step; a failure in one line saves none; a cash order cannot be handed over at the counter unpaid by any route, API included; an unpaid delivery can be loaded, but cannot be marked delivered without a payment or an approved exception; one click on an exact match turns the driver's page to PAID within 10 seconds; two deliveries of the same amount cannot be confirmed without the code; an old or cancelled driver link shows nothing; a driver's cash shortage is shown the same day; an exempt purchase of 100,000 with 5,000 transport and 800 VAT has a cost of 105,800; an invoice with one exempt and one 16% line charges VAT on the second only.

### F5: Daily closing and reconciliation
- [x] Section 7. Built 27 Dec 2026 (ADR 0023, BD-68 to BD-70). Notes: closing starts on `daily_close.start_date`, so earlier months are not blocked; a statement line moves a transfer by itself only on its reference and exact amount, the same amount alone is suggested; working days are Monday to Friday (public holidays are not known); statement closing balances are typed, not read from the files, until real statements confirm the layout; open items are computed on the page, no new My Tasks type. Accounts 1050 and 6910 wait for the accountant (question 6).

**Done when:** a KES 500 cash shortage is found, explained and approved; till money moved to Gulf matches both statements and is not counted as a sale; every branch shows on one page.

### F6: Refunds
- [x] Section 8. Built 27 Dec 2026 (ADR 0024, BD-71 to BD-73). Notes: one refund gives back one payment, from the branch that received it; its money is set aside from the moment it is asked for; M-Pesa numbers and bank accounts are saved on the customer and checked by someone else; the head of branch's cash limit is per customer and day, empty by default; Medina records the sending, it does not send the money; a month does not close with a refund still open. Accounts wait for the accountant (question 6).

**Done when:** held money cannot be refunded; the preparer cannot approve; the customer statement shows the payment and refund clearly.

### F7: Safaricom Daraja for the tills (only after F1 to F6 work)
- [ ] Safaricom payment notices for each till, feeding the same "payment received" record, behind an adapter, switched off by default.
- [ ] Store the raw notice first, then process it. The same notice twice makes one record. Never trust a notice without checking its source.
- [ ] Use the same matching rules. Keep the statement import: it stays the final check.

**Done when:** sandbox payments appear on the right branch in under a minute, and a lost notice is caught by the daily statement.

---

## 12. One test that covers the owner's story

1. Chemist A owes KES 10,000 at Mombasa and pays KES 12,000 to Mombasa's till. The app reports the money, and the seller matches the customer's code.
2. The payment is confirmed, the invoice is paid, and KES 2,000 is available.
3. Chemist A orders KES 9,000 of goods at Nakuru. Sales asks to use the KES 2,000, and Nakuru's Balance approver confirms.
4. The customer pays KES 4,000 to Nakuru's till and KES 3,000 in cash.
5. The goods are delivered and the invoice is issued. It is fully paid.
6. Both branches close their day with no difference.
7. The customer's statement shows both invoices, all three payments and a zero balance.
8. Repeat steps 3 to 5, but cancel the order before delivery. The KES 2,000 is available again.

**Must always be true:** total owed minus total on account, for every customer, equals the receivables account; and the existing checks `stock_ledger_differences` and `finance_open_item_differences` return nothing.

---

## 13. First prompt for a coding agent

```
Read plans/pending/finance-revision.md, Backend/AGENTS.md,
plans/pending/finance.md and docs/adr/0017-finance-sub-ledger.md.
Do phase F0 only. Do not write feature code.
Check every row of section 3 against the code and the tests,
correct what is wrong with file and line references,
list your questions, then stop and wait for approval.
```
