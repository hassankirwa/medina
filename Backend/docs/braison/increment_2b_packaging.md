# 2b. Packaging: units, exact conversions, barcodes, aliases

Tracker: [increment_2_plan.md](increment_2_plan.md). Depends on [2a](increment_2a_catalogue_core.md). Sources: PRD §7 "Units and packaging"; Agent Instructions §5, §11 (packaging routes), §17 (conversion tests).

## Workflow delivered
A steward defines how a SKU is counted and traded: one base unit (capsule, tablet, bottle…) and extra units such as "pack of 100" or "carton of 20 packs", each with an exact conversion to base. They add barcodes and search aliases. Conversions are versioned so later stock postings can snapshot the version they used. Everything goes through the same review as 2a.

## Rules
- One base unit per SKU, frozen once the SKU is approved (stock postings in increment 3 will rely on it).
- Conversion = positive integer `numerator / denominator` to base. Discrete base units need whole results; a conversion that doesn't divide exactly is rejected, never rounded.
- A 60 mL bottle has base unit `bottle` and contents 60 mL. It is **not** 60 stock units. Selling by mL needs explicit measured-stock config (not in this slice).
- Different presentations (60 mL vs 100 mL) are different SKUs. A carton of identical packs is an extra unit on the same SKU.
- Break-pack stays disabled (BD-03): each unit has `can_sell` / `can_purchase` flags and an ordering multiple.
- Editing a conversion creates a new version; old versions stay readable.
- Barcodes: stored as text (leading zeros kept), unique per organization, linked to SKU **and** unit. GTIN check digit validated when symbology is GTIN.
- Aliases: owner (ingredient, brand, product, SKU), source (`staff`, `legacy_import`, `supplier`), approval state. Only approved aliases are searchable by operational users.

## Step 2b.1: domain
- `InventoryUnit` (separate type from 2a's `MeasurementUnit`).
- `Conversion { numerator, denominator }` with checked `to_base(qty) -> Result<BaseQty>`; errors `QUANTITY_PRECISION`, overflow.
- `Barcode::parse` (digits/charset, length, GTIN check digit).
- Unit tests (Agent Instructions §17): 10 packs × 100 = 1,000 capsules; 12 cartons × 20 packs × 100 = 24,000; a 60 mL bottle stays 1; fractional discrete quantity rejected; overflow rejected; property test that conversion round-trips are exact.

## Step 2b.2: migration `catalogue_packaging`
| Table | Key columns and constraints |
| --- | --- |
| `inventory_units` | org, code (`TAB`, `CAP`, `BTL`, `PCK`, `CTN`…), name, `discrete` |
| `sku_uoms` | sku, unit, `numerator`, `denominator` (>0), `conversion_version`, `can_sell`, `can_purchase`, `order_multiple`, `effective_from`, status; unique (sku, unit, version) |
| `barcodes` | org, `barcode text`, symbology, sku, sku_uom; unique (org, barcode) |
| `aliases` | org, owner type/id, alias, `normalized_alias`, source, status |

`skus.base_unit` becomes a FK to `inventory_units` (added column + backfill in this migration; 2a's migration is not edited).

## Step 2b.3: application, infrastructure, API
| Route | Permission |
| --- | --- |
| `GET/POST /skus/{id}/uoms`, `POST /skus/{id}/uoms/{uom_id}/versions` | read / draft |
| `POST /skus/{id}/barcodes`, `POST /skus/{id}/barcodes/{barcode_id}/deactivate` | draft |
| `GET/POST /aliases`, `POST /aliases/{id}/approve` | read / draft / approve |

Error codes: `INVALID_UOM`, `QUANTITY_PRECISION`, `DUPLICATE_BARCODE`, `BASE_UNIT_LOCKED`.

## Step 2b.4: tests (`tests/e2e/tests/packaging.rs`)
- Base unit change after approval → 409 `BASE_UNIT_LOCKED`.
- New conversion version leaves version 1 unchanged and readable.
- Duplicate barcode in one org → 409; the same barcode in another org is allowed; `00123` stays `00123`.
- Two stewards racing to add the same barcode → exactly one wins.
- Unapproved alias not visible to telesales.
- Standard set from the tracker.

## Gate for 2b
The synthetic amoxicillin SKU has base unit capsule, pack (100) and carton (2,000) units, a barcode on the pack unit and an approved alias. All of it is reviewed and approved by a second steward; no conversion was rounded.
