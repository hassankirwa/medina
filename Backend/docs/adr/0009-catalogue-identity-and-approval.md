# ADR 0009: Catalogue identity and approval

Status: accepted (2026-11-18, Braison; shared with the lead dev for review). Plan: [increment 2a](../braison/increment_2a_catalogue_core.md).

## Decision
1. **One lifecycle for every catalogue record.** Ingredients, manufacturers, brands, formulations, products and SKUs all go `draft → in_review → approved → inactive`. A reject sends `in_review` back to `draft` and needs a comment. One state machine in the domain serves all six, so nothing unreviewed can sit under an approved SKU.
2. **Four-eyes approval.** The approver must not be anyone who drafted, edited or submitted the record (the domain rule `catalogue::lifecycle::review` takes all of them as "makers"; tightened from "submitter only" in 2a.3 so that A drafting and B merely submitting cannot let A approve). The application passes the makers; a database CHECK additionally refuses approver = submitter. Heads of branch and the super administrator hold both `catalogue.draft` and `catalogue.approve` (BD-46; earlier the `catalogue_steward` role did), so the permission model alone cannot enforce it. When ADR 0007's approval rules are built, this hard rule becomes the default rule for catalogue keys.
3. **Approved identity is frozen.** After approval, identity fields (ingredients and strengths, dosage form, route, release type, manufacturer, brand, base unit) cannot change. A change means a new SKU or a new version. Non-identity fields (display label, notes) can be edited with `expected_version`.
4. **Product kinds.** `medicine` requires a formulation. `device` forbids one and carries device attributes (capacity, size, gauge, sterility). `other` is for remaining goods. No ingredients are invented for non-medicines.
5. **Duplicates are flagged, never merged.** A normalized identity key raises a duplicate flag that a person resolves (`not_duplicate` or `duplicate`) before approval.

## Why
Medicine identity is the base for search, pricing, stock and planning (PRD §7, `KB/doc.md` §2). A wrong identity or silent merge would spread into every later module. Reviewing every level and freezing approved identity keeps history and stock postings interpretable.

## Consequences
- Catalogue onboarding needs two people. A one-person site cannot approve its own catalogue changes.
- Operational queries (search, stock, sales, planning) use approved records only; an inactive SKU stays readable for history.
- Increment 3 can rely on a SKU's base unit never changing after approval.
- Planning (ADR 0008) keys every number to an approved SKU; see [planning_design.md](../planning_design.md) §15.

## Amendment (2026-12-05, products module phase 1)
A product's **profile** (category, schedule `otc`/`rx`, PPB registration number, storage instructions, cold chain) is non-identity and lives in `product_profiles`, apart from the product row. Holders of `catalogue.draft` write it while the product is a draft or approved, with `expected_version` and an `Idempotency-Key`; every change is audited. Phase 1 has no approval step for it (BD-41, provisional, product owner to confirm). Because it is a separate row, a profile edit never bumps the product's version and never makes the editor a maker of the product for decision 2.
