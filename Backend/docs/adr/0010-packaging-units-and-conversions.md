# ADR 0010: Packaging units, conversions, barcodes and aliases

Status: accepted (2026-11-20, Braison). Plan: [increment 2b](../braison/increment_2b_packaging.md). Builds on [ADR 0009](0009-catalogue-identity-and-approval.md).

## Decision
1. **Each packaging item is reviewed on its own.** Every unit-of-measure version, barcode and alias is its own record with the 2a lifecycle (`draft → in_review → approved → inactive`) and the same four-eyes rule: whoever drafted, edited or submitted it cannot approve it. Adding a carton to an approved SKU later needs a second steward but does not reopen the SKU.
2. **Inventory units are an organization table, seeded.** `inventory_units` is organization-scoped and seeded with a standard list (capsule, tablet, bottle, pack, carton…). Stewards may add units. Codes keep 2a's format (`^[a-z][a-z_]{0,29}$`, e.g. `capsule`), so existing `skus.base_unit` values map one to one. Each unit records whether it is discrete. In 2b every base unit must be discrete; measured stock (selling by mL) needs explicit configuration in a later increment.
3. **Every conversion is a factor to the base unit.** A unit stores positive integers `numerator / denominator`: one entered unit is that many base units. "Carton of 20 packs of 100" is stored as 2,000 capsules; how it is described to staff is a display note, not a chained definition. A discrete base needs a whole result for every quantity; anything else is rejected (`QUANTITY_PRECISION`), never rounded.
4. **Barcodes are unique among active barcodes per organization.** A deactivated barcode stays as history, and its number may later go on another SKU (suppliers recycle GTINs). Barcodes are text, so leading zeros are kept, and point at a SKU and one of its units. GTIN-8/12/13/14 check digits are validated.

Also settled, following the KB and the 2b plan:
- **Conversions are versioned.** Changing a unit's factor creates a new version; old versions stay readable, so later stock documents can snapshot the version they used (KB §5).
- **The base unit is locked once the SKU is approved** (`BASE_UNIT_LOCKED`). No stock exists before increment 3, so approval is the earliest point history can depend on it.
- **Break-pack stays disabled** (BD-03). Each unit carries `can_sell`, `can_purchase` and an ordering multiple.
- **An alias may repeat across owners** (an ingredient and a brand can share a nickname). Search (2c) shows ambiguous matches instead of guessing.

## Why
KB §5 and PRD §7 require exact integer conversions, no silent rounding, a base unit that does not change under history, and versioned packaging. Reviewing each item on its own keeps later packaging changes (a new carton, a new barcode) under four-eyes without reopening approved identity. Factors to base keep arithmetic exact and avoid chains that drift when an intermediate unit is re-versioned.

## Consequences
- 2b reuses 2a's review machinery (`catalogue_reviews`, makers from audit events, idempotency, row locks) for three new record kinds.
- Increment 3 can read a conversion version and multiply integers; it never divides or rounds.
- A recycled GTIN is accepted only after the old barcode is deactivated, which leaves an audit trail.
- A site with one steward cannot approve packaging changes on its own (as for 2a).
