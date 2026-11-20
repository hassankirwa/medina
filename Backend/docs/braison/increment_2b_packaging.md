# 2b. Packaging: units, exact conversions, barcodes, aliases

Tracker: [increment_2_plan.md](increment_2_plan.md). Depends on [2a](increment_2a_catalogue_core.md). Sources: PRD §7 "Units and packaging"; Agent Instructions §5, §11 (packaging routes), §17 (conversion tests).

## Workflow delivered
A steward defines how a SKU is counted and traded: one base unit (capsule, tablet, bottle…) and extra units such as "pack of 100" or "carton of 20 packs", each with an exact conversion to base. They add barcodes and search aliases. Conversions are versioned so later stock postings can snapshot the version they used. Everything goes through the same review as 2a.

## Decisions (accepted 2026-11-20, [ADR 0010](../adr/0010-packaging-units-and-conversions.md))

| # | Question | Decision |
| --- | --- | --- |
| Q1 | How are units, barcodes and aliases approved? | Each is its own record with the 2a lifecycle and four-eyes rule; a later carton or barcode does not reopen the SKU |
| Q2 | Where does the unit list live? | Organization table `inventory_units`, seeded; stewards may add units. Codes keep 2a's lower-case format (`capsule`, not `CAP`) so existing base units map one to one |
| Q3 | How is "carton of 20 packs of 100" defined? | As a factor to base only (2,000 capsules); the pack wording is a display note |
| Q4 | Can a deactivated barcode be reused? | Yes: unique among active barcodes per organization; deactivated ones stay as history |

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
- `InventoryUnit` (separate type from 2a's `MeasurementUnit`); codes in 2a's lower-case format.
- `Conversion { numerator, denominator }` with checked `to_base(qty) -> Result<BaseQty>`; errors `QUANTITY_PRECISION`, overflow.
- `Barcode::parse` (digits/charset, length, GTIN check digit).
- Unit tests (Agent Instructions §17): 10 packs × 100 = 1,000 capsules; 12 cartons × 20 packs × 100 = 24,000; a 60 mL bottle stays 1; fractional discrete quantity rejected; overflow rejected; property test that conversion round-trips are exact.

Built as `medina_domain::catalogue::packaging`, 10 unit tests:
- `UnitCode`: 2a's lower-case format; 2a's `base_unit` check now calls it, so both rules are one.
- `Conversion`: positive integers kept in lowest terms (200/2 = 100), each at most `i32::MAX` so it fits a Postgres `integer`. `for_discrete_base` refuses a denominator other than 1 (half a tablet is not a unit). `to_base` and `from_base` are checked: a remainder is `QUANTITY_PRECISION`, overflow is an error, nothing is rounded. 975 capsules are refused as packs of 100.
- `DiscreteQuantity`: whole and positive; parses "2.000" as 2 and refuses "2.5" (`QUANTITY_PRECISION`).
- `UnitRules`: `can_sell`, `can_purchase` and an ordering multiple of 1 or more; `check` gives `INVALID_UOM` for a use the unit does not allow or a quantity off the multiple (BD-03).
- `Barcode::parse`: GTIN-8/12/13/14 (digits, length, GS1 check digit) or `internal` (1-48 visible ASCII characters). Text is kept as printed (`00123`). `lookup_key` pads a GTIN to 14 digits, so the same pack read as UPC-A and EAN-13 is one barcode for uniqueness.
- Vocabularies `UnitUse`, `Symbology`, `AliasOwner`, `AliasSource`.
- The validated types are built only through their constructors (no `Deserialize`).
- The property test is an exhaustive check instead (factors 1-2,000 × quantities 1-500: round trip and sums exact), so no new dependency. Seven mutations (check-digit weights, remainder check, fraction check, overflow check, discrete denominator, ordering multiple, GTIN padding) each fail a test.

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
