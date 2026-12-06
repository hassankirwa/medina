# ADR 0013: Suppliers, purchase orders and goods receiving (core)

Status: accepted for development (2026-11-26, Braison). Implements the core of increment 7 for the 5 Dec prototype (BD-31). Follows PRD increment 7 and the Agent Instructions "Procurement and receiving". Depends on ADR 0010 (units), ADR 0012 (stock ledger) and BD-16 (who approves).

## Context

For the prototype, stock enters Medina only through goods received against an approved purchase order (BD-31): no opening balances are invented (BD-01). Suppliers are dummies, marked synthetic. The current system receives against the supplier's invoice and records batch and expiry on its lines (legacy scope, BD-36). A purchase order is drafted by procurement and approved by a second person, the director (access model).

Not in the core: supplier returns, supplier price lists and lead-time policies (BD-11), automated supplier messaging, accounts payable (BD-33), stock valuation and cost layers (BD-07).

## Decisions

### 1. Suppliers

- `suppliers`: code (unique per organization, the legacy code shape), name, payment terms in days, `blocked` with a reason, `synthetic` (true for every prototype supplier, shown on every screen), active, version. Contacts are rows of `supplier_contacts` (name, role, phone, email), replaced as a set when the supplier is edited.
- `supplier_items`: which SKU a supplier sells, in which purchase unit (an approved `sku_uoms` unit that can be bought), with the supplier's own item code and a preferred flag. One active item per supplier, SKU and unit.
- `procurement.supplier.manage` writes suppliers and their items; `procurement.po.read` or `.manage` reads them. Every change is versioned (`expected_version`) and audited. There is no maker-checker on suppliers: purchase orders, which commit money, are approved instead.
- A blocked or inactive supplier gets no new purchase order. Existing orders can still be received or closed.

### 2. Purchase orders

- A purchase order belongs to one supplier and one **receiving site** (a branch; usually the main warehouse). Lines name a SKU, a purchase unit (the approved `sku_uoms` version, snapshotted with its conversion), a whole ordered quantity of that unit, and optionally an agreed unit price in KES (fixed decimal, a reference for the supplier invoice, not a valuation; BD-07).
- Lifecycle: `draft` → `submitted` → `approved` → `issued` → `partially_received` → `received`; or `cancelled`; or `closed` (short-closed with a reason).
  - Draft lines can be edited (`expected_version`); a submitted order is frozen.
  - **Approval by a second person** (BD-16): `procurement.po.approve`, never by whoever drafted, edited or submitted the order (the catalogue's self-approval rule). The approver may send it back to draft with a comment.
  - **Issue** records that the order was sent to the supplier by hand (how and when). Nothing is sent automatically.
  - **Cancel** only before anything is received. After a receipt, the outstanding quantity is **closed** with a reason; received quantities are never removed.
  - `partially_received` and `received` follow from line quantities, never set by hand.
- Permissions: `procurement.po.draft` to draft, submit, issue, cancel and close; `procurement.po.approve` to approve or return; `procurement.po.read` to read.

### 3. Goods receipts

- A goods receipt is against one issued purchase order, at one location of its receiving site (active, not transit), with the supplier's document number (invoice or delivery note, BD-36 open; required) and the date received.
- Each line names a purchase-order line and gives, in that line's unit: the **ordered quantity received** and, separately, any **bonus quantity** (supplier's free goods), with the lot number and expiry as printed and an optional manufacture date. One order line may be received in several lots and several receipts.
- **No over-receipt** (BD-37 open; development default zero tolerance): the received quantities of an order line, in base units, never exceed what was ordered. Bonus quantity does not count against the order; it is kept as its own quantity so that its cost treatment (zero-cost or allocated, BD-07) can be applied when valuation exists. Nothing in the core claims a cost.
- Lifecycle: `draft` (the clerk records lines, editable with `expected_version`) → `posted`. Posting, in one transaction: lock the purchase order, re-check the order is open and every line's outstanding quantity, post one ledger **receipt** (ADR 0012) with all quantities into **quarantine**, add the received quantities to the order lines and derive the order status, mark the receipt posted, audit.
- **Retries and races:** the receipt is the posting's source document, so a receipt posts once whatever is retried. Posting locks the purchase order row, as do close and cancel, so two receipts of the last units, or a receipt racing a close, cannot over-receive or receive against a closed order.
- Permissions at the receiving site: `inventory.receive.post` to record and post; the order needs only to be readable through it.

### 4. Quality release (BD-09 open: everything received is inspected)

