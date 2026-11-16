# Medina replenishment and procurement planning notes

Source: discovery notes pasted 16 Nov 2026. Part 1 analyses Sam's existing Excel buying rules against `rptStockandSalesValuationneo 10TH NOV 26.xls` (workbook not yet in the repository; counts below are as reported, not re-verified). Part 2 proposes the planning structure.

## Part 1: Sam's current buying analysis

Sam's formulas show that Medina already uses sales movement to decide what to buy and where stock is excessive. The calculated results in the workbook follow the rules he described.

The main point to clarify is the period represented by "sales." The formulas appear to treat it as one month's sales, but that period could not be confirmed from the report.

### How the current analysis works

| Step | What they do | Business meaning |
| --- | --- | --- |
| Match sales | Look up each item code in the profit analysis report and bring across units sold | Connect current stock with previous movement |
| Decide whether to buy | If stock is below sales ÷ 4, mark buy | Assuming monthly sales, flag stock with less than roughly one week's cover |
| Calculate order quantity | Sales − stock balance | Replenish towards one month's sales |
| Check excess stock | Compare stock with sales × 3, × 6 and × 12 | Flag stock exceeding approximately 3, 6 or 12 months of cover |

Example, ALCOF SYRUP 60ML: stock balance 113, sales 568.
- Weekly demand under their rule: 568 ÷ 4 = 142.
- Stock of 113 is below 142, so the decision is buy.
- Suggested order: 568 − 113 = 455.

So they trigger buying below one week's stock, then propose buying enough to reach one month's stock.

Excess example, ACECLOFENAC (ACEPAR SP): stock 31, sales 7, roughly 4.4 months of cover if sales are monthly. Flagged return in the 3-month column, ok in the 6- and 12-month columns.

### What the workbook shows (1,368 product rows)

| Finding | Count |
| --- | --- |
| Products with matched sales and calculated decisions | 913 |
| Products showing #N/A in sales and dependent calculations | 455 |
| Products marked buy | 190 |
| Products exceeding the 3-month threshold | 184 |
| Products exceeding the 6-month threshold | 109 |
| Products exceeding the 12-month threshold | 63 |

The excess counts overlap: a product above 12 months also exceeds 3 and 6 months.

Issues:
- **Missing sales are unresolved.** The 455 unmatched products need investigation. An unmatched item could have no sales in the period, a missing source record or a code mismatch. Treating all of them as zero sales would hide that distinction.
- **The order column produces negative quantities.** 370 results are negative because it calculates sales minus stock. Those indicate stock above the one-month target and should be presented separately from purchase quantities.

### Proposed system actions

| Situation | Suggested system action |
| --- | --- |
| Stock below replenishment threshold | Buy, with proposed quantity and reason |
| Stock sufficient for expected demand | Hold, with estimated days of cover |
| Excess at one branch, demand at another | Review transfer, with receiving branch and quantity |
| Excess across the business | Review supplier return, subject to return terms |
| Sales record missing | Review data |
| Stock exists but confirmed sales are zero | Review non-moving stock |
| Existing PO or incoming transfer covers the shortage | Show incoming quantity before proposing another purchase |

Transfer opportunities should be checked before a new purchase or supplier return is proposed; a product can be slow at one branch and fast elsewhere. Next improvements: supplier delivery time, reserved stock, incoming orders, pack sizes and expiry dates. Recorded sales understate demand when an item was out of stock, so low sales should not always lower the recommendation.

## Part 2: Central purchasing, branch replenishment and demand planning

The main warehouse buys from suppliers; each branch receives stock based on its own demand and stock position. Two connected decisions:

| Decision | Question the system answers |
| --- | --- |
| Branch replenishment | How much should the warehouse send to each branch, and when? |
| Central procurement | How much should the warehouse buy to support all branches until the next supplier delivery? |

### 1. Measure customer demand at each branch
Per product per branch: actual customer sales and returns; available, reserved and unusable stock; transfers requested, dispatched or received; daily sales history and out-of-stock days; recorded customer requests that could not be fulfilled. Branch transfers must not count as customer demand. Direct warehouse customer sales are an additional demand source.

### 2. Per-branch replenishment policy

