# Medina warehouse restructure: plan

Restructure the existing Medina UAT system around a GS1-based warehouse flow for one main warehouse (Nairobi HQ, three halls) and 11 branches.

- **Status:** draft for approval. Written 24 Dec 2026.
- **Approach:** change the system we have, in phases. Do not rewrite it, and do not lose UAT data.
- **3D model of the target warehouse:** https://claude.ai/artifact/Swo8ywcjMhQw11bpa4CBaq

---

## 0. Instructions for coding agents (read first)

1. **Read this whole file before changing code.**
2. **Open the 3D model and use it.** It shows the target layout, every zone, bin code, stock status and example label.
   - With Claude artifact tools, on the owner's account: read artifact slug `d21b103a-ba04-4eeb-93ac-3e06fdb1165a`.
   - In a browser: open the link above. It is **public**: anyone with the link can view it (owner's choice, 24 Dec 2026). The screen designs artifact is public too.
   - Without either: use the copy at `docs/warehouse/medina-hq-3d.html`. It is one HTML file. Search its source for `Z=` (zones and sizes), `ROUTES` (dispatch lanes), `ST=` (statuses) and `TR=` (the seven-step flow).
   - If you can open neither, stop and ask for the file. Do not guess the layout.
3. **What wins when things disagree:** this file, then the 3D model, then existing code behaviour. Report the conflict in your PR.
4. **The code was read, not run,** on 24 Dec 2026: `hassankirwa/medina`, branch `UAT`, commit `cd6e14c`. Phase 0 then checked every row of section 3 against the code: the results, with file and line references, are in `docs/warehouse/current-state.md`. Where that report and this plan differ on what the code does today, the report is right. Follow the code's conventions and `Backend/AGENTS.md`.
5. **Work one phase at a time.** Finish its acceptance tests, open a PR, and wait for approval before starting the next.
6. **All work happens on the git branch `GS1-Medina`** (rules below). Never commit to the UAT or main branch.
7. **Never do these without written approval:**
   - Drop or rename a column that holds UAT data.
   - Edit or delete stock ledger history.
   - Send anything to a live KRA, PPB or DHA system.
   - Print or export a demo GS1 number as if it were real.
8. **Do not hard-code** GS1, PPB or eTIMS codes, GLNs, temperature limits, retention periods or routes. They come from Settings (section 9).

### Git and environments

- **Done 24 Dec 2026:** `GS1-Medina` was created from `UAT` (`cd6e14c`) and `origin/real-branches` was merged into it with the owner's approval (merge `f34287c`, no conflicts).
- One working branch per phase, named `GS1-Medina-phase-0`, `GS1-Medina-phase-1` and so on, with a PR **into `GS1-Medina`**. Do not name them `GS1-Medina/phase-1`: git cannot hold that beside a branch called `GS1-Medina`.
- `GS1-Medina` uses **its own database**, `medina_gs1`, restored from a dump of UAT taken 24 Dec 2026 (local container `medina-gs1-postgres`, port 5435; all 147 tables matched UAT row for row). Never run a `GS1-Medina` migration on the UAT database before Phase 10. Do not point the shared `Backend/.env` at it: pass `DATABASE_URL` per command.
- Bring UAT fixes into `GS1-Medina` at the start of each phase, so the two do not drift apart.
- `GS1-Medina` merges back only in Phase 10, with the owner's approval.
- `GS1-Medina` always runs with `gs1.mode = demo` and `etims.environment = sandbox`.

### Reference material

| Item | Where | Use it for |
|---|---|---|
| 3D warehouse model | Link above | Layout, zones, bin codes, labels, flow |
| Existing Medina screen designs | https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz | Look and feel. W1–W3 warehouse, D1–D4 dispatch, `Transfer`, `Batches`, `StockAdjust` |
| Existing schema | `identity_organization.sql` (line 39: one main warehouse per organization) and the other migrations | Current rules |
| Existing business decisions | BD-07, BD-20 (stock valued at average cost) | Must keep working |

---

## 1. Goal

After this work, staff can scan every movement from the supplier's truck to the branch shelf, and Medina can answer at any moment:

- What do we have, which lot, when does it expire, and in exactly which bin?
- Who released it, who picked it, who checked it?
- Which branches and customers received lot X?

**In scope:** settings, sites and bins, labels, scanning, receiving, quarantine and QA, put-away, refill, picking, packing, dispatch, transfers, branch receiving, returns, recalls, counts, temperature records, migration of UAT.

**Out of scope for now:** telesales, pricing rules, finance beyond what transfers and invoices touch, robots or conveyors, a 3D view inside Medina, offline scanning, more than one main warehouse.

---

## 2. Decisions already made

Do not reopen these without asking the owner.

| ID | Decision |
|---|---|
| D1 | One main warehouse. The three HQ halls are **one** site, not three warehouses. No change to the one-main-warehouse rule. |
| D2 | Only HQ buys from suppliers. Branches order from HQ. |
| D3 | One KRA PIN, Medina's main PIN, for HQ and all 11 branches. Owner confirmed this includes Garissa. |
| D4 | HQ to branch is an internal transfer: transfer note, no sale, no eTIMS invoice. |
| D5 | Transfer price (average cost × (1 + markup)) affects branch profit reports only. Company stock stays at average cost (BD-07, BD-20). |
| D6 | All received stock enters quarantine. Only an authorised QA release, with a second person, makes it sellable. |
| D7 | Earliest expiry first, always, across all halls. |
| D8 | An order line is filled with the largest sealed unit that fits: pallet, then case, then loose packs. |
| D9 | Sealed cases and pallets may be picked straight from bulk. This **replaces** the older note that bulk is never picked directly. |
| D10 | A released pallet may go straight to a dispatch lane without put-away. |
| D11 | A second person checks everything before dispatch. The picker can never be the checker. |
| D12 | The Nairobi branch is on the HQ premises but is a separate site with its own stock, bins, GLN and licence record. |
| D13 | GS1, PPB and eTIMS codes are admin-managed settings, seeded with demo values. |
| D14 | Medina stores pack and case sizes. **Corrected 24 Dec 2026 from the UAT code:** there is no put-away step or move between bins, and no splitting of one order between halls. Both must be built, not extended. |
| D15 | The HQ warehouse does not sell. At the HQ premises only the Nairobi branch sells and invoices. Other branches sell to their own customers. |
| D16 | Build with the planning sizes in section 6. The owner gives real measurements before go-live. |
| D17 | All coding happens on the `GS1-Medina` branch (renamed from `gs1` by the owner, 24 Dec 2026). |
| D18 | `real-branches` is merged into `GS1-Medina`. Its branch codes (`MAIN`, `KAKAMEGA`, `NAKURU`…) stay as the permanent system codes, because a branch code can never change. A **separate 3-letter `site_code`** (section 5: `HQ`, `NKU`, `KCO`…) is added for labels and bin prefixes. `MAIN` keeps its database ID and gets site code `HQ`. (Owner, 24 Dec 2026) |
| D19 | **Stock status model** (owner, 24 Dec 2026): the stock bucket carries quality state only. Released = `available`; Receiving and Quarantine = `quarantine` (Receiving is quarantine stock at a `RECV` location); new buckets `on_hold`, `returned`, `rejected`, `recalled`, `suspected_fake`; `expired` stays; the existing `damaged` stays and is shown as "On hold: damaged". Picked, Ready to ship and In transit are **not** buckets: they come from the location (pick, pack, dispatch, transit) and the handling unit's status. See section 8 |
| D20 | The 3D model and screen-design artifacts stay public. (Owner, 24 Dec 2026) |
| D21 | **Scope of `GS1-Medina`** (owner, 24 Dec 2026): it is UAT reworked to follow the GS1 rules in this plan, the warehouse layout in the 3D model, **and `finance-revision.md`**. Both plans are built on this one branch, in phases, by changing the existing system (section 0), not by starting again. |
| D22 | Already settled by this plan, recorded to remove doubt: the head-of-branch override that lets a picker check their own order is **removed** (D11). QA release is refused to **anyone who drafted or posted** the receipt (D6, 11.1 step 3). "Controlled" is a per-product flag (`is_controlled`) that the pharmacist ticks; BD-34 schedules are not needed to build it. |

---

## 3. Where UAT is today, and the gap

Checked against the code in Phase 0 (24 Dec 2026). Evidence for every row: `docs/warehouse/current-state.md` section 3.

| Need | Today | Work |
|---|---|---|
| One main warehouse plus branches | Yes | Keep |
| Nested locations, bins, transit | Yes. Codes up to 40 characters, unique per **organization**. No way to edit a location after creation | Extend with hall and zone; add an audited update path |
| Quarantine status, QA release by two people | Partly: only the person who **posted** the receipt is refused | Keep; also refuse the drafter (D6); add zone and scan rules |
| Earliest-expiry reservation | Yes, across all locations of one site, concurrency-safe. Transfers only show FEFO; the dispatcher picks batches by hand | Keep; make it work across halls and units; enforce FEFO on transfers |
| Two-step transfers with found/lost | Yes | Add SSCC scanning |
| Pick, then second person packs | Yes, for customer orders. A head of branch can override it with a reason | Add bin and pack scans; remove the override (D11, D22) |
| Pack and case sizes | Partly: each unit is a flat factor of the base unit; no pack → case → pallet chain; no pallet unit. GTINs are in `barcodes`, and **UAT holds no barcodes yet** | Add levels and a pallet unit; load GTINs |
| Moving stock between bins, put-away, splitting an order between halls | No (checked in the code) | Build |
| More than one dispatch spot per site | No: the database allows one | Build |
| Nairobi branch separate from the HQ warehouse | No: one site, `MAIN`, named Nairobi, stores, sells and invoices. BD-52 says the main warehouse may sell | Split (D12, D15). D15 reverses BD-52: record a new BD. A site's kind can never change, so Nairobi is a **new** branch and its stock moves by real transfers at cost + 2% (BD-20, BD-44). Plan the effect on stock, prices, access, open orders and branch profit |
| Recalled, rejected, returned and suspected-fake statuses | No: only available, quarantine, damaged and expired, and **any status can move to any status** | Build the D19 model with a transition table enforced in the database |
| Pick, pack and second check on branch transfers | No: only on customer orders | Build |
| Customer payments and balances | See `finance-revision.md` | Separate plan |
| Stock counts | Yes | Add a schedule |
| Zone type on locations | No: only warehouse / store / bin / transit / dispatch | Build |
| Cold-chain flag on products | Yes, on the product profile | Use it at put-away |
| Controlled and look-alike flags | No | Build |
| Put-away suggestion, pick-face refill | No | Build |
| Location label printing | No | Build |
| GLN per site | No | Build |
| eTIMS branch ID per branch | No | Build |
| Recall report | No | Build |
| Temperature log per zone | No | Build |
| Settings for GS1 and PPB | No | Build |

---

## 4. Rules that shape the design

Checked on 24 Dec 2026. **Recheck before go-live; the first two rows are moving.**

| Rule | Status | What Medina must do |
|---|---|---|
| Unit-level (serial number) traceability | Was due 1 Jan 2027. **The High Court kept mandatory unit-level serialisation suspended** (reported 23 Dec 2026) until the petition is heard; no end date ([Citizen](https://citizen.digital/article/court-gives-digital-health-authority-ppb-go-ahead-to-onboard-n396061)) | Capture the serial whenever a pack has one. Do not require it. Control this with a setting |
| Batch-level traceability | The court said PPB may still enforce it | Require lot and expiry on every movement |
| Facility 360 and Practice 360 | Onboarding may continue. The court said a licence renewal should not be refused only because onboarding is unfinished | Store both IDs per site and per pharmacist |
| PPB premises licences | Annual. Existing licences were due to end 31 Dec 2026 | Store number and expiry per site, with warnings |
| PPB storage rules ([2019 edition](https://kpacentral.or.ke/documents/Good_Distribution_Practices_guidelines_3_7_2019.pdf)) | A November 2023 Version 2 exists and was **not read** for this plan | Default values below are editable settings. Confirm them against Version 2 |
| PPB traceability standard ([PPB page](https://web.pharmacyboardkenya.org/download/standards-for-authentication-and-traceability-of-health-products-and-technologies/)), CEO/EIU/GUD/107 rev. 0, 27 Nov 2026 | **Read in Phase 0.** Events go to the national platform as **GS1 EPCIS 2.0** (XML or JSON-LD): shipping and receiving (with source and destination GLNs), packing and unpacking, decommissioning, recall, destruction. GTINs and GLNs must be registered with PPB before use. DataMatrix starts with GTIN (01); 21, 17, 10 follow in any order; FNC1 after any variable field. Annex VII: stock finished before 1 Jan 2027 may be sold under batch traceability | Store in every scan and ledger event what an EPCIS event needs: time and time-zone offset, site GLN, business step, disposition, GTIN + lot (+ serial, SSCC). The Phase 9 adapter writes EPCIS 2.0 files; it stays off |
| Record keeping (PPB GDP 2019) | Stock records: 5 years for narcotics, 2 years for other drugs. Purchase and sale records: 5 years | Retention settings (section 9); never delete inside the period |
| eTIMS | Each place of sale has its own branch ID under the one PIN | One ID per selling site. Confirm the IDs with the integrator |

Defaults from the 2019 PPB edition: main storage at most 30 °C and 75% humidity; cold storage 2–8 °C; two readings a day; temperature mapping for at least a year, repeated every 2–3 years; yearly calibration; self-inspection twice a year; temperature records kept for shelf life plus one year. **A stricter product label always wins.**

---

## 5. Sites

GLNs below are **demo values** using GS1's example prefix 952. Check digits are valid.

| Site | Code | Type | Route, stop | Demo GLN | Demo eTIMS ID |
|---|---|---|---|---|---|
| Nairobi HQ warehouse | `HQ` | Main, does not sell | – | 9521234000013 | None |
| Nakuru | `NKU` | Branch | A, 1 | 9521234000112 | 01 |
| Kericho | `KCO` | Branch | A, 2 | 9521234000129 | 02 |
| Nandi | `NDI` | Branch | A, 3 | 9521234000136 | 03 |
| Kakamega | `KKG` | Branch | A, 4 | 9521234000143 | 04 |
| Narok | `NRK` | Branch | B, 1 | 9521234000150 | 05 |
| Bomet | `BMT` | Branch | B, 2 | 9521234000167 | 06 |
| Migori | `MGR` | Branch | B, 3 | 9521234000174 | 07 |
| Mombasa | `MSA` | Branch | C, 1 | 9521234000181 | 08 |
| Malindi | `MLD` | Branch | C, 2 | 9521234000198 | 09 |
| Garissa | `GSA` | Branch | D, 1 | 9521234000204 | 10 |
| Nairobi branch | `NBO` | Branch | E, on premises | 9521234000211 | 00 |

- The codes avoid NAK/NAN/NAR, which are easy to confuse. Print the **full town name in large letters** next to the code on every label.
- Nairobi uses eTIMS ID 00, the first location under the PIN, because HQ issues no sales invoices. The integrator confirms the real IDs.
- Routes: A North Rift, B South Rift, C Coast, D North East, E next door. They are proposals and must be editable.
- Keep each branch's registered legal name in its own field. Do not auto-correct names (see open question 1).

---

## 6. HQ layout

Each hall is planned at 28 × 15 m. Hall 3 is one floor up, assumed to sit above Hall 2 with a goods lift. **These are planning sizes, not a survey.**

| Hall | Zone code | Zone | Size (m) | Zone type | Stock allowed |
|---|---|---|---|---|---|
| H1 | `RECV` | Receiving | 6 × 15 | receiving | Receiving only |
| H1 | `QUAR` | Quarantine cage, with a locked cabinet for controlled drugs | 10 × 7 | quarantine | Quarantine only |
| H1 | `COLD` | Cold room 2–8 °C. Position A01 is its quarantine shelf | 5 × 7 | cold | Cold-chain products only |
| H1 | `RELS` | Released, waiting to move | 3 × 5 | staging | Released |
| H1 | `UNEX` | Unexpected goods | 4 × 5 | hold | On hold |
| H1 | `RETN` | Returns | 4 × 5 | returns | Returned |
| H1 | `REJT` | Locked cage in four sections: rejected, expired, recalled, suspected fake | 4 × 5 | blocked | The matching blocked status |
| H1 | `DISP` | Dispatch lanes A–E, one spot per branch | 7 × 15 | dispatch | Ready to ship |
| H2 | `BULK` | Pallet racks | 17 × 15 | bulk | Released, ambient |
| H2/H3 | `LIFT` | Goods lift | 3 × 4 | transfer | In movement |
| H3 | `REFL` | Refill drop | 6 × 5 | staging | Released |
| H3 | `PICK` | Pick shelves | 19 × 7 | pick | Released, ambient, one product per bin |
| H3 | `SLOW` | Slow movers | 7 × 5 | pick | Released, ambient |
| H3 | `CTRL` | Controlled drugs, locked | 7 × 5 | controlled | Controlled products only |
| H3 | `PACK` | Pack and check | 9 × 7 | packing | Picked |

The QA office in Hall 3 holds no stock.

### Bin code format

HQ: `H2-BULK-A03-2B` = hall, zone, aisle + bay, level + position.
Branches: `NBO-PICK-A01-1A` = site code in place of the hall.

```
HQ      ^H[1-9]-[A-Z]{4}-[A-HJ-NP-Z][0-9]{2}-[1-9][A-HJ-NP-Z]$
Branch  ^[A-Z]{3}-[A-Z]{4}-[A-HJ-NP-Z][0-9]{2}-[1-9][A-HJ-NP-Z]$
```

- Letters I and O are never used for aisles or positions.
- Odd bays are on the left and even bays on the right, starting from the main walkway. Levels count up from the floor. Positions run left to right.
- Codes are at most 15 characters, so they fit the 20-character limit of GS1 field 254.
- The branch prefix matters: HQ and the Nairobi branch are side by side, so their bin barcodes must never match.
- Once stock has used a bin, its code is permanent. Retire it; do not reuse or rename it.

### Bins to generate

| Zone | Pattern | Count |
|---|---|---|
| `BULK` | Aisles A–C, bays 01–14, levels 1–3, positions A–B | 252 |
| `PICK` | Aisles A–H and J, bays 01–12, levels 1–5, positions A–C | 1,620 |
| `CTRL` | Aisle A, bays 01–05, levels 1–4, positions A–C | 60 |
| `SLOW` | Aisle A, bays 01–10, levels 1–4, positions A–C | 120 |
| `RECV` | A–C 01–02, `-1A` | 6 |
| `QUAR` | A–B 01–05, `-1A` (A05 is the QA desk: inactive), plus `C01-1A` for the controlled cabinet | 11 |
| `COLD` | A–B 01–02, `-1A` | 4 |
| `RELS` | A01, B01, `-1A` | 2 |
| `UNEX`, `RETN` | A01–A02, `-1A` each | 4 |
| `REJT` | A01 rejected, A02 expired, B01 recalled, B02 suspected fake | 4 |
| `DISP` | A01–A04, B01–B03, C01–C02, D01, E01, `-1A` | 11 |
| `REFL` | A01–A03, `-1A` | 3 |
| `PACK` | A01–A03, `-1A` | 3 |
| `LIFT` | `H2-LIFT-A01-1A`. One bin for the one lift | 1 |

Build a **bin generator** that takes ranges like these. Do not load bins from a fixed file: the racks will change after the site is measured. All 1,620 pick bins may not be built at first, so bins need an active flag.

---

## 7. GS1 rules

| Thing | Identifier | Who issues it |
|---|---|---|
| Site | GLN, field 414 | GS1 Kenya, to Medina |
| Zone inside a site | Same GLN plus extension, field 254, such as `H1-QUAR` | Medina |
| Bin | Medina's own bin code in plain Code 128. Not a GS1 code | Medina |
| Product pack and case | GTIN, field 01 (02 when it describes a pallet's contents) | **The manufacturer.** Medina scans it and never invents it |
| Pallet or shipping box | SSCC, field 00 | Supplier for sealed inbound goods; Medina for anything it packs |
| Lot, expiry, serial, count | Fields 10, 17, 21, 37 | Manufacturer, or whoever prints the label |

### Labels Medina prints

| Label | Barcode | Content |
|---|---|---|
| Bin | Code 128 | `H2-BULK-A03-2B`, with the code in large text |
| Zone sign (receiving, quarantine, cold room, dispatch) | GS1 DataMatrix | `(414)9521234000013(254)H1-QUAR` |
| Shipping box or pallet | GS1-128 | `(00)395212340000010013` |
| Contents, one product and lot only | GS1-128 | `(02)19521234001017(17)271130(37)36(10)PCM2611T` |
| Ship-to branch | GS1-128 | `(410)9521234000112`, plus the full town name |

A box holding several products carries the SSCC only. Its contents live in Medina.

### Rules for code

1. Write **one** GS1 module for parsing, building and check digits. Everything else calls it.
2. Parse by the GS1 field list, not by position. Support the FNC1 / group separator (ASCII 29) after variable-length fields.
3. Reject a wrong check digit on GTIN, GLN and SSCC, with a clear message.
4. Expiry is YYMMDD. A day of `00` means the last day of that month. Store the original string as well.
5. Store GTIN as 14-character text. Never store any GS1 number as a number type, because leading zeros are lost.
6. Issue SSCC serials from a locked database counter. Never reuse one, even after a cancelled print.
7. A sealed supplier pallet keeps its SSCC. When any case is removed, close that SSCC for shipping and give whatever ships a new one.
8. If a barcode will not scan, staff may type lot and expiry, a second person confirms, and the record is marked "typed".

---

## 8. Stock statuses

| Status | Can be reserved? | Can move to |
|---|---|---|
| Receiving | No | Quarantine, On hold |
| Quarantine | No | Released, Rejected, On hold |
| Released | **Yes** | Reserved and picked, On hold, Expired, Recalled |
| Picked | Already reserved | Packed, back to Released |
| Ready to ship | Already reserved | In transit, back to Released |
| In transit | No | Released at the branch, Lost, Returned, On hold |
| On hold | No | Released, Rejected (QA decision) |
| Returned | No | Released, Rejected (pharmacist decision) |
| Rejected, Expired, Recalled, Suspected fake | **Never** | Destroyed or returned to supplier, with evidence |

- **How the statuses are stored (D19):** Released, Quarantine, On hold, Returned, Rejected, Expired, Recalled and Suspected fake are stock buckets. Receiving is quarantine stock at a `RECV` location. Picked, Ready to ship and In transit are where the stock is (pick, pack, dispatch, transit location) and the handling unit's status, with bucket `available`: never store them twice.
- Only listed changes are allowed. Enforce this in the backend or database, not only on screen.
- A recall applies to the lot everywhere at once, including stock in transit and at branches.
- Transfers arrive at a branch already released. Damaged items go to On hold.
- Every change records who, when, why, from, to and device.

---

## 9. Settings module (admin only)

Settings → **Compliance and codes**. All demo values here must be changeable without a deployment.

### Organization settings

| Key | Demo value | Notes |
|---|---|---|
| `gs1.mode` | `demo` | `demo` or `live` |
| `gs1.company_prefix` | `9521234` | From GS1 Kenya. Real Kenyan prefixes begin with 616 |
| `gs1.sscc_extension_digit` | `3` | 0–9 |
| `gs1.sscc_next_serial` | `1001` | Read-only on screen. Moves up only |
| `gs1.require_pack_serial` | `false` | Turn on only when the law requires it |
| `ppb.reporting_mode` | `off` | `off`, `export` or `api` |
| `etims.environment` | `sandbox` | `sandbox` or `production` |
| `storage.ambient_max_c` / `storage.max_humidity` | `30` / `75` | PPB 2019 defaults |
| `storage.cold_min_c` / `storage.cold_max_c` | `2` / `8` | |
| `storage.readings_per_day` | `2` | |
| `calibration.interval_months` | `12` | |
| `mapping.repeat_months` | `24` | PPB range is 2–3 years |
| `self_inspection.per_year` | `2` | |
| `licence.warn_days` | `90, 60, 30, 7` | |
| `expiry.warn_days` | `180, 90, 30` | Owner to confirm |
| `picking.round_up_percent` | `10` | 46 packs against a case of 50 suggests one full case |
| `records.retention_years_narcotics` / `records.retention_years_stock` / `records.retention_years_sales` | `5` / `2` / `5` | PPB GDP 2019 |

### Settings for each site

| Field | Demo value for HQ |
|---|---|
| GLN | `9521234000013` |
| eTIMS branch ID | None (HQ does not sell). Nairobi branch: `00` |
| Registered legal name | As on the licence |
| PPB premises licence number and expiry | `DEMO-PPB-PREM-0001`, 31 Dec 2027 |
| Facility 360 ID | `DEMO-F360-0001` |
| Pharmacist in charge, registration number | Demo user, `DEMO-PPB-PHARM-0001` |
| Practice 360 ID | `DEMO-P360-0001` |

Number the branches 0002–0012 in the order of section 5. The real PPB number formats were not confirmed, so the demo values are clearly fake on purpose. **Treat these fields as free text with no format check** until the owner supplies real examples.

### Behaviour

1. **Access:** only an admin can edit. The superintendent pharmacist and finance can view.
2. **Checks on save:** GLN and prefix are digits, GLN has 13 with a valid check digit, no two sites share a GLN or an eTIMS ID. The eTIMS ID is required only for sites that sell.
3. **History:** each change stores old value, new value, who, when, reason and start date. Nothing is overwritten.
4. **Already-issued codes never change.** Labels, SSCCs and documents keep the value they were created with. New settings apply only to new records.
5. **Demo safety:**
   - Every label, transfer note and export shows "DEMO – NOT FOR REAL STOCK".
   - A banner shows in the app.
   - PPB reporting and production eTIMS are blocked.
6. **Going live** is a checklist, not a switch. It is refused while any prefix or GLN begins with 952, any code contains `DEMO`, any active site is missing a GLN or licence, any selling site is missing an eTIMS ID, or the hall sizes and bins have not been confirmed against real measurements. Two people approve. Going back to demo in production is blocked.
7. **Reprint list:** after go-live, show every active label that still carries demo codes.
8. API credentials do not belong in this table. Keep them in the project's secret store.

---

## 10. Data changes (proposed)

Match the real schema and naming. Add first, backfill, then tighten.

| Table | Change |
|---|---|
| `organization_settings`, `site_settings`, `settings_history` | New. Section 9 |
| Sites (existing warehouse and branch records) | Add site code, GLN, legal name, route, stop number |
| `locations` | Add `site_id`, `hall`, `zone_code`, `zone_type`, `aisle`, `bay`, `level`, `position`, `active`, `pick_sequence`, `max_units`, `single_sku`. Keep `location_type` and its current values |
| `location_code_aliases` | New. Maps old codes such as `MAIN-BULK-A03-2B` to the new ones, so old labels still scan |
| Products | Reuse the profile's cold-chain field. Add `is_controlled`, `storage_min_c`, `storage_max_c`, `lookalike_group_id`, `slow_mover` |
| Product packaging | Extend the existing pack and case data: level (pack, case, pallet), GTIN, packs per unit |
| `handling_units` | New. SSCC, type, status, parent, sealed flag, issuer, site, location |
| `handling_unit_contents` | New. Product, lot, expiry, quantity, serials if captured |
| Stock balance and ledger | Add handling unit and zone-aware location. Ledger stays append-only |
| `scan_events` | New. Raw scan, parsed fields, action, result, user, device, time, idempotency key |
| `tasks` | New, or extend existing: put-away, refill, pick, check, load, count |
| `routes`, `route_stops`, `loads` | New, or extend dispatch |
| `temperature_readings`, `sensors`, `calibrations` | New |
| `recalls`, `recall_lines` | New |
| `compliance_dates` | New. Licences, mapping, calibration, self-inspection |

**Must always be true (test these):**

- Quantity in the ledger equals quantity in the balances, per site, product, lot and status.
- No stock is negative.
- An open pallet or box has one location.
- A bin marked `single_sku` holds one product.
- Total company stock value does not change because of a transfer or a move between bins.

---

## 11. Workflows

### 11.1 Main flow (the model's seven steps)

| Step | Scan | System does | Refuses |
|---|---|---|---|
| 1. Receive | Purchase order, SSCC or case, lot, expiry | Compares with the order, creates the pallet record, status Receiving | Expired goods; unknown product (send to `UNEX`) |
| 2. Quarantine | Pallet, then `QUAR` bin | Status Quarantine. Not reservable | A quarantine item scanned to any other zone |
| 3. QA decision | Pallet | Checklist: damage, paperwork, supplier licence, recall list, cold logger. Release, hold or reject by lot. Second person confirms | Same person twice; a cold item without a temperature result |
| 4. Put away, or straight to dispatch | Pallet, then bin | Suggests a bin, records the actual one | Wrong zone for the product; blocked status |
| 5. Refill | Case, from-bin, to-bin | Creates tasks when a pick bin falls below its minimum. Earliest expiry first | Wrong lot order without a reason |
| 6. Pick and check | Bin, then pack or case | Moves to Picked. Hall 3 packs loose items into a box with a new SSCC. Second person checks | Wrong bin, product or lot; picker checking their own work |
| 7. Load and deliver | SSCC, then lane, then truck | Status In transit, transfer note | A box for another branch; an incomplete order |

Branch side: scan SSCC → confirm contents → put away → sell. Differences use the existing found/lost step.

### 11.2 Choosing the unit to pick

```
function plan(line):
  need = line.packs
  for lot in released lots allowed for this product, earliest expiry first:
      while need > 0 and an intact pallet of lot has packs <= need: take pallet; need -= its packs
      while need > 0 and a sealed case of lot has packs <= need:    take case;   need -= its packs
      take loose packs of lot up to need;                                         need -= taken
      if need > 0 and lot still has sealed stock:
          create a refill task for one case of this lot; take the rest loose from it; need = 0
  if need > 0: send to shortage handling
```

- Read pack quantities from the real pallet or case, not from the standard size, because part pallets exist.
- Before planning, suggest rounding up when the order is within `picking.round_up_percent` of a full case. Never for controlled, short-dated or slow-moving products. The orderer decides.
- Controlled products are picked only from `CTRL`; cold products only from `COLD`.
- Skipping an earlier lot needs a reason and a supervisor.
- Example with 50 packs to a case and 36 cases to a pallet: 30 packs = 30 loose; 130 = 2 cases + 30 loose; 1,800 = 1 pallet; 2,000 = 1 pallet + 4 cases.

### 11.3 Joining an order split between halls

- One order creates separate tasks for Hall 2, Hall 3, `COLD` and `CTRL`.
- All parts meet at the branch's spot in its `DISP` lane. Show progress such as "2 of 3 boxes arrived".
- The load cannot close until every part has arrived and been checked, or a supervisor approves a part shipment.
- Cold items stay in `COLD` and join at loading.
- Load the last stop first.
- Nairobi (lane E) uses the same scans, delivered by trolley, with a daily top-up.

### 11.4 Customer sales served from HQ stock

HQ cannot issue a customer invoice. When a Nairobi customer needs stock that is still in the HQ warehouse:

1. The Nairobi branch takes the order.
2. HQ picks, packs and checks it as usual.
3. In one transaction, Medina records the transfer HQ → Nairobi, then the sale from Nairobi. The goods can leave from the HQ dispatch lane without going onto Nairobi's shelves.
4. The eTIMS invoice carries Nairobi's branch ID.

If either half fails, neither is saved. Phase 0 must check whether telesales now sells straight from main-warehouse stock, as the existing screen designs suggest. If it does, those orders move to this flow.

### 11.5 Put-away rules, in order

1. Status must be Released.
2. Controlled goes to `CTRL`. Cold goes to `COLD`. Otherwise `BULK`, or `PICK` or `SLOW` for part cases.
3. If the product's temperature limit is stricter than the zone's, refuse.
4. Do not place look-alike products in neighbouring bins.
5. Prefer the bin nearest the lift for fast sellers and low levels for heavy goods.
6. Staff may choose another valid bin. They may not override rules 1–3.

### 11.6 Exceptions that must work

| Area | Case | Result |
|---|---|---|
| Receiving | Short delivery | Receive what arrived; keep the order open |
| | Too many, wrong or unknown item | `UNEX`, On hold, buying decides |
| | Several lots on a pallet | Separate record for each lot |
| | Damaged | On hold with a photo; supplier claim |
| | Short expiry | QA and buying decide |
| | Cold delivery | Straight to the cold quarantine position; logger result required |
| | Controlled delivery | Two people count; locked cabinet; register entry |
| Storage | Bin already full | Choose another; create a count task |
| | Expired | Blocked automatically on the day; task to move to `REJT` |
| Picking | Bin empty but system shows stock | Take the next-earliest lot; create a count task |
| | Not enough stock | Part ship, back-order or share out by supervisor |
| | Damaged pack | On hold; pick another |
| | Check fails | Back to the picker; error recorded |
| | Cancelled after picking | Return to bin by scan |
| | Urgent | Priority changes; checks do not |
| Dispatch | Wrong box at truck | Refuse; show the right lane |
| | Branch count differs | Found/lost, investigated |
| | Delivery refused | Returned, to `RETN` |
| Returns | Customer or branch return | Returned; pharmacist decides. Resale only if unopened, undamaged, in date and recorded |
| Quality | Recall | Block the lot at every site; list who received it; track what came back |
| | Suspected fake | `REJT` section B02; record the PPB report |
| | Temperature out of range | Hold everything in the zone until QA decides |
| Operations | Lift broken | Hall 2 orders continue; Hall 3 tasks can be paused |
| | System down | Numbered paper forms, entered later with the original time and marked "late entry" |

### 11.7 Counts

- Fast and high-value products monthly, the rest quarterly. Intervals are settings.
- Counters do not see the expected quantity.
- A difference needs a recount, then supervisor approval, then a ledger entry with a reason.

---

## 12. Screens

Reuse the existing Medina design. Warehouse screens are built for phones and handheld scanners first.

| Screen | Purpose |
|---|---|
| Settings: Compliance and codes | Section 9, with history, demo banner and go-live checklist |
| Sites and locations | Site, hall, zone and bin tree; bin generator; label printing |
| Receive | Scan against a purchase order |
| QA queue | Lots waiting, checklist, release, hold or reject |
| My tasks | Put-away, refill, pick, check, load and count for this user |
| Scan and do | One scan box: shows what the item is and the actions allowed |
| Packing check | Extends the existing W3 screen |
| Dispatch lanes | Lanes A–E, progress per branch, close load |
| Branch receive | Scan SSCC, confirm, report differences |
| Recall | Block, list recipients, track recovery |
| Temperature | Readings, alarms, held stock |
| Compliance calendar | Licences, calibration, mapping, self-inspection |

Every scan gives an answer people can see and hear: green and a tone for accepted, red with the reason for refused. Large touch targets. A scanner that types like a keyboard must work without extra software.

---

## 13. Permissions

Map these to existing roles.

| Action | Admin | Pharmacist / QA | Supervisor | Warehouse | Branch | Finance |
|---|---|---|---|---|---|---|
| Edit codes and settings | Yes | View | – | – | – | View |
| Generate bins, print labels | Yes | – | Yes | Print | Own site | – |
| Receive, move, pick, load | – | – | Yes | Yes | Own site | – |
| Release or reject | – | Yes | Second person | – | – | – |
| Check packing | – | Yes | Yes | Yes, not own pick | Own site | – |
| Controlled drugs | – | Yes | Yes | Named people only | Named people only | – |
| Recall, suspected fake | – | Yes | View | View | View own | View |
| Approve count difference | – | – | Yes | – | Own site head | View |
| See cost | – | – | – | – | – | Yes |

Being an admin does not give anyone the right to release stock. Enforce permissions and two-person rules in the backend.

---

## 14. Moving UAT across

1. Take a full backup and prove it restores. **Known problem (found 24 Dec 2026):** a plain `pg_restore` of UAT fails, because SQL function `barcode_key(text)` calls `gtin_check_digit_ok` without `public.`, so the `barcodes` table and 17 dependent objects are not created. Fix it with a migration (qualify the call or `SET search_path`) on UAT before relying on any backup.
2. Run a **before report**: quantity and value by site, product, lot and status; open orders, transfers and reservations; list of locations.
3. Add new columns and tables. Nothing existing is removed.
4. Map the existing main warehouse to site `HQ`. Keep its database ID.
5. Match the existing branches to the 11 in section 5. A person confirms each match. Do not create duplicates.
6. Generate the new bins beside the old ones.
7. Move stock to new bins through **ledger moves with reason "restructure"**, never by editing balances. If an item's real bin is unknown, use a temporary `H2-BULK` or branch "unsorted" location, and a count finds its true bin.
8. Old codes keep working through the alias table.
9. Let open orders and transfers finish the old way. New ones use the new flow.
10. Run the **after report**. Quantity, value and lot totals must match the before report exactly. If not, stop.
11. Rehearse twice on a copy before touching UAT.

Each phase sits behind a feature flag that can be switched per site. Old and new must not both write the same stock movement.

---

## 15. Phases

Each phase ends with a demo to the owner and an approved PR.

**Order of work on `GS1-Medina` (owner, 24 Dec 2026, with D21):** warehouse Phase 1 (settings, GS1 module, demo safety) first; then finance F1 (per branch: cash till, own Safaricom till number, own Gulf account number under the shared paybill 985050; Nairobi `0900364801`, the rest `DEMO`); then warehouse Phases 2–3, finance F2–F3, and onward, alternating where one depends on the other. One PR and one owner approval per phase.

### Phase 0: Find out what is there
- [x] Record the stack, how to run, test and migrate, and the module list in `docs/warehouse/current-state.md`.
- [x] Confirm or correct every row of section 3, with file and line references.
- [x] List constraints that conflict with section 10, including `identity_organization.sql:39` and the length limit on `locations.code`.
- [x] Add tests that lock in current behaviour: reservation, transfers, QA release, average cost.
- [x] Put the 3D model file at `docs/warehouse/medina-hq-3d.html`.
- [x] Create the `GS1-Medina` branch and its own database copy (`medina_gs1`).
- [x] Check how telesales and customer orders use main-warehouse stock today (section 11.4).
- [x] Propose final table names (`current-state.md` section 9).

**Done when:** the owner has approved the current-state report. No feature code in this phase.

### Phase 1: Settings and demo codes
- [x] Settings tables, history and admin screen.
- [x] GS1 module: check digits, parse, build.
- [x] Demo seed for 12 sites.
- [x] Demo banner, watermark and blocks.

**Done when:** an admin changes a GLN and sees history; a wrong check digit is refused; a non-admin gets a refusal from the API; go-live is refused while any 952 or `DEMO` value remains; a label issued earlier still shows its original code.

### Phase 2: Sites, zones, bins and labels
- [x] Zone type and new location fields, bin generator, aliases.
- [x] Bin, zone and aisle label printing.
- [x] Backfill existing locations.
- [ ] Owner: print sample bin labels and a zone sign and scan them on the real scanner.

**Done when:** the generator produces exactly the counts in section 6; no code repeats; printed samples scan correctly on the real scanner; an old bin label finds its new bin; stock totals are unchanged.

### Phase 3: Products and scanning
- [x] GTIN per pack level; cold, controlled and look-alike flags; temperature limits.
- [x] Scan endpoint with idempotency and scan log.
- [x] Report of products missing a GTIN, case size or flags.
- [ ] Owner: switch on the `scanning` flag at a pilot site, then have the pharmacist fill in the controlled flags and storage limits the gaps report lists.

**Done when:** scanning a pack fills product, lot, expiry and serial; the same scan sent twice creates one movement; an expired pack is refused everywhere.

### Phase 4: Receiving, quarantine and QA
- [x] Receive by SSCC or case; pallet records; status rules in the backend.
- [x] QA queue and checklist, two-person release.
- [x] Receiving exceptions from 11.6.
- [ ] Owner: switch on the `receiving_qa` flag at a pilot site and give `inventory.quality.confirm` holders (quality officer, receiving verifier, branch manager) the two-person release.

Built 2026-12-27 (ADR 0020, BD-63). Deviations: a hold stays one person's act (it only makes stock less usable); release and rejection need two. Scans are refused where the flag is off, so legacy sites type receipts as before. Over-deliveries, unknown items and items not on the order are refused at the scan and kept as exceptions for buying, not posted to an UNEX location. The damage photo is kept as a reference, not uploaded. The cold delivery's receipt location must be a receiving, quarantine, cold or hold zone, not COLD-A01 in particular.

**Done when:** quarantined stock cannot be reserved by any route, API included; one person cannot do both sign-offs; a mixed-lot pallet becomes separate lots; a cold delivery cannot be released without a temperature result.

### Phase 5: Put-away and refill
- [x] Bin suggestion and rules in 11.5; straight-to-dispatch.
- [x] Minimum and maximum per pick bin; refill tasks; lift movements.

Built 2026-12-27 (ADR 0022, BD-67). Deviations: rules 2 and 3 are database rules for every posting into a storage bin (bulk, pick, controlled, cold), so Scan and do obeys them too; a product the pharmacist has not marked controlled or not gets no suggestion; Medina has no weights, so "heavy goods low" ranks low levels first for every product; the put-away list is computed from released stock waiting in receiving, quarantine, hold and staging zones, not stored as tasks; only whole pallets or cases go straight to a lane; a full bin's count task waits for Phase 8.

**Done when:** a controlled product cannot be put in `PICK`; look-alikes are not suggested next to each other; a low bin creates one refill task, not several; a released pallet reaches a lane without a bulk bin.

### Phase 6: Pick, pack and check
- [ ] Unit choice in 11.2, split tasks, new SSCC for packed boxes.
- [ ] Scan-to-pick, separate checker, shortage and wrong-item handling.

**Done when:** all four quantity examples in 11.2 give the stated result; an older lot in Hall 3 is used before a newer case in Hall 2; the picker cannot check their own order; two people cannot reserve the same last pack.

### Phase 7: Dispatch, transfers and branches
- [ ] Lanes, routes, load closing, SSCC loading.
- [ ] Branch receiving by SSCC; Nairobi trolley transfer.
- [ ] eTIMS branch ID on **sales** invoices, in sandbox.
- [ ] Nairobi sales served from HQ stock (section 11.4).

**Done when:** a box for Kericho is refused on the Narok load; an incomplete order cannot leave without approval; a transfer creates no eTIMS invoice; a sale does; HQ cannot issue a sales invoice by any route, API included; a Nairobi sale from HQ stock records both the transfer and the sale, or neither; company stock value is the same before and after a transfer.

### Phase 8: Returns, recalls and counts
- [ ] Returns, blocked stock sections, destruction record.
- [ ] Recall across all sites.
- [ ] Cycle-count schedule.

**Done when:** one recall blocks a lot at HQ, in transit and at a branch; the report lists every recipient and quantity; a return cannot reach a sellable bin without a pharmacist.

### Phase 9: Temperature, compliance and reporting
- [ ] Read the current PPB storage guideline and traceability standard first; update settings and this plan.
- [ ] Temperature log, zone holds, calibration and licence calendar.
- [ ] Batch traceability export. Any PPB or DHA API sits behind an adapter and stays off.

**Done when:** an out-of-range reading holds the zone's stock; a licence near expiry warns the right people; the export lists every movement of a chosen lot.

### Phase 10: Rehearse and go live
- [ ] Owner supplies real hall sizes, doors, pillars, stairs and lift. Regenerate bins and update the 3D model **before printing labels**.
- [ ] Two migration rehearsals, training, printed labels, paper fallback forms.
- [ ] Merge `GS1-Medina` after owner approval.
- [ ] Replace demo codes with real ones and run the go-live checklist.
- [ ] Start with HQ and the Nairobi branch, then add branches route by route.

**Done when:** the after report matches the before report; a full day runs at HQ and Nairobi with no unexplained stock difference; the owner and the superintendent pharmacist sign off.

---

## 16. Test data

Use the model's test batch so that the system and the 3D view tell the same story.

| Field | Value |
|---|---|
| Product | Paracetamol 500 mg tablets, pack of 100 |
| Pack GTIN / case GTIN | `09521234001010` / `19521234001017` |
| Lot, expiry | `PCM2611T`, 30 Nov 2027 |
| Supplier pallet SSCC | `395212340000010013` |
| Path | `H1-RECV-A01-1A` → `H1-QUAR-A01-1A` → `H1-RELS-A01-1A` → `H2-BULK-A03-2B` → `H3-REFL-A01-1A` → `H3-PICK-C05-3B` → `H1-DISP-A01-1A` (Nakuru) |

The model shows this one batch at all seven stops at once so that people can see each label. In Medina it is in one place at a time, and the packed box gets a new SSCC.

The seed also needs: a cold product, a controlled product, a look-alike pair (amlodipine 5 mg and 10 mg), and lots that are expired, recalled, on hold and near expiry.

**One automated end-to-end test** must follow the path above, from purchase order to Nakuru's shelf, and then recall the lot.

---

## 17. Risks

| Risk | Reduce it by |
|---|---|
| Demo codes reach real stock | Watermark, blocks and go-live checklist |
| Stock totals change during migration | Before and after reports; ledger moves only; two rehearsals |
| Staff skip scans, mainly between HQ and Nairobi | Separate bins and labels; daily small counts at the start |
| Traceability rules change after the court case | Settings, an adapter, and no hard-coded rule |
| Suppliers' packs lack a usable barcode | Typed entry with a second person; report by supplier |
| Racks differ from the plan | Bin generator; measure before printing labels |
| Hall 3 gets too hot | Log temperatures there before buying shelves |

---

## 18. Questions for the owner

Agents: use the default until answered, and list the default in your PR.

| # | Question | Default |
|---|---|---|
| 1 | Garissa's registered name is "Medina Pharmacy Ltd" in the owner's list, while the others are "Medina Remedies Limited". Which name goes on its invoices? | The name registered with the main PIN |
| 2 | Bomet and Kericho are written "Remidies". Is that how they are registered? | Store the name as given; flag for correction |
| 3 | Which scanners and label printers? | Keyboard-type scanner; PDF labels |
| 4 | How many products are picked loose, from three months of orders? | Activate half the pick bins |
| 5 | Route days, cut-off times and trucks? | Routes in section 5, no fixed days |
| 6 | Real GS1 prefix, GLNs, PPB, Facility 360 and eTIMS codes? | Demo values until go-live |
| 7 | Does one PPB licence cover all three halls, and does the Nairobi branch need its own? | One licence record for HQ, one for Nairobi |

| 8 | Sample data: UAT calls branch A Mombasa and B Kisumu; `real-branches` calls A Kakamega and B Mombasa. Kisumu is not a branch. Which wins? | Not needed for GS1 work; leave as merged |

**Answered on 24 Dec 2026:** one main PIN for every branch (D3); HQ does not sell, the Nairobi branch does (D15); planning sizes stay until go-live (D16); code on `GS1-Medina` (D17); merge `real-branches` and keep its codes with a separate site code (D18); status model (D19); artifacts stay public (D20); one branch for both plans (D21); D11, D6 and the controlled flag confirmed as written (D22).

---

## 19. Finished means

- [ ] Every phase's "done when" list passes in UAT.
- [ ] The end-to-end test in section 16 passes.
- [ ] Every GS1, PPB and eTIMS code is editable by an admin and none is hard-coded.
- [ ] Any lot can be traced from supplier to every recipient in one report.
- [ ] Migration reports match exactly.
- [ ] `docs/warehouse/` holds this plan, the 3D model, the current-state report and a short guide for each role.

### First prompt for a coding agent

```
Read docs/warehouse/plan.md and plans/pending/finance-revision.md in full.
Open the 3D model at
https://claude.ai/artifact/Swo8ywcjMhQw11bpa4CBaq
or, if you cannot, docs/warehouse/medina-hq-3d.html.
Work on GS1-Medina (UAT and real-branches are already combined there).
Read docs/warehouse/current-state.md: Phase 0 is done.
Do only the phase the owner has approved. Do not write feature code, and do not touch the UAT database.
Produce docs/warehouse/current-state.md with file and line references,
correct anything in section 3 that is wrong, and list your questions.
Then stop and wait for approval.
```
