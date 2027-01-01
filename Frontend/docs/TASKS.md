# Frontend tasks (tracker)

Plan: [FRONTEND_PLAN.md](FRONTEND_PLAN.md). Branch: `HassanFrontend`. Started 2026-11-21.

Status: `todo` → `doing` → `done` (or `blocked`). Update this file in the same commit as the work. IDs match plan §7.

## Current slice: F2 Products and catalogue

Goal: everyone with catalogue access finds approved products and sees stock at their working branch; catalogue editors (procurement, warehouse, heads of branch) draft every record type and a second person with approval rights (a head of branch or the admin) reviews it, in the browser. Built against the real API (increments 2a–2c and 3), with mock mode for tests.

**Gate (plan §7 F2):** met on 2026-11-27.
- Two different stewards take a synthetic product from draft to approved in the browser: ingredient → formulation → product → SKU → unit → barcode → alias, including a rejection with a comment and an edit of the returned draft. The maker's own Approve is disabled with the reason. Telesales (`agent.a@`) finds the product only after approval. Checked by a hand-run headed Playwright walkthrough against the local stack (20 steps, all passing).
- `npm run check` is green: 54 unit and integration tests, and 41 end-to-end runs (14 specs × 3 widths; one keyboard spec skipped on phone).

## Previous slice: foundation, sign-in and workspace

Goal: every user can sign in, land in the right branch, see only the modules their roles open, and sign out. Every screen works at phone, tablet and desktop width. Built against the real Keycloak and API (increment 1), with a mock mode for UI work.

**Gate:** met on 2026-11-21.
- A dev user (`agent.a@medina.test`) signs in through the themed Keycloak page, the API returns `/me`, the workspace shows the five telesales modules, and sign-out returns to "You've signed out". Checked by hand-run Playwright at all three widths against the local stack.
- `npm run check` is green.
- 26 unit and integration tests pass.
- 32 end-to-end runs pass (11 specs × 3 widths; the keyboard shortcut spec is skipped on phone).

## Step tracker

### F0. Foundation

| ID | Task | Status | Notes |
| --- | --- | --- | --- |
| F0.1 | Frontend ADR: stack, layout, conventions | todo | Stack in use matches plan §5; write the ADR before the next slice |
| F0.2 | Clean up designs: remove duplicate review PNGs, mark canonical files | todo | Needs the team's OK to delete files (plan §4.1) |
| F0.3 | Decide the open design questions (plan §4.2, §4.3, §8) | todo | Business input needed |
| F0.4 | Scaffold: Vite 8, React 19, TypeScript 5.9 (strict), ESLint, Prettier, Vitest, Playwright, CI | done | TypeScript 6/7 not yet supported by openapi-typescript and typescript-eslint. CI: `.github/workflows/frontend.yml` |
| F0.5 | Generated API types + drift check | done | `npm run gen:api`; `check:api` fails CI when `openapi.json` changes without regenerating |
| F0.6 | Design tokens in Tailwind (colours, radii, shadows, type) | done | Sampled from the designs; provisional until brand confirms (plan §8 Q1). Font: Plus Jakarta Sans (OFL) |
| F0.7 | Logo SVG trace, favicon, PWA icons | todo | PNG logo in use |
| F0.8 | Base components | doing | Done: Logo, WaveBackground, StatusScreen, Sheet (bottom sheet), Spinner, button/glass/chip styles. Todo: Input, Select, Table → card list, Pagination, Tabs + bottom tab bar, Stepper, Timeline, Toast, sticky summary bar |
| F0.9 | Component catalogue (Storybook or Ladle) at three widths | todo | |
| F0.10 | Design the missing screens (Appendix A) in priority order | todo | |
| F0.11 | Mock mode: synthetic personas + MSW, excluded from production bundles | done | `npm run dev:mock`; 8 personas covering roles, branch shapes and account errors. Production build checked to contain no mock code |

### F1. Shell, sign-in and administration

