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

Built as `medina_domain::catalogue::packaging`, 14 unit tests:
- `UnitCode`: 2a's lower-case format; 2a's `base_unit` check now calls it, so both rules are one. `InventoryUnit { code, discrete }` with `require_base`, which refuses a measured unit as a base unit.
- `Conversion`: positive integers kept in lowest terms (200/2 = 100), each at most `i32::MAX` so it fits a Postgres `integer`. `for_discrete_base` refuses a denominator other than 1 (half a tablet is not a unit). `to_base` and `from_base` are checked: a remainder is a precision error, overflow is an error, nothing is rounded. 975 capsules are refused as packs of 100.
- `BaseQuantity`: a count in the base unit, its own type so entered units and base units cannot be mixed, and at most `i64::MAX` so it fits a Postgres `bigint`.
- `DiscreteQuantity`: whole and positive. It parses with 2a's `PositiveAmount` grammar, so `1_000`, `+5` and `1e3` are malformed rather than numbers; "2.000" is 2 and "2.5" is a precision error.
- `UnitRules`: `can_sell`, `can_purchase` and an ordering multiple of 1 or more; `check` refuses a use the unit does not allow or a quantity off the multiple (BD-03).
- `Barcode::parse`: GTIN-8/12/13/14 (digits, length, GS1 check digit) or `internal` (1-48 visible ASCII characters). Text is kept as printed (`00123`).
- `barcode_key` (also `Barcode::lookup_key`): the uniqueness and scan key. It depends on the text only, because a scan carries no symbology: a valid GTIN of any length becomes 14 digits (UPC-A and EAN-13 reads of one pack match, and the same digits entered as `internal` collide); other text stays as printed.
- Vocabularies `UnitUse`, `Symbology`, `AliasOwner`, `AliasSource`.
- The validated types are built only through their constructors (no `Deserialize`).
- `QuantityError` carries no API codes; 2b.3 maps it in the application (`Precision` to `QUANTITY_PRECISION`, `UnitNotAllowed`/`NotMultiple` to `INVALID_UOM`, the rest to field errors), as 2a does for `CatalogueError`.
- The property test is an exhaustive check instead (10 factors from 1 to 2,000, plus 3/2, each with every quantity 1-500: round trip and sums exact), so no new dependency. Eleven mutations (check-digit weights, remainder check, fraction check, overflow check, discrete denominator, ordering multiple, GTIN padding, `bigint` bound, discrete base, malformed input, check digit in the key) each fail a test.

**Review (2026-11-20).** Four findings fixed: quantity text went through `rust_decimal`'s lenient parser (`1_000`, `+5` and `1e3` were accepted, and `two` was reported as a precision error); base quantities could exceed `bigint`; the barcode key depended on the chosen symbology, so the same printed digits could be active on two SKUs as GTIN and as internal; the plan's discrete-base rule had no domain check. Also moved API codes out of the domain. Each fix has a test that fails without it.

## Step 2b.2: migration `catalogue_packaging`
| Table | Key columns and constraints |
| --- | --- |
| `inventory_units` | org, code (`tablet`, `capsule`, `bottle`, `pack`, `carton`…), name, `discrete` |
| `sku_uoms` | sku, unit, `numerator`, `denominator` (>0), `conversion_version`, `can_sell`, `can_purchase`, `order_multiple`, status; unique (sku, unit, version) |
| `barcodes` | org, `barcode text`, symbology, sku, unit; unique (org, key) among active barcodes |
| `aliases` | org, owner type/id, alias, `normalized_alias`, source, status |

