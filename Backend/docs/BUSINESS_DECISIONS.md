# Business decisions

Status values: `open`, `proposed`, `decided`. Missing decisions block only the unsafe operational action that depends on them. They do not block development.

| # | Decision | Needed before | Owner | Status | Chosen value / evidence | Dev approach meanwhile |
| --- | --- | --- | --- | --- | --- | --- |
| BD-01 | Legacy quantity meaning and SKU base units | Opening stock (inc 3) | TBD | open | | Synthetic units; block unresolved rows |
| BD-02 | Verified product/manufacturer/batch/expiry identity | Live catalogue (inc 2–3) | TBD | open | | Staging + explicit review |
| BD-03 | Break-pack / sealed-pack policy | Selling loose units | TBD | open | | Pack breaking disabled |
| BD-04 | Margin vs markup, cost basis, precedence, rounding | Operational quoting (inc 4) | TBD | open | | Synthetic rules; reject incomplete setup |
| BD-05 | Tax and invoicing responsibilities | Binding commercial docs | TBD | open | | Versioned config; no assumed rates |
| BD-06 | Credit limits and approval authority | Credit order confirmation (inc 5) | TBD | open | | Manual boundary |
| BD-07 | Inventory costing method | Valuation / finance integration | TBD | open | | Fixtures only |
| BD-08 | Reservation duration and extension | Pilot (inc 5) | TBD | open | | Configurable dev value |
| BD-09 | Expiry precision, shelf life, quality release | Live receipt/dispatch | TBD | open | | Block unknown eligibility |
| BD-10 | Branch routes, cutoffs, receipt lead times | Auto replenishment (inc 10) | TBD | open | | Manual transfers |
| BD-11 | Supplier lead times, MOQs, returns | Procurement planning | TBD | open | | Review-required |
| BD-12 | Legacy cutover and workflow authority (Pharmacore) | Live pilot | TBD | open | | Shadow mode |
| BD-13 | RPO/RTO and restore ownership | Production | TBD | open | | Dev restore drill |
| BD-14 | Identity provider vs local auth | Inc 1 | TBD | proposed | Local auth with Argon2id + server sessions | Build local; keep IdP seam |
| BD-15 | Order source channels (WhatsApp/email) | Inc 5 | TBD | proposed | Manual `order_source` field, no integration | — |