| ID | Task | Status | Notes |
| --- | --- | --- | --- |
| F1.1 | OIDC sign-in/out with Keycloak (PKCE), refresh, session expiry | done | `oidc-client-ts`, tokens in sessionStorage (per tab). Sign-out revokes in Medina (`POST /me/sign-out`) then ends the Keycloak session. Dev proxy instead of CORS |
| F1.2 | Keycloak login theme from the sign-in design | done | `Backend/deploy/keycloak/themes/medina`. Restyles login, forgot password and every other Keycloak page. Realm JSON sets `loginTheme`; existing dev Keycloaks need the one-off command in the runbook |
| F1.3 | Responsive app shell: top bar, breadcrumb, branch switcher, user menu, footer | done | Phone: compact bar, back link, branch switcher as bottom sheet. Desktop: dropdowns |
| F1.4 | Workspace module grid, `Ctrl/⌘ K` search, filtered by permissions | done | 14 modules (Accounts & Finance and Payments hidden: out of scope). Permissions = organization + working branch |
| F1.5 | API layer: auth header, error envelope, request ID | done | `ApiError` with field errors; 401 → session expired. Idempotency-key and `expected_version` helpers come with the first command screen (F1.6) |
| F1.6 | User administration | in progress | Built: users list with Resend invitation and Reset password (`/users`), employee import. To do, need design (Appendix A.15): invite one person, user detail, roles matrix. API ready |
| F1.7 | Audit log viewer | todo | Needs design. API ready |
| F1.8 | Organisation: branches and locations | todo | Needs design. API ready |
| F1.9 | My tasks inbox and global search | todo | Needs design (A.1) |
| F1.10 | Auth and system-state screens | done | Signed out, session expired, account not set up, account suspended, sign-in failed, choose working branch, API unreachable (retry), no access to module, page not found |
| F1.11 | Module placeholder pages | done | Each module explains what it does, the increment it waits for, and its first planned screens |
| F1.12 | More modules as placeholders | done | Added My Tasks (any approval permission), Data Import (`imports.*`), Quality (`inventory.quality.release`), Planning (`planning.*`), Audit Trail (`audit.read`). Accounts & Finance and Payments return as muted "later phase" tiles for `accounts.read` holders. Reports now gated to managers, not `audit.read` |

### F2. Products and catalogue

| ID | Task | Status | Notes |
| --- | --- | --- | --- |
| F2.1 | Design catalogue screens (list, detail, draft form, review) | done | Designed in code in the workspace's visual language; no design file yet |
| F2.2 | Catalogue list per collection with status filter and cursor paging | done | `/products/catalogue?collection=&status=`. Sidebar of record types on desktop, select on phone and tablet. "Show more" pages with `next_cursor` |
| F2.3 | Draft forms per record type, nested field errors | done | All nine types. Formulation lines with exact strengths (and per-volume), device attributes, units with whole-number factors. Field errors from `VALIDATION_FAILED` land under their field, including `ingredients[0].strength.amount`. One `Idempotency-Key` per intent; edits send `expected_version` and explain `VERSION_CONFLICT` |
| F2.4 | Review actions: submit, approve, reject (comment required), deactivate; self-approval disabled with reason | done | Record page and review queue (`/products/review`): "Waiting for you" and "Your submissions" apart |
| F2.5 | Duplicate flags: list on a record, resolve | done | Side by side with the candidate; "Not a duplicate" / "Is a duplicate" with a note |
| F2.6 | Packaging: units, conversions, barcodes, aliases | done | On the SKU's record and the product page; "Add" opens the form prefilled with the SKU or owner |
| F2.7 | Product detail view | done | `/products/p/:id`: identity, strength, packs, units, barcodes, aliases, stock by location and batch at the working branch, history for `audit.read` |
| F2.8 | Product browser with search and branch stock | done | `/products?q=`: approved products when empty; search tiers and "matched on" shown; available and on-hand per SKU at the working branch with `inventory.stock.read`. This is F3.1's search without the filters and tags (2c reduced) |
| F2.9 | Barcode lookup (scan to open) | blocked | The 2c barcode search tier is "left for later" in the backend |
| F2.10 | Record history | done | Audit trail for `audit.read`; everyone else sees the review timeline (drafted, submitted, approved, by "you" or "someone else") |
| F2.11 | Catalogue import as a Products tab (Appendix A.5 import screens) | done | Replaces the Data Import module (`/m/data-import` redirects). `/products/import`: upload a CSV (same file opens its existing run), runs; `/products/import/:run`: progress, read and read again, what reading found (ready, in review by reason, wordings to map), make drafts, submit and approve in the background with polling, left-out records, rows by reason with paging; `/products/import/mappings`: propose, approve (not the proposer), retire. Shown to `imports.stage` / `imports.approve` |
| F2.12 | Import: dry-run reconciliation and review export | todo | The backend has no reconciliation report for the catalogue list; opening balances (Inventory, director commits) come with that work |