`skus.base_unit` becomes a FK to `inventory_units` (2a's migration is not edited).

Built as `migrations/20261120000001_catalogue_packaging.sql`, documented in the [data dictionary](../data_dictionary.md). Differences from the table above:
- `skus.base_unit` keeps its column: codes already have the unit format, so a composite FK `(organization_id, base_unit)` to `inventory_units (organization_id, code)` replaces the planned extra column and backfill. Base units already in use were added to the list. A trigger refuses a measured base unit.
- Units are seeded for existing organizations and, by trigger, for new ones (unit names only, no factors). Code and kind cannot change.
- `sku_uoms` has no `effective_from`: a version takes effect when approved (`approved_at`). `denominator = 1` while every base unit is discrete; the base unit's own row is 1 / 1 and carries its sale rules. At most one approved and one pending version per SKU and unit.
- Barcodes point at the SKU and a unit code rather than one `sku_uoms` version, so a new conversion version does not orphan them; approval needs an approved unit row. `lookup_key` is a generated column from a SQL `barcode_key` that matches the Rust one (tested). "Active" means approved: drafts do not reserve a code, so the application refuses a code that is already pending.
- Aliases use four nullable FKs (exactly one set) instead of a polymorphic id.
- All three record kinds reuse 2a's lifecycle trigger, freeze everything but review columns after draft, and need approved parents. Their `catalogue_entity` values (for review rows) come in 2b.3 with the domain enum.
- The catalogue store maps an unlisted or measured base unit to a `base_unit` field error (422).

Tests: `tests/e2e/tests/packaging_schema.rs` (10) and one API test in `catalogue.rs`.

**Review (2026-11-20).** Two findings, both confirmed with a probe first; fixed in migration `20261120000002_packaging_unit_barcodes.sql` (the first was already pushed).
1. An approved barcode could be left on a unit with no approved version: retiring the unit was not checked, and barcode approval read the unit without a lock, so a concurrent retirement slipped past. A scan would then find a unit with no conversion. Barcode approval now locks the unit version (`FOR SHARE`), and a deferred constraint trigger refuses, at commit, retiring the last approved version of a unit that has approved barcodes. Replacing a version (retire old, approve new) in one transaction still works.
2. The alias approval guard was tested only for ingredient owners; removing the brand, product or SKU check went unnoticed. A test now covers each owner kind.
Three tests added (13 in `packaging_schema.rs`), including a two-transaction race that fails without the lock. Six mutations each fail a test.

## Step 2b.3: application, infrastructure, API
| Route | Permission |
| --- | --- |
| `GET/POST /skus/{id}/uoms`, `POST /skus/{id}/uoms/{uom_id}/versions` | read / draft |
| `POST /skus/{id}/barcodes`, `POST /skus/{id}/barcodes/{barcode_id}/deactivate` | draft |
| `GET/POST /aliases`, `POST /aliases/{id}/approve` | read / draft / approve |

Error codes: `INVALID_UOM`, `QUANTITY_PRECISION`, `DUPLICATE_BARCODE`, `BASE_UNIT_LOCKED`.

Built on 2a's review machinery: units, barcodes and aliases are three more catalogue record kinds (`CatalogueEntity::SkuUom`, `Barcode`, `Alias`; migration `20261120000003_packaging_review_entities` adds `sku_uom`, `barcode`, `alias` to `catalogue_entity` for review rows). Create, edit, submit, approve, reject, deactivate, get, list, idempotency, audit events and the four-eyes rule are 2a's, unchanged. Differences from the route table above:
- **Routes are 2a's collections**, not nested ones: `/api/v1/catalogue/uoms`, `/barcodes` and `/aliases`, with `GET ?parent_id=` for one SKU's units or barcodes, or one owner's aliases (refused on other collections). As in 2a, one route set serves every kind.
- **A new conversion version is a create** for a unit the SKU already has: the store numbers it (last version + 1, under a lock on the SKU row). Approving it retires the approved version in the same transaction, with its own `deactivate` review row (comment `superseded by version N (<id>)`) and audit event. The old version stays readable as `inactive`. One version may wait for review at a time (`DUPLICATE_CODE`). An edit of a draft version cannot change its SKU or unit.
- **Barcode deactivation and alias approval are the generic review steps**, so they need `catalogue.approve` (deactivation is a checker's step in 2a too), not `catalogue.draft` as the table says.
- **Added `GET /api/v1/catalogue/conversions?sku_id&unit&quantity&unit_use`** (`catalogue.read`): a quantity in an approved unit to base units, with the version used. It is where `QUANTITY_PRECISION` and break-pack (`can_sell`, `can_purchase`, ordering multiple) show up before increment 3 posts stock.
- **Units go on approved SKUs only** (409 `INCOMPLETE_RECORD`): a SKU in draft or review may still change its base unit. `BASE_UNIT_LOCKED` (409) is checked before the draft-only rule, so changing the base unit of a SKU that left draft names the reason; other edits of such a SKU stay `INVALID_STATE`.
- **Rules** (`medina_application::catalogue::packaging`): the base unit's own row is 1 / 1 (`INVALID_UOM` on `numerator`, also mapped from the trigger); a unit code outside the organization's list is `INVALID_UOM` on `unit_code`; a barcode needs a unit the SKU has (any status but inactive; approval needs an approved version). A code approved or pending on another barcode is `DUPLICATE_BARCODE`, checked under `pg_advisory_xact_lock(hashtextextended('barcode:<org>:<lookup_key>', 0))` because drafts hold no unique index. A unique violation at approval also maps to it.
- **Error mapping**: a new `AppError::InvalidValue { code, field, message }` answers 422 with its own code and the field in `details.fields` (`INVALID_UOM`, `QUANTITY_PRECISION`), so a client can tell a rule from a malformed value (`VALIDATION_FAILED`). `QuantityError` maps as planned in 2b.1.
- **`UNIT_IN_USE`** (409, new): deactivating a unit whose last approved version still carries approved barcodes. It comes from the deferred trigger `sku_uoms_keep_barcoded_units` added by the 2b.2 review (`20261120000002`), mapped at commit.
- Aliases: unique per owner ignoring case and punctuation (`DUPLICATE_CODE`); an unknown owner is 404. Operational users (`catalogue.read` only) see approved aliases only, through 2a's visibility rule. Search over aliases is 2c.
- No duplicate flags for the new kinds: they have no identity key. A barcode clash is refused instead; an alias may repeat across owners (ADR 0010).

Tests: 13 application unit tests (8 for the rules and conversion, 3 for inputs, 2 for use cases), 2 store unit tests, and 6 API tests in `tests/e2e/tests/packaging.rs` (the gate flow: capsule, pack of 100, carton of 2,000, a GTIN on the pack, an approved alias; a new version retiring the old; `BASE_UNIT_LOCKED`; unit rules; barcode reuse, the UPC-A/EAN-13 clash and `UNIT_IN_USE`; alias visibility). 2b.4 adds the race, cross-organization, idempotency and permission tests.

**Review (2026-11-20).** Three findings, each confirmed with a probe first, fixed in migration `20261120000004_packaging_parent_guards` and the store:
1. An approval that lost a race with a parent's change answered 500: the database guards raised a check violation with no constraint name, which the store could not tell from a failure. The guard (`raise_parent_unapproved`, shared with 2a) now names `catalogue_parent_approved`, answered with 409 `INCOMPLETE_RECORD` ("reload and retry"), for 2a and 2b approvals alike.
2. A barcode approval that waited on its unit version failed even when that version was being replaced by a new one: the guard now looks once more with a fresh statement, which sees the replacement, so the barcode is approved on the new version.
3. A barcode could be approved on a deactivated SKU (its units stay approved). Barcode approval now needs an approved SKU too, in the store's parent check and in the guard.

Also fixed in passing, in 2a's code too: a name or alias of 200 characters whose comparison form folds to more than 200 (`İ` lower-cases to two characters) answered 500 at the database CHECK; it is now a field error. Three API tests and one input test, each failing without its fix (six mutations).

## Step 2b.4: tests (`tests/e2e/tests/packaging.rs`)
- Base unit change after approval → 409 `BASE_UNIT_LOCKED`.
- New conversion version leaves version 1 unchanged and readable.
- Duplicate barcode in one org → 409; the same barcode in another org is allowed; `00123` stays `00123`.
- Two stewards racing to add the same barcode → exactly one wins.
- Unapproved alias not visible to telesales.
- Standard set from the tracker.

**Built (2026-11-20).** 2b.3 already covered the locked base unit, the readable version 1, the duplicate barcode in one organization with `00123` kept, and the hidden alias (`the_base_unit_locks_when_the_sku_leaves_draft`, `a_new_factor_is_a_new_version_and_the_old_one_stays_readable`, `a_barcode_belongs_to_one_active_unit_in_the_organization`, `an_alias_is_searchable_by_operational_users_only_once_approved`). The race, the other organization and the rest of the standard set are added here: eight API tests, each over units, barcodes and aliases, and a ninth from the review:

| Category | Test | What it shows |
| --- | --- | --- |
| Permission gates | `every_packaging_route_checks_its_permission` | No catalogue permission: 403 on list (with and without `parent_id`), get, duplicate flags, create, replace, the four steps and conversions. Telesales (read only): 403 on create, submit and approve; conversions open to it. |
| Organization isolation | `another_organization_finds_none_of_our_packaging` | Another organization's steward gets 404 on get, flags, replace and deactivate, and on creating against our SKU; empty lists, also by our SKU; `INVALID_UOM` converting our SKU. Its own SKU may carry the same GTIN, approved in both organizations. |
| Idempotency | `packaging_creates_and_steps_replay_by_key` | A replayed create returns the stored record, a changed payload is `IDEMPOTENCY_CONFLICT` and writes nothing; a replayed submit writes one review row. |
| Idempotency, concurrent | `concurrent_packaging_creates_with_one_key_make_one_record` | Eight overlapping creates with one key make one record. |
| Concurrency | `stewards_racing_on_one_barcode_unit_or_alias_leave_one` | Eight stewards' creates, half typing the GTIN as UPC-A and half as EAN-13: one 201, the rest `DUPLICATE_BARCODE`. The same for a unit (`DUPLICATE_CODE`, one pending version) and an alias written two ways (`DUPLICATE_CODE`). |
| Versioning | `a_stale_version_is_refused_for_every_packaging_record` | A second editor with the first copy's `expected_version` gets `VERSION_CONFLICT`; the record keeps the first edit. |
| Audit, separation of duties | `every_packaging_command_leaves_one_audit_event` | Exactly one event per command with its actor; approving a new unit version also writes the old version's `deactivated` event; a refused self-approval (`SELF_APPROVAL`) writes none. |
| Idempotency, concurrent action (review) | `concurrent_approvals_of_a_new_version_with_one_key_supersede_once` | Eight overlapping approvals of unit version 2 with one key all return the same record; one approve row, one retirement of version 1, one audit event each. |
| Pagination | `packaging_lists_page_within_one_parent` | Five units of one SKU page 2 + 2 + 1 in creation order; another SKU's unit is never listed; barcodes and aliases narrow by `parent_id` too. |

Domain and application unit tests, schema tests (`packaging_schema.rs`, 13) and the three API tests from the 2b.3 review (two of them lock races) cover the other categories. Migration: every database test migrates an empty database; each of 2b's four migrations was applied to the existing dev database (the upgrade path) when it landed, and 2b.4 adds none.

Mutation checks on the new tests: seven, six fail a test: the barcode advisory lock (racing barcodes), the retirement's audit event (audit), the `parent_id` filter (paging and the gate flow), the permission on conversions and on submit (permission gates), and the organization filter on conversions (other organization). The seventh, dropping the organization filter where a unit's SKU is locked, passes because the composite foreign key `(organization_id, sku_id)` refuses the row and the store answers 404 all the same; the database is the backstop there.

**Review (2026-11-20).** No defects; one gap in the test standard closed. The standard asks for eight concurrent identical requests for each create and action, and no action was raced with one key; the riskiest is approving a new unit version, which also retires the old one. `concurrent_approvals_of_a_new_version_with_one_key_supersede_once` covers it (passes; fails when the review's idempotency claim is bypassed, together with the replay test). Also checked: removing the SKU row lock in `write_sku_uom` leaves every test passing (three runs). It is redundant rather than untested: two racing creates of one unit are refused by `sku_uoms_one_pending` or the `(sku_id, unit_code, conversion_version)` key, and the loser gets `DUPLICATE_CODE` either way; the lock is kept as it states the numbering rule.

## Gate for 2b
The synthetic amoxicillin SKU has base unit capsule, pack (100) and carton (2,000) units, a barcode on the pack unit and an approved alias. All of it is reviewed and approved by a second steward; no conversion was rounded.

**Met (2026-11-20)** by `amoxicillin_is_counted_in_capsules_packs_and_cartons`: the four units, the GTIN on the pack and the alias are each approved by the checker, not the maker; 10 packs convert to exactly 1,000 capsules and 12 cartons to 24,000, and 2.5 packs is refused (`QUANTITY_PRECISION`) rather than rounded.

**Left for later (scope notes, not defects):** deactivating a SKU leaves its units and barcodes approved (a barcode on it can no longer be approved, and stock and sales will refuse an inactive SKU); superseded unit versions are readable by stewards only, as other inactive records are.