| Setting | Purpose |
| --- | --- |
| Expected daily demand | Forecast units customers will buy |
| Transfer lead time | Time from requesting stock to receiving it |
| Review interval | How often replenishment is planned |
| Safety stock | Buffer for demand or delivery variation |
| Target stock cover | Amount of demand the branch should hold |
| Minimum dispatch quantity | Practical pack or carton requirement |

Defaults by branch, route or category, with per-product exceptions.

```text
Reorder point     = expected demand during transfer lead time + safety stock
Target stock      = expected demand during transfer lead time and review interval + safety stock
Proposed transfer = target stock − branch stock position
```
Branch stock position = usable stock − customer commitments + confirmed incoming transfers. Never below zero; respect pack sizes.

### 3. Scheduled routes with urgent exceptions
Plan to reach the next scheduled delivery (e.g. Monday and Thursday) plus buffer.

| Situation | System response |
| --- | --- |
| Normal replenishment due | Add suggested quantities to the next route |
| Likely stockout before next delivery | Flag an urgent transfer |
| Enough stock already in transit | Reduce or suppress another request |
| Warehouse cannot supply the full requirement | Allocate available stock and show the remaining shortage |
| Excess stock at another branch | Suggest a branch transfer where practical |

### 4. Central procurement across the network
```text
Network target       = forecast demand during supplier lead time and purchasing review interval + network safety stock
Purchase requirement = network target − network stock position
```
Network stock position = usable stock at warehouse and branches + goods in transit (once) + confirmed supplier orders − unfulfilled customer commitments. Network totals alone are insufficient: check the warehouse can fulfil upcoming branch dispatches on time with a weekly projection:

| Planning period | What the warehouse needs to see |
| --- | --- |
| Opening position | Usable warehouse stock |
| Expected receipts | Supplier deliveries due |
| Expected dispatches | Branch replenishment and direct customer orders |
| Projected closing position | Stock remaining after receipts and dispatches |
| Action | Purchase quantity and latest order date |

### 5. Simple forecasting first
Recent customer sales over configurable windows (30, 60, 90 days) for daily demand; compare forecast with actuals.

| Case | Planning treatment |
| --- | --- |
| Product was out of stock | Flag that sales may understate demand |
| One unusually large customer order | Separate recurring demand from the exceptional order |
| New product or new branch | Manually approved starting target |
| Seasonal demand | Documented adjustment where history supports it |
| Slow-moving product | Hold centrally where service levels allow |
| Short-dated stock | Limit dispatch to quantities likely to sell before the usable expiry cutoff |

Brand, strength, dosage form and pack size stay distinct; calculations use the exact item and a consistent unit.

### 6. Recommendations lead to controlled transactions
1. System calculates branch needs and prepares replenishment suggestions.
2. Planner reviews quantities, delivery dates and warehouse shortages.
3. Approved transfers reserve warehouse stock.
4. Warehouse picks and dispatches, recording batches and expiry.
5. Branch confirms receipt, with differences recorded.
6. Procurement reviews future warehouse shortages and creates POs.
7. Supplier receipts update availability, fulfilling outstanding branch needs.

Requested, approved, dispatched and received quantities stay separate. Transit stock becomes available at the branch only after receipt.

### 7. Three working screens

| Screen | Main users | What it shows |
| --- | --- | --- |
| Branch replenishment | Branch managers, stock planners | Demand, stock cover, incoming transfers, suggested quantity, required delivery date |
| Warehouse allocation and dispatch | Warehouse and transport | Branch requests, available batches, shortages, allocations, route, dispatch status |
| Central purchasing plan | Procurement, management | Consolidated demand, supplier lead times, projected shortages, open POs, proposed purchases, cost |

Every suggestion explains its calculation, e.g. "Send 80 packs to Mombasa: expected demand is 10 packs per day, target stock is 100 packs including buffer, and the branch has 20 packs available with no incoming transfer."

Start with automatic calculations and staff-approved transfers and purchases. Sam's rules become the initial policy, extended with delivery schedules, supplier lead times and stock in transit. First inputs to establish: how often each branch receives deliveries, how long each supplier takes, and the stock cover wanted at branches versus the main warehouse.