## Screens built in the previous slice

| Screen (Appendix A) | Route | Phone | Tablet | Desktop |
| --- | --- | --- | --- | --- |
| Sign-in (Keycloak theme), incl. error and forgot password | Keycloak | ✓ | ✓ | ✓ |
| Sign-in redirect / callback | `/sign-in`, `/auth/callback` | ✓ | ✓ | ✓ |
| Choose working branch | `/select-branch` | ✓ | ✓ | ✓ |
| Workspace | `/workspace` | ✓ | ✓ | ✓ |
| Branch switcher | top bar | sheet | dropdown | dropdown |
| User menu and sign-out | top bar | ✓ | ✓ | ✓ |
| Module (not built yet) / no access | `/m/:module` | ✓ | ✓ | ✓ |
| Signed out | `/signed-out` | ✓ | ✓ | ✓ |
| Session expired | `/session-expired` | ✓ | ✓ | ✓ |
| Account not set up / suspended | `/account/not-set-up`, `/account/suspended` | ✓ | ✓ | ✓ |
| Sign-in failed | `/auth/error` | ✓ | ✓ | ✓ |
| Medina can't be reached | any signed-in route | ✓ | ✓ | ✓ |
| Page not found | any unknown route | ✓ | ✓ | ✓ |

## Screens built in this slice

| Screen (Appendix A.5) | Route | Phone | Tablet | Desktop |
| --- | --- | --- | --- | --- |
| Product browser and search | `/products` | ✓ | ✓ | ✓ |
| Product detail | `/products/p/:productId` | ✓ | ✓ | ✓ |
| Catalogue management | `/products/catalogue` | ✓ | ✓ | ✓ |
| Draft forms (nine record types), new and edit | `/products/catalogue/:collection/new`, `…/:id/edit` | ✓ | ✓ | ✓ |
| Catalogue record: review, flags, packaging, history | `/products/catalogue/:collection/:id` | ✓ | ✓ | ✓ |
| Catalogue review queue | `/products/review` | ✓ | ✓ | ✓ |
| Import: upload and runs | `/products/import` | ✓ | ✓ | ✓ |
| Import: run detail and row review | `/products/import/:runId` | ✓ | ✓ | ✓ |
| Import: dosage-form mappings | `/products/import/mappings` | ✓ | ✓ | ✓ |
| Purchase orders (list, form, order page) | `/procurement`, `/procurement/orders/new`, `…/:orderId`, `…/:orderId/edit` | ✓ | ✓ | ✓ |
| Suppliers (list, supplier page) | `/procurement/suppliers`, `…/:supplierId` | ✓ | ✓ | ✓ |
| Goods receipts and receiving stepper | `/procurement/receipts`, `…/new?order=`, `…/:receiptId`, `…/:receiptId/edit` | ✓ | ✓ | ✓ |
| Quarantine release queue | `/procurement/quarantine` | ✓ | ✓ | ✓ |

## Next

1. F0.1 ADR, and F0.2/F0.3 decisions with the team.
2. ~~Procurement screens for the 5 Dec demo~~ built 2026-12-01 (F6.4–F6.7, branch `BraisonFrontend`). Walked through on the local stack with the demo data on 2026-12-01 (draft → approve → send → receive on a phone → hold and release). Still to do: the Playwright browsers on Braison's machine to run `e2e/procurement.spec.ts`.
3. F1.6 user administration and F1.7 audit log (APIs ready).
4. F0.8 remaining components (table → card list, toast, stepper) as those screens need them.

## Known limitations