- Until BD-09 decides which goods may skip inspection, every receipt goes into quarantine and cannot be sold.
- A verifier (`inventory.quality.release` at the site) decides each receipt line: **release** a quantity to `available`, or **hold** a quantity to `damaged` (or `expired`) with a reason. One decision posts one ledger bucket move. Released plus held never exceeds what the line put into quarantine.
- **Separation:** the verifier is never the person who posted the receipt (receiving clerk records, verifier checks; access model).
- An expired batch cannot be released (ADR 0012 refuses it); it can only be held.

### 5. Prototype data

Dummy suppliers carry `synthetic = true`. A development seed (not a migration) can create them; no real supplier names, codes or prices are committed.

## Implementation notes (step 7.2, 2026-11-26)

- Orders are numbered per organization from 1 without gaps (`purchase_order_numbers`, taken in the order's transaction).
- A line needs an active **supplier item** for its SKU and unit (`NOT_SUPPLIED` otherwise), so orders go only to suppliers known to sell the pack. Quantities are whole units in the unit's ordering multiple (`INVALID_UOM`). Prices are KES with whole cents.
- Lines are replaced as a set while the order is a draft. Submission re-checks every line: if the unit version or the supplier item changed since the line was written, it is refused (`LINE_OUT_OF_DATE`) and the lines must be saved again, so an approver always sees the factors that will be received.
- Submit, approve and issue need a supplier that takes orders (`SUPPLIER_BLOCKED`, `SUPPLIER_INACTIVE`); the supplier row is share-locked so a block waits for the order to commit.
- Steps (`POST /purchase-orders/{id}/{step}`) take an `Idempotency-Key` and lock the order row, so two approvals at once approve once and the other gets `INVALID_STATE`. Draft edits take `expected_version`.
- Makers are the drafter, the current submitter and everyone with a `created`, `updated` or `submitted` audit event on the order; none may approve (`SELF_APPROVAL`). The database also refuses an approver who is the drafter or the submitter.
- `cancel` is allowed up to `issued` (nothing received); `close` only from `partially_received`.

## Implementation notes (step 7.3, 2026-11-26)

- Receipts are numbered per organization from 1 without gaps (`goods_receipt_numbers`). A supplier document is recorded once per order, compared trimmed and ignoring case (`DUPLICATE_DOCUMENT`).
- Lines are in whole units of the order line's unit (a short delivery need not be in the ordering multiple); one line per order line and lot (lots compare as the ledger does). Receiving checks are made when the draft is recorded or edited, and again when it is posted: the location (an active, non-transit location of the order's site), the date (not after today at the site), the order line, and the quantity outstanding (`OVER_RECEIPT`).
- The ledger posting is written inside the receipt's own transaction (`post_in`, shared with the posting service), with the receipt as its source document. Ordered and bonus quantities of one lot become one ledger line into quarantine; the split is kept on the receipt line and the order line. Each receipt line records the ledger batch it went into.
- Posting locks the receipt, then the order (as close and cancel do), so two receipts of the last units, or the same receipt posted twice at once, post once; the others get `OVER_RECEIPT` or `INVALID_STATE`.
- The ledger converts with the unit's approved version. If it is no longer the version the order line snapshot (a new pack size approved after ordering), posting is refused (`UNIT_CHANGED`) rather than receive at a factor nobody approved for this order.
- Expired lots may be received; they wait in quarantine and cannot be released (ADR 0012), only held (step 7.4).
- Drafts cannot be discarded yet; an unwanted draft simply stays a draft. A discard (or cancel) action is a follow-up if clerks need it.
- `inventory.receive.post` is needed at the order's site to record, edit and post; `procurement.po.read` to read receipts.

## Implementation notes (step 7.4, 2026-11-26)

