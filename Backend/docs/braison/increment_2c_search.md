# 2c. Search: exact match first, suggestions clearly separate

Tracker: [increment_2_plan.md](increment_2_plan.md). Depends on [2a](increment_2a_catalogue_core.md) and [2b](increment_2b_packaging.md). Sources: PRD §5 (Postgres search, no Elasticsearch), §9 FR-02; Agent Instructions §10; `KB/doc.md` §2.

## Prototype step (done 2026-11-25): reduced 2c
For the 5 Dec prototype (delivery order, step 2): find approved **products** by name, source wording, brand, generic name or ATC code. Built: migration `20261125000001_catalogue_search` (`products.atc_code`; search-form columns and functions; B-tree indexes over approved rows), the import keeping a row's one ATC code, and `GET /api/v1/catalogue/search` (see the data dictionary, "Catalogue search"). Tiers: ATC code, exact, prefix, all words; nothing fuzzy, a number is never cut. Each hit lists the product's approved SKUs (imported products have none yet; how SKUs are created for them is decided with purchase orders, increment 7). No stock fields: stock arrives with increment 3.

Not built yet (rest of 2c, after the prototype): barcode, stock code, legacy code and alias tiers; trigram suggestions; filters and cursor; the p95 baseline. ATC cells with several codes or extra words (about 1,100 rows of the real list) are left without a code.

Tests: `tests/e2e/tests/search.rs` (every tier, ordering, approved products and SKUs only, a number not cut, the ATC group, truncation, validation, permission), the import keeping the code (`import_drafting.rs`), ATC parsing (`domain::catalogue::atc`). 17 mutations, 16 fail a test; the survivor only changes which of `name` and `brand` is reported when both equal the query.

## Workflow delivered
A telesales agent types what the caller says ("amoxil 500", a barcode, a legacy code like `A0119`) and gets the exact product first, then clearly labelled related products. Every result says **why** it matched. The system never picks a fuzzy match for them.

## Ranking tiers (highest first, deterministic tie-break by stock code)
1. Exact barcode
2. Exact stock code or legacy code (legacy mappings arrive in 2d; the tier is ready for them)
3. Exact or prefix brand / generic name
4. Approved alias
5. Trigram text match (`pg_trgm`), labelled `possible_match`

Results are grouped `exact` vs `related`. Strength digits and units are kept as tokens, so "500" never matches a 250 mg product as exact, and an unknown strength is shown as unknown, never as a match.

## Step 2c.1: migration `catalogue_search`
- `CREATE EXTENSION IF NOT EXISTS pg_trgm` (check the deploy DB role may create it; else document a one-time DBA step in the runbook).
- Normalized search columns maintained in the same transaction as the record writes (not by a background job).
- GIN trigram indexes and B-tree indexes for exact/prefix lookups.

## Step 2c.2: domain + query
- `normalize_for_search(text)`: lowercase, collapse spaces and punctuation, keep digits and units ("500mg" and "500 mg" both become `500 mg`). Source labels are never changed.
- One SQL query with a `CASE` tier, scoped by organization and status (`approved` only unless the caller holds `catalogue.draft`).
- Unit tests for the normalizer (strength tokens, punctuation, case).

## Step 2c.3: API
`GET /api/v1/catalog/search?q=&form=&strength=&manufacturer=&brand=&limit=&cursor=` (`catalogue.read`).
Each result: SKU ID, stock code, display name, brand/generic, manufacturer, strength, form, release type, pack contents, base unit, sale units with conversions, verification state, `match_reason`, `match_tier`. **Stock and price fields are not returned yet**; they arrive with increments 3 and 4 (the response states `availability: null` with a reason, not a fake zero).

## Step 2c.4: tests and performance
- `tests/e2e/tests/search.rs`: each tier; exact brand outranks fuzzy; draft SKU invisible to telesales; other org's SKUs never returned; same name with different strength stays separate; bounded `limit`.
- Performance baseline (Agent Instructions §17): seed 10,000 synthetic SKUs, measure p50/p95 at 20 concurrent clients, target p95 < 300 ms. Record the machine and the real numbers in the status file; if missed, record the gap.

## Gate for 2c
Approved synthetic products are found by code, brand, alias and barcode (PRD gate). Fuzzy results are labelled and never returned as exact. Measured p95 recorded.