- The main bundle is 560 kB (174 kB gzip), above Vite's 500 kB warning. Product screens now load per route (lazy chunks); the rest is React, the router, TanStack Query and the OIDC client. Next: a vendor chunk.
- "Remember me" from the design is hidden: the realm has it off. Turning it on lengthens sessions, so it's a security decision (plan §8).
- Tile icons are single-colour line icons. The design's 3D icons with red details need an icon set (F0.7).
- The working branch is chosen per session through the API. Nothing is cached offline (ADR 0006 is later).
- ~~Backend spec slips~~ fixed in the backend on 2026-11-27: repeated operation IDs and list filters declared as path parameters gave the browser wrong types. `scripts/gen-api.mjs` now refuses a spec with either, and the backend's openapi tests do too.
- ~~Reference pickers load the whole collection~~ fixed 2026-11-27: pickers search as you type (`RecordPicker`, WAI-ARIA combobox) with the new server-side `?q=` on catalogue lists, fetching 20 matches at a time.
- ~~Product pages load the whole SKU list~~ fixed 2026-11-27: `GET /catalogue/skus?parent_id=<product>` (indexed on `skus (organization_id, product_id)`).
- Unit codes are suggestions from the seeded list: the API has no unit-list endpoint yet.
- Procurement: the quarantine queue lists receipts, which needs `procurement.po.read`; the `quality_officer` role has release but not that read, so it sees the screen's error until the role gets it or the queue gets its own read. Receiving verifiers and clerks have it.
- Procurement: a supplier's items load 200 at a time with no paging on the supplier page and order form (demo suppliers have about 100).
- Procurement: Approve is disabled for the order's drafter, last editor and submitter; the API also refuses anyone else who edited it earlier.
- Users show as "you" or "someone else": catalogue editors can't read the user list (`identity.user.read`), and audit events carry no actor name.

### F6. Procurement (prototype screens for the 5 Dec demo)

Built on branch `BraisonFrontend` against increment 7 (steps 7.1–7.7). One Procurement module with tabs; Planning and Requests show as "Soon" (they wait on increment 8).

| ID | Task | Status | Notes |
| --- | --- | --- | --- |
| F6.1 | Purchase planning | todo | Shown as a disabled "Soon" tab |
| F6.2 | Purchase request | todo | Shown as a disabled "Soon" tab |
| F6.3 | Request approval | todo | Comes with F6.2 |
| F6.4 | Purchase order: supplier, items, terms; record sent manually | done (PDF and sending later) | `/procurement`: list with status chips and type-to-search, `?supplier=` filter. `/procurement/orders/new` and `…/:id/edit`: supplier (blocked and inactive left out), deliver-to branch, expected date, notes, items chosen from the supplier's items with quantity and unit price; field errors per line. Order page: submit, approve or return with a reason (the maker's Approve is disabled with the reason), record as sent (method and reference), cancel and close with a reason, lines with received and still to come, receipts against it. "Send by email or WhatsApp" and "Download PDF" are labelled "Soon" (plan §4.3) |
| F6.4a | Suppliers: list, new, edit, block, items | done | `/procurement/suppliers`: search, Can order / Blocked / Inactive. New supplier dialog (code, name, payment terms, contacts, dummy flag); supplier page: contacts, terms, block with a reason and unblock, make inactive, items bought (find a stock item, choose a buyable unit, their code, preferred) |
| F6.5 | Phone receiving | done (no photos or scan) | `/procurement/receipts`: expected deliveries at the working branch and receipts list. `/procurement/receipts/new?order=`: stepper Items → Review → Post, built for a phone (action bar pinned at the bottom): delivery note, date, put-away location, per item one or more batches (received, free/bonus, lot, expiry by month or day). Over-receipt is caught before sending. Review saves the draft; Post puts it into quarantine. Drafts reopen at `…/:id/edit`. "Add photos" labelled "Soon"; inspection checklist and PO scan later |
| F6.6 | Quality release | done (supervisor GRN review later) | `/procurement/quarantine`: posted receipts with stock waiting at the working branch; per batch Release all, Release part, Hold as damaged or expired with a reason. Whoever posted the receipt sees why they can't decide |
| F6.7 | Posted goods receipt | done (summary only) | `/procurement/receipts/:id`: delivery, lines with released / held / waiting, quality decisions with who and why, links to the order. Traceability PR → PO → GRN, attachments and event history later |
| F6.8 | File upload component | todo | Needs the storage ADR |

Tiles: Procurement opens `/procurement`, Suppliers `/procurement/suppliers`, Warehouse `/procurement/receipts`, Quality `/procurement/quarantine` (`/m/procurement`, `/m/suppliers`, `/m/quality` redirect).

## Work log