- A decision is made on one posted receipt line: `release` moves stock from quarantine to `available`; `hold` moves it to `damaged` (the default) or `expired`, with a reason. Each decision is a document of its own (`quality_decisions`) and the source of exactly one ledger bucket move at the receipt's location and the line's batch.
- The quantity is in the receipt line's unit unless another is given: any approved unit of the SKU, or its base unit, so part of a pack can be held. It is converted as the ledger converts it, before posting.
- Released plus held never exceeds what the line put into quarantine (its entry in the receipt's posting, ordered plus bonus), in base units (`OVER_RELEASE`). Decisions on one receipt are taken one at a time under a lock on the receipt; the database checks the same sum under a lock on the line.
- The person who posted the receipt is refused (`SELF_APPROVAL`), in the application and in the database. Anyone else with `inventory.quality.release` at the receipt's site may decide, including someone who also receives.
- `expired` is only for a batch that has expired at the site; an expired batch cannot be released (the ledger's `BATCH_EXPIRED`).
- Each line reports `received_base_quantity`, `released_base_quantity`, `held_base_quantity` and `undecided_base_quantity`; `GET /goods-receipts?awaiting_release=true` is the verifier's queue. Decisions are history: a mistake is corrected with a stock adjustment, not by changing a decision.

## Implementation notes (step 7.5, 2026-11-27)

- The walkthrough test (`tests/e2e/tests/walkthrough.rs`) goes over HTTP from a new medicine and a new supplier to stock in search: stewards add the medicine, the buyer orders, the director approves (the buyer is refused), the clerk receives into quarantine (on hand, not sellable), the verifier releases and holds (the clerk is refused), the agent's search shows the released stock, and the auditor sees who did each step.
- `medina dev seed` (development only) adds the same story as synthetic data, with orders left in each state the demo shows. It acts as the dev users through `identity::act_as_member`, which gives a member their roles' permissions at their branches without a token. Only the operator CLI calls it; the API still authenticates every request.
- The seed uses fixed idempotency keys, so a second run replays every step and creates nothing. All of its names are invented and marked; it uses no knowledge-base data.

## Implementation notes (step 7.6, 2026-11-30)

- Procurement responses name what their IDs point at, for the procurement screens: suppliers' items and order lines give the SKU's stock code and label; orders give the supplier's code and name; receipts give the order number, the order's supplier and the location; every `*_by` field has a `*_by_name` with the person's display name. The IDs stay, so existing clients keep working.
- The names come from one batched lookup per response (`application::names`, port `NameStore`), made after the use case has read the records with the caller's permission. Only IDs in those records are named, so a buyer sees who approved their order without needing `identity.user.read`; the display name is what the audit trail already shows to readers of the record.
- Every lookup is scoped to the organization; a user is named only as a member of it. A record a record points at always exists (foreign keys), so a missing name is an internal error, never a blank.

## Implementation notes (step 7.7, 2026-11-30)

- `GET /suppliers?q=` finds suppliers with a word of their code or name starting with the typed text; `GET /purchase-orders?q=` finds orders by number (exactly) or by a word of their supplier's code or name. Both combine with the other filters and paging.
- The text is checked and compared as on catalogue lists (`catalogue::list_text`, `catalogue_search_text` on both sides): trimmed, at most 100 characters, at least one letter or digit, case and punctuation ignored, a match starts a word. Pickers behave the same across the app.
- No index: the lists are small (tens of suppliers, hundreds of orders). An expression index can be added if they grow.

## Consequences

- Stock enters through one audited path: approved order → receipt in quarantine → release by a second person → available and visible in search (ADR 0012 step 3.4).
- The ledger refactor in step 7.3 lets a document post its stock inside its own transaction, so a receipt and its stock change commit together.
- Over-receipt tolerance, bonus cost treatment, inspection rules and the receiving document stay development defaults until BD-37, BD-07, BD-09 and BD-36 are decided.

## Implementation notes (pricing phase 2: receipt costs, 2026-12-06)

BD-07 is decided: moving weighted-average landed cost per SKU base unit, one pool per organization, moved when a goods receipt posts. The core's "nothing claims a cost" ends here for receipts.

- **Price of a line**: the supplier's price per order unit, VAT-exclusive and net of discounts. A receipt line may carry the invoice price (`unit_price`, whole cents); otherwise the order line's agreed price is used, which is therefore read as VAT-exclusive. A line receiving ordered goods with neither is refused at posting (`COST_UNKNOWN`, 409): the average is never moved by stock of unknown cost. Free goods alone need no price.
- **Bonus** (BD-37's free goods) counts in the base quantity at no value, lowering the unit cost: a discount in kind (IAS 2 deducts trade discounts). The pool is per SKU, so this is the same as spreading the paid value over every unit received.
- **Extra landed costs** (`landed_costs` on the draft: freight, duty, IDF, RDL, clearing, other; KES ex-VAT, at most 20) are entered by whoever may post the receipt (`inventory.receive.post` at its site) and replaced as a set while it is a draft. At posting they are spread over the lines by goods value in whole cents (largest remainder), so the shares add up exactly. A receipt whose goods have no value cannot take them (`landed_costs` validation error). Storage is never a landed cost.
- **Recorded with the posting**: each line's base quantity, price and source, goods value, share of charges, landed value and unit cost per base unit (6 places) go into `goods_receipt_line_costs` in the posting's transaction, while the receipt is still a draft; the table refuses later inserts, updates and deletes. The receipt shows them on each posted line (`cost`) and lists its `landed_costs`.
- **The average** moves in the same transaction, after the ledger posting: per SKU, in SKU order, under a row lock on `sku_costs`, with the organization's on-hand quantity (every bucket and site) read after the lock, so receipts of one SKU at two sites take turns. See the data dictionary for the formulas, the zero-stock rule and the reversal rule (a reversed receipt's posting takes its value back out, or leaves at the average when that is impossible).
