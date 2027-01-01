# ADR 0011: Catalogue list import and unverified manufacturers

Status: accepted (2026-11-23, Braison). Plan: [increment 2d](../braison/increment_2d_import_staging.md), reduced for the 5 Dec prototype (BD-31). Amends [ADR 0009](0009-catalogue-identity-and-approval.md) for products only.

## Context
The client's product list (`KB/pharmacy_catalog_normalized.csv`, confidential, not committed) has 4,996 rows, with about 3,000 more to come. Each row gives a product name, generic name, one strength, a dosage form, an ATC code and a drug class. It has no manufacturer, route, release type, per-ingredient strength for combinations (about 46% of rows), stock, price or pack size. 2a requires a manufacturer on every product, and the PRD forbids inventing one.

## Decision
1. **A product may have no manufacturer yet ("unverified").** `products.manufacturer_id` becomes optional. An unverified product must keep its source wording (`original_label`), and that wording stands in for manufacturer and brand in the duplicate key: two unverified products with the same shape and the same normalized wording are flagged as possible duplicates; different wording is not. An unverified product can be approved by a second steward like any other, and every response says `manufacturer_verified: false`, so screens can show it.
2. **A brand with a known owner settles the manufacturer.** An unverified product may use a brand only if the brand has no manufacturer; otherwise the product must name the brand's manufacturer (`brand_id` field error), and the database checks the same.
3. **The manufacturer is part of approved identity.** As for every identity field, it is frozen once the product leaves draft. Adding a manufacturer to an approved unverified product is a later, reviewed action (to be built after the prototype); until then a corrected product is a new record.
4. **Route and release type come from one reviewed mapping, not per row.** A small table from dosage-form wording to dosage form, route and release type (for example "tablet" → tablet, oral, immediate; names with SR/XR/MR/ER → modified release) is approved once by a second steward. Rows whose wording is not in the approved mapping stay in review.
5. **Combinations stay in review** until the strength of each ingredient is given; the single strength column is never split by guesswork.
6. **Clean rows become drafts; approval is in batches.** The import stages every raw row (file hash, row number, cells), creates draft records for clean rows through the same store as the API, and leaves the rest in a review list with a reason. A second steward approves a reviewed batch in one command; the four-eyes rule applies to the batch.

## Why
Without decision 1, no product from the real list could be approved before manufacturers are collected, so the prototype could not order or receive real products. Keeping the source wording mandatory and in the duplicate key means an unverified product is still identified by what the client calls it, not by a placeholder, and nothing is invented.

## Consequences
- Two products of the same formulation from different unknown manufacturers stay apart only if their source wording differs; identical wording is flagged for a person.
- Stock and sales screens must show "manufacturer unverified" (from `manufacturer_verified`).
- The client is asked for a manufacturer (or supplier/brand owner) column for this list and the next one; verifying manufacturers later needs its own reviewed action.

## Notes from 2d.R3 (2026-11-23)
- Decision 4 as built: mappings are kept per organization in `import_form_mappings`, keyed by the normalized wording; outcomes are a medicine (form, route, release type), a device, other goods, or "review" for wordings too vague to map. A release word in a product name never changes the release type: under an immediate-release mapping the row goes to review.
- Decision 5 as built: a combination row is parsed when it gives one strength per ingredient ("500 / 125" MG for two ingredients). One strength for several ingredients, or units that could be read two ways, stays in review.
- Devices are told apart by the size written in the strength cells; without one they stay in review.

## Notes from 2d.R4a (2026-11-24)
- The client's manufacturer list (legacy code and name) is imported as manufacturer drafts, reviewed like any other. Each draft keeps its legacy code, so the legacy items export can later attach manufacturers by code. Until that export arrives, products stay unverified: the list alone does not say who makes what, and names in product labels are not used to guess.

## Notes from 2d.R4b (2026-11-24)
- Decision 6 as built for products: an ingredient, formulation or product the catalogue already has is linked, not drafted again (by name for ingredients, by identity key otherwise, skipping inactive records). The import never edits an existing record.

## Notes from 2d.R4c (2026-11-24)
- Decision 6's batch approval keeps the four-eyes rule per record, not per batch: each record's own makers cannot approve it, so a batch approved by its drafter approves nothing. Records with open duplicate flags or unapproved parents are left out and listed rather than failing the batch.

## Notes from 2d.R5 (2026-11-24)
- Imports are done through the API only, by named stewards; there is no import command in the operator CLI. Every import step needs a person to hold to the four-eyes rule, and the CLI acts as an unnamed operator. Acting as a named steward from the CLI was rejected because the audit trail would then name the steward, not the operator who ran it.

## Notes from 2d.R6 (2026-11-24)
- The rehearsal on the real list (counts in `docs/braison/increment_2d_import_staging.md`) confirmed the approach: rows that cannot be read safely stay in review, the rest are drafted and approved in batches with none left out. Drafting and batch review run inside one request each and take about 20 s for 5,000 rows; for lists much larger than the client's, they should move to background jobs.

## Notes from 2d.R7 (2026-11-24)
- Drafting and batch review run as queued steps (`import_steps`, job `imports.run_step`): the request checks and queues, the worker acts as the steward who asked. A step refused when it runs is kept failed with the error the request would have had. Permissions are checked when the step is asked for.

## Notes from the product template import (2026-12-29)
- The template (kind `product_template`) names the brand, manufacturer, pack and main supplier, so its rows also become a brand, a stock item and its sale unit. The rules above hold: nothing is guessed, what cannot be read goes to review, and records already in the catalogue are linked and never edited.
- A manufacturer named in the file is linked by name or drafted for review like any other; it is the client's statement, not a guess from a label. A row that names none stays unverified.
- Only the unit sold is drafted. Splitting packs is off, so the pieces in a pack are its conversion, not a second unit for sale (ADR 0010).
- Suppliers are linked in a step of their own after approval, because a supplier item needs an approved stock item. Names are matched exactly after normalizing. A link someone stopped is not started again.
- Prices, buying price and VAT stay in the staged row. Prices wait for opening stock, since a price without a cost cannot be checked against the minimum; VAT waits for the VAT classes.
- Drafting looks for duplicates once, at the end, under one lock for all of an organization's identities (`flag_drafted`); adding or editing a record by hand shares that lock. Before, each drafted record held its own lock until the commit, and a 5,000-row template ran PostgreSQL out of lock space. This applies to the older product list too.
- 2027-01-01, changes decision 4 for the template only: the meanings of the template's own forms are built into the code, so no second person approves them in the system. A pharmacist should read the list once (`braison/four_imports_plan.md`, section 6). Other wordings, and the product list, still need an approved mapping. Products themselves are still approved by a second person.