| Date | Who | What |
| --- | --- | --- |
| 2026-11-21 | Claude Code | F0.4–F0.6, F0.11, F1.1–F1.5, F1.10, F1.11: scaffold, auth, Keycloak theme, shell, workspace, tests, CI |
| 2026-11-21 | Claude Code | F1.12: five new modules and the later-phase group; 27 unit tests, 32 e2e runs green. `E2E_BASE_URL` lets e2e use an already-running mock server |
| 2026-11-27 | Claude Code | Merged main (increments 2b–2d, 3, 7); regenerated API types; module grid in fixed columns |
| 2026-11-27 | Claude Code | F2 Products and catalogue: browser and search with branch stock, product detail, catalogue lists, draft forms for nine record types, review actions and queue, duplicate flags, packaging, history. API type generation repairs duplicate operation IDs and misdeclared query parameters. Mock catalogue for tests; 54 unit/integration tests, 41 e2e runs; headed walkthrough against the local stack, 20 steps green |
| 2026-11-27 | Claude Code | Fixed the two OpenAPI slips in the backend annotations (unique operation IDs, query parameters) with tests on both sides; `gen-api.mjs` guards instead of repairing |
| 2026-11-27 | Claude Code | Record pickers search as you type: backend `?q=` on catalogue lists (word-start match in search form, SKUs also by stock code); `RecordPicker` combobox replaces the dropdowns; 57 unit/integration tests, 41 e2e runs, real-stack walkthrough 20 steps green |
| 2026-11-27 | Claude Code | SKUs list by product (`?parent_id=` on `skus`, backend and frontend); product page and product record no longer load every SKU |
| 2026-11-27 | Claude Code | Admins are also catalogue stewards (product-owner decision): mock admin persona holds both roles; workspace tests updated. Real-stack walkthrough passes with admin@ drafting and admin2@ approving |
| 2026-11-27 | Claude Code | Data Import module folded into Products → Import (F2.11): upload, runs, run detail with background steps, row review by reason, dosage-form mappings with four eyes. Products tab bar scrolls on phones. 62 unit/integration tests, 44 e2e runs; real-stack import walkthrough (admin@ and admin2@) 14 steps green |
| 2026-12-01 | Braison (Claude Code) | F6.4–F6.7 procurement screens (branch `BraisonFrontend`): one Procurement module (purchase orders, goods receipts, suppliers, quarantine; Planning and Requests as "Soon"), order lifecycle with four eyes, phone receiving stepper into quarantine, quality release and hold. Mock suppliers, orders and receipts with two new personas (buyer, verifier); 10 new integration tests, 72 in all; Testing Library waits up to 3 s (whole-app renders were timing out with every file in parallel). New `e2e/procurement.spec.ts` not yet run (Playwright browsers not installed here) |
| 2026-12-01 | Braison (Claude Code) | F6 real-stack walkthrough (buyer@, director@, receiving@, verifier@): PO-00023 drafted, edited, submitted (buyer@), approved (director@), recorded as sent (buyer@); received at phone width (receiving@: 6 boxes + 1 free, one batch, month expiry), posted to quarantine; verifier@ held 1 box as damaged with a reason and released the rest; the order shows part received. Fixed: expiry chosen from Month/Year (and optional Day) lists instead of a month input that could not be typed into and does not exist in Firefox or desktop Safari; the Post step works out base units from the order's pack sizes (the API fills them in only at post, so it said 0); month expiries read "Sept 2028"; searching "PO-00023" finds order 23 (the API matches the bare number); the phone back link moved out of the sticky header so pages no longer scroll under it (Products had the same overlap). 11 procurement tests, 73 in all |
| 2026-12-07 | Claude Code | Catalogue steward role removed (user decision): procurement, warehouse and heads of branch draft catalogue records and stage imports; heads of branch and the super admin approve. Mock personas: steward and steward2 gone, admin is system admin + super admin (organization only), new head of main (`head.main@`), buyer, warehouse and heads of branch gain the catalogue permissions; seeded records are drafted by the buyer and approved by the head of main. The `steward` access flag is now `catalogueEditor`; screen copy says "someone else" instead of "another steward". The products e2e maker–checker test was split in two: as one test it made four cold page loads in one 30 s budget and timed out on a busy machine (reproduced at 24 workers) though every step passed |
