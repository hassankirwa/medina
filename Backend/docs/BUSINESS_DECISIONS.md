# Business decisions

Status values: `open`, `proposed`, `decided`. Missing decisions block only the unsafe operational action that depends on them. They do not block development.

| # | Decision | Needed before | Owner | Status | Chosen value / evidence | Dev approach meanwhile |
| --- | --- | --- | --- | --- | --- | --- |
| BD-01 | Legacy quantity meaning and SKU base units | Opening stock (inc 3) | TBD | open | | Synthetic units; block unresolved rows |
| BD-02 | Verified product/manufacturer/batch/expiry identity | Live catalogue (inc 2–3) | TBD | open | | Staging + explicit review |
| BD-03 | Break-pack / sealed-pack policy | Selling loose units | TBD | open | | Pack breaking disabled |
| BD-04 | Margin vs markup, cost basis, precedence, rounding | Operational quoting (inc 4) | Product owner | decided (framework); values pending | 2026-11-16: use 2% (main → branch) and 10% (branch selling). Markup vs margin, base and rounding are configured on a governed settings page with comments and maker–checker approval (ADR 0007), not hard-coded. KES 100: 10% markup = 110.00, 10% margin = 111.11 | Quoting refuses to run until the settings are approved |
| BD-05 | Tax and invoicing responsibilities | Binding commercial docs | TBD | open | | Versioned config; no assumed rates |
| BD-06 | Credit limits and approval authority | Credit order confirmation (inc 5) | TBD | open | | Manual boundary |
| BD-07 | Inventory costing method | Valuation / finance integration | TBD | open | | Fixtures only |
| BD-08 | Reservation duration and extension | Pilot (inc 5) | TBD | open | | Configurable dev value |
| BD-09 | Expiry precision, shelf life, quality release | Live receipt/dispatch | TBD | open | | Block unknown eligibility |
| BD-10 | Branch routes and delivery days, cutoffs, transfer lead times | Replenishment (inc 10) | Product owner | decided (estimates) | 2026-11-16: use estimates as editable settings until calculated from historical data (BD-30): 2 deliveries/week per branch, 1-day transfer lead time | Replace with measured values |
| BD-11 | Supplier lead times, MOQs, returns | Procurement planning | Product owner | decided (estimates) | 2026-11-16: use estimates as editable settings until calculated from historical data (BD-30): 7-day supplier lead time, MOQ 1 pack, returns review-only | Replace with measured values |
| BD-12 | Legacy cutover and workflow authority (Pharmacore) | Live pilot | TBD | open | | Shadow mode |
| BD-13 | RPO/RTO and restore ownership | Production | TBD | open | | Dev restore drill |
| BD-14 | Identity provider vs local auth | Inc 1 | Product owner | decided | Keycloak (OIDC), 2026-11-16. ADR 0004 | — |
| BD-15 | Order source channels (WhatsApp/email) | Inc 5 | TBD | proposed | Manual `order_source` field, no integration | — |
| BD-16 | Who holds sensitive approvals | Each workflow | Product owner | decided | 2026-11-16: director (organization-wide) and head of branch (own branch); see `docs/access_model.md` "Who approves what" | — |
| BD-17 | Production Keycloak: hosting, database, backups, admin access, MFA policy for staff, password policy, session lifetimes | Pilot | TBD | open | | Dev realm only (`deploy/keycloak`) |
| BD-18 | Real branch list: codes, names, time zones, which site is the main warehouse, and locations per branch | Pilot data setup | TBD | open | | Synthetic `MAIN`, `BR-A`, `BR-B` via `medina dev seed` |
| BD-19 | Initial user list with roles and branch scope, and who the first system administrators are | Pilot | TBD | open | | Dev users in the Keycloak dev realm |
| BD-20 | Legal structure / branch supply | Branch pricing (inc 4), transfers (inc 8) | Product owner | decided | 2026-11-16: one entity (Medina main governs the branches). Branch supply is an **internal transfer** priced at cost + 2% (transfer price), **not** a sale between entities. Stock keeps its original cost for company valuation; the 2% is an internal charge for branch profitability, removed from company-level reports. Confirm tax treatment with the accountant | — |
| BD-21 | Branch connectivity | Increment 3 design | Product owner | decided | 2026-11-16: branches must work offline from the internet while connected on the branch LAN. Overrides the PRD's online-only assumption. Design: ADR 0006 accepted 2026-11-16 (local-first, one node per site including main) | — |
| BD-22 | Delivery order | — | Product owner | decided | 2026-11-16: order is not critical; all phases are delivered. Keep PRD order (telesales first); purchasing follows | — |
| BD-23 | Base for the branch selling percentage | Branch pricing (inc 4) | Product owner | decided (confirm reading) | 2026-11-16: applied to the **transfer price** (cost + 2%), e.g. KES 100 → 102.00 → 112.20 with markup. Different percentages can be set and saved per rule (governed setting, ADR 0007). Markup vs margin is still chosen when the setting is first approved | — |
| BD-24 | Offline sign-in | Before branch nodes | Product owner | decided | 2026-11-16: staff who signed in while online keep working for a set grace period during an outage; no new sign-ins until the link returns. The period is a governed setting (`offline.session_grace_hours`) | — |
| BD-25 | Roles and approval rules | Settings module | Product owner | decided (initial list) | 2026-11-16: telesales, normal sales, procurement, finance, warehouse, receiving, verification, head of branch, director; the same roles at main and branches. Migration `20261116000003`. More roles to follow | No self-approval |
| BD-26 | Main warehouse node | Sync increment | Product owner | decided | 2026-11-16: main gets its own local node like every branch | — |
| BD-27 | Can a telesales order ever be fulfilled from a branch's stock (e.g. customer collects at a nearby branch), or do telesales sell only main stock, with branch stock shown for information? | Increment 5 | Product owner | open | | Telesales sell main stock only; branch stock read-only |
| BD-28 | Period covered by the "sales" column in the legacy profit-analysis report (assumed one month, unconfirmed), and why 455 of 1,368 codes have no match | Using legacy sales for planning (inc 9) | TBD | open | | Legacy sales seed review lists only; no approved quantities |
| BD-29 | Stock cover targets and buffers | Replenishment (inc 10) | Product owner | decided (approach); values pending | 2026-11-16: two-level min/max with safety days per planning group (ADR 0008, `docs/planning_design.md` §7). Starting values, planning groups and the must-never-run-out list still to be supplied | §7 defaults; Sam's rule as main policy |
| BD-30 | Historical data extract from the current system (Pharmacore, ~10 years): which records, format, access, and who provides it. Needed: dated sales lines per branch, customer returns, transfers, purchase orders and receipts, stock balances | Planning stage 1 (inc 9), lead-time and cover calculation | Product owner | decided (approach); extract pending | 2026-11-16: figures (ADS, seasonality, supplier and transfer lead times, buffers) will be calculated from the current system's history | Estimates (BD-10/11) and §7 defaults meanwhile |
