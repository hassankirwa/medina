# ADR 0008: Replenishment and purchasing policy

Status: accepted (2026-11-16, product owner). Full design: [planning_design.md](../planning_design.md).

## Decision
- **Two-level min/max.** Every exact product at every site (branches and main) has an average daily sales figure (ADS), a minimum (reorder point) and a maximum (target), recalculated weekly:
  - `minimum = ADS × (lead time + safety days)`
  - `maximum = ADS × (lead time + review interval + safety days)`
- **Branches restock on route days** up to their maximum, with a daily urgent alert below the minimum. Branches request stock from main; main approves, allocates (fewest days of cover first), dispatches, and the branch confirms receipt.
- **Main buys from suppliers** up to its own maximum, from forecast branch pull plus its direct sales (never historical transfers). It has a weekly 8-week projection and latest order dates.
- **Demand** is customer sales net of returns over in-stock days only. It excludes transfers and flagged exceptional orders, and records lost demand separately.
- **Stock position** uses available-to-promise (reservations subtracted once) plus confirmed inbound, excluding blocked and short-dated stock.
- **Buffers are safety days per planning group.** They start from days-of-cover defaults, with Sam's "below a week, fill to a month" as the initial main policy. All values are governed settings (ADR 0007). Variability-based buffers come after 3–6 months of data.
- **Proposals only.** Approval creates draft transfers or purchase orders. Every suggestion stores and shows its inputs and arithmetic. Planning runs at the hub and marks sites with stale sync.

## Why
It is explainable to staff, matches how Medina already works (Sam's rule, route-based deliveries, central buying), avoids double counting between branch and main demand, and improves in stages as the new system collects clean sales and stockout history.

## Consequences
- Increment 3 must keep daily available-stock history per site (for out-of-stock days).
- Increment 5 must record lost demand and the exceptional-order flag.
- Increments 9–10 implement §3–§11 of the design. They need route schedules (BD-10), supplier terms (BD-11), planning groups and buffers (BD-29), and the legacy sales period (BD-28) before legacy data can drive quantities.
