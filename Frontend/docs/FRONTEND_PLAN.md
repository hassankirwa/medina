# Frontend plan and task list

Status: draft for team review (2026-11-21). Built so far: foundation, sign-in (app and Keycloak theme) and the workspace; see [TASKS.md](TASKS.md) for progress.

Sources: the 29 screen designs in [assets/Designs/](../assets/Designs/), the [logo](../assets/Medina-Remedies-Logo.png), [SCOPE.md](../../Backend/SCOPE.md) (increment-to-screen mapping, gaps), the [PRD](../../KB/Medina_Rust_Backend_PRD_Implementation_Plan.md), [access_model.md](../../Backend/docs/access_model.md) and the generated [OpenAPI spec](../../Backend/docs/api/openapi.json).

## 1. Goal

A web client for Medina staff that follows the designs' look and flow. It never duplicates a business rule the backend owns. The backend decides stock, prices, approvals and permissions. The frontend shows those decisions clearly, collects input and sends commands safely.

The first milestone is the same as the backend's: an agent signs in, selects a customer, finds the exact medicine and pack, sees permitted stock and an explainable price, and confirms the order. The warehouse then picks and dispatches it.

## 2. What the designs give us

### 2.1 Form factors: every screen is responsive

The designs show two reference sizes. They are **starting points, not limits**: every screen must work on phone, tablet and desktop.

| Reference design | Screens drawn this way | Must also work on |
| --- | --- | --- |
| **Desktop** (about 1586 × 992) | Sign-in, workspace, telesales, sales orders, order review, procurement, posted receipt | Tablet and phone (a sales rep in the field, a manager approving on the move) |
| **Phone, portrait** (about 910 wide, bottom tab bar) | Goods receiving, receipt item capture, inspection and photos, receipt review | Tablet and desktop (a supervisor reviewing receipts at a desk) |

One web app, installable as a PWA. Native mobile is out of scope (SCOPE.md). Section 2.5 sets the rules for adapting each layout.

### 2.2 Visual language (to turn into design tokens)

The values below were sampled from the PNGs. **The brand owner must confirm them** before they become tokens.

- **Logo:** "MR" mark (blue chevrons, red R) with "MEDINA / REMEDIES LIMITED" in blue. Header uses the compact stacked version; sign-in and phone header use the full version.
- **Colour:**
  - primary blue (about `#0B4FD1`, gradient to about `#0A3FA8` on primary buttons)
  - logo blue (about `#2E4FA3`)
  - accent red (about `#E53935`), used sparingly: the R, the background wave line, the remove ✕, "End call" and "Reject"
  - navy text (about `#0F1B3D`)
  - status colours: green (confirmed, pass, stock in), amber (awaiting, warning, review signal), red (missed, overdue, quarantine), light blue (draft, info)
- **Surface:** pale blue gradient background with soft blue/red waves; frosted-glass cards (white at partial opacity, large radius about 16–24 px, soft shadow); pill-shaped status chips.
- **Type:** a geometric sans in heavy weights for titles ("My call desk", "Review & confirm order"), regular for body. Pick one licensed web font (candidates: Plus Jakarta Sans, Inter) and confirm.
- **Icons:** line icons for navigation; 3D-ish blue tiles with red details for the workspace modules.
- **Money and units:** always `KES 4,340.00` with two decimals; quantities always carry their unit ("10 boxes", "100 tablets / box").
- **Footer:** "Current branch: …" on the left; "Sample data · Screen design" labels are design-only and must not ship.

### 2.3 App shell and navigation (common to every desktop screen)

1. **Top bar (frosted card):** logo · breadcrumb (`Workspace / Telesales / Active call`) · **branch switcher** (`Nairobi HQ ▾`) · user chip (initials, name, role ▾).
2. **Module sub-nav:** `All modules` (grid icon) | module tabs, active tab as a filled blue pill.
3. **Optional context bars, stacked under the nav:** active-call bar (green), customer bar (name, location, terms, available credit).
4. **Page header:** eyebrow (`TELESALES`), title, subtitle, primary actions on the right.
5. **Body:** usually a two-column layout. Work area on the left (about 62%), summary/actions panel on the right (about 38%).
6. **Footer:** current branch, secure workspace.

The **workspace screen** is the home: a module grid with search (`Ctrl K`). The design shows 16 modules: Telesales, Sales Orders, Customers, Products, Pricing & Margins, Inventory, Warehouse, Procurement, Suppliers, Branch Transfers, Dispatch & Delivery, Accounts & Finance, Payments, Reports, User Administration, System Settings.

As built, the grid also has four modules the design lacks: **My Tasks** (one inbox for every approval), **Quality**, **Planning** and **Audit Trail**. Catalogue import was a fifth, **Data Import**, until 2026-11-27: it imports only the catalogue, its users are the catalogue editors, and this plan already listed its screens under Products, so it became the **Import** tab of Products. Opening balances (the director's `imports.commit`) will be built in Inventory. Each one gives a role that the access model defines a home of its own. Accounts & Finance and Payments are out of the current scope, so they appear only to finance readers, as muted "later phase" tiles. Only modules the user's permissions allow appear (section 6).

### 2.4 Shared building blocks seen across screens

The same pieces repeat, so build them once:

- **Order workspace** (6 screens): "Find medicines" search with Form / Strength / Location filters and "Available only"; result rows with Exact brand / Alternative tags; product detail strip; **stock availability table** (on hand, reserved, available per location); customer estimate bar; **current order panel** with quantity steppers, per-line discount, totals, source warehouse, delivery route, Review order / Save draft.
- **Source header** variants: phone incoming, phone callback, WhatsApp, email, sales rep, walk-in. Each shows reference, attachment, received by, entered by and salesperson.
- **Review & confirm** panel: confirmation checks list, "I have verified…" checkbox, primary confirm action.
- **Status stepper:** order lifecycle (Confirmed → Allocated → Picking → Dispatched → Branch received) and wizard steps (Customer & source → Items → Review; Items → Evidence → Review).
- **Event history** timeline, **Source & provenance** card, **Approval history**.
- **Maker–checker decision** card: required comment, Request changes / Reject / Approve, and the note "Approver must differ from requester".
- Data table with filters, status chips and pagination; attachment chip and file list; KPI tiles (received / accepted / quarantine).

### 2.5 Responsive rules

Breakpoints (Tailwind defaults): **phone** < 640 px, **tablet** 640–1023 px, **desktop** ≥ 1024 px, **wide** ≥ 1440 px (the designs' size).

| Element | Desktop | Tablet | Phone |
| --- | --- | --- | --- |
| Top bar | Logo, breadcrumb, branch switcher, user chip | Same; breadcrumb shortens to the last two levels | Compact logo, page title with back arrow, branch chip, avatar. The phone receiving header is the model |
| Module sub-nav | Pill tabs under the top bar | Pill tabs, scroll sideways | **Bottom tab bar** (up to 4 tabs + "More"), as in the receiving design |
| Two-column body (work + summary) | Side by side, about 62 / 38 | Side by side if it fits, otherwise stacked | Stacked. The summary panel (current order, totals, approval card) becomes a **sticky bottom bar** ("2 lines · KES 4,340.00 · Review") that opens a bottom sheet |
| Data tables | Full table | Fewer columns; hidden ones go in a row expander | **Card list** (the "My receipts" cards are the model); filters move into a filter sheet |
| Context bars (call, customer) | Full bar | Full bar, wraps | One compact chip row; tap for details |
| Dialogs and wizards | Centred dialog | Centred dialog | Full-screen sheet; stepper shows "Step 2 of 3" |
| Workspace module grid | 4 columns | 3 columns | 2 columns |
| Forms | Multi-column | Two columns | One column, labels above fields |

General rules:
- Touch targets at least 44 × 44 px; quantity steppers stay large on phone.
- Nothing scrolls sideways at page level; only a table may scroll inside its own frame.
- Phone screens offer camera and barcode scanning wherever a code is typed (PO, product, batch, location).
- Each screen in Appendix A lists a **primary device**. Design and test that size first, then check the other two before the screen is done.
- Playwright runs every key flow at all three sizes (390 × 844, 820 × 1180, 1440 × 900).

## 3. The flows the designs describe

```
Sign-in → Workspace (module grid)
│
├─ Telesales: Call desk (callbacks, draft orders, recent calls)
│    ├─ Incoming call popup → Answer & open order ─┐
│    └─ Call back ────────────────────────────────┤
├─ Sales orders list → New order wizard           │
│    (customer & channel: phone / WhatsApp /      │
│     email / walk-in / sales rep)                │
│                                                 ▼
│                        Order workspace (find medicines, stock, lines, discount)
│                                                 ▼
│                        Review & confirm (checks, delivery route, notes)
│                                                 ▼
│                        Order confirmed: stock reserved, awaiting allocation
│                                                 ▼
│                        Warehouse: allocate → pick → dispatch → branch received
│
└─ Procurement: Purchase planning (consolidated branch demand)
     → New purchase request (justification, supplier quotes)
     → Manager approval (approve / reject / request changes)
     → Purchase order (send by email/WhatsApp manually, record acknowledgement)
     → Goods receiving on phone: scan PO → item capture (batch, expiry, quarantine)
         → inspection photos and checklist → review receipt → submit
     → Supervisor review (no design) → Posted goods receipt with stock impact
     → Plan branch replenishment
```

## 4. Design review: conflicts and gaps to settle

Settle these before building the affected screens. Each needs an owner and a decision.

### 4.1 Duplicate or superseded files

| Files | Finding | Proposal |
| --- | --- | --- |
| `Medina order review and confirmation` and `(1)`, `(2)`, `(3)` | All four are identical | Keep one, delete the copies |
| `Confirmed Order Warehouse Handoff` vs `Corrected order confirmation with allocation pending` | The handoff design's stepper says "Allocated" while its status says "Awaiting allocation"; the corrected one is consistent | Use the corrected one as canonical |
| `Medina Purchase Request Approval Review` vs `Updated procurement approval screen` | The first carries a stray "Connected · Grace Wanjiku" call bar | Use the updated one as canonical |
| `Incoming Call Medicine Sales Order` vs `Active call medicine order entry` | Same screen; the second adds the discount panel and reason | Use "Active call" as canonical for order entry |

### 4.2 Inconsistencies between screens

- **Telesales sub-nav** differs: `My desk · Customers · Call history · My orders` vs `My call desk · Sales orders · Customers`. **Proposal:** one telesales nav: `My desk · Customers · Call history · Sales orders`.
- **Order number** appears as `SO-00876`, `TS-00482`, `SO-10438` and `SO-00483` for the same order. **Proposal:** one sequence, `SO-`, issued by the backend. The channel is a separate field, not a prefix.
- **Role label** for the same user varies: "Sales Agent", "Telesales Agent", "Administrator". Labels must come from the user's actual roles (`GET /me`).
- **Dates** in the samples mix 2025 and 2026. Use one date format (`15 Nov 2026, 09:12`, EAT) everywhere.
- **Receipt review** renders "Panadol500mg / pack100tablets/box" without spaces. That's a design typo; labels come from the catalogue.

### 4.3 Designs that conflict with agreed scope or rules

| Design element | Conflict | Proposal |
| --- | --- | --- |
| "Africa's Talking connected", incoming-call popup, Mute / Hold / End call | Telephony integration is out of scope (SCOPE.md). Calls are recorded manually (increment 5) | Build the call bar as a **manual call record**: start, outcome and notes, no live call control. Keep the visuals so telephony can be added later |
| Purchase order "Send by Email / WhatsApp", "Review & send" | Supplier messaging automation is out of scope | "Download PDF" plus "Record as sent" and "Record acknowledgement"; no sending from the app |
| Posted receipt shows "+78 → Available stock" straight after posting | PRD increment 7 requires quality release; quarantine and available are separate buckets | Show received stock as **pending release** until `inventory.quality.release` releases it; confirm the receiving policy with the business |
| Receipt review: "Supervisor review is required before stock posting" | No supervisor review screen exists | Design the supervisor's GRN review (desktop) |
| Workspace tiles: Payments, Accounts & Finance | Out of scope (no ledger or payments) | Hide them until those phases are scoped |
| Discount "Within your 5% limit" | Discount limits are governed settings (ADR 0007, BD-04), not fixed in the UI | Show the limit the backend returns |
| "Customer estimate", "Rechecked on confirmation", "Illustrative tax and delivery values" | Correct: the UI shows estimates; the backend decides at confirm | Keep this wording; surface a recheck failure as a clear, recoverable state |

### 4.4 Screens with no design yet

The 29 designs cover telesales, sales orders and procurement/receiving. The workspace shows 16 modules, and most have no screens. **[Appendix A](#appendix-a-screen-inventory)** lists every screen the app needs: 143 in all. 21 have a design file, and 11 are built (marked 🟢; most of the new auth screens were designed in code in the sign-in frame). Each entry gives its users, the backend increment it depends on, its design status and its primary device.

The ones to design first, in order of need:

1. **Cross-cutting:** My tasks (approvals waiting for me), global search, error, empty and offline states (A.1).
2. **User administration** (increment 1 is built) (A.15).
3. **Products / catalogue management** (2a merged, 2b ready) (A.5).
4. **Customers** (increment 4) (A.4), then **Pricing** (A.6).
5. **Warehouse: allocation, picking, packing check and dispatch** (increment 6) (A.8, A.11). The order stepper points here, but no screen exists.
6. **Supervisor GRN review and quality release** (increment 7) (A.7, A.9).

**Sign-in** becomes a **Keycloak login theme** (SCOPE gap 4), not an app page. The design's "Remember me", "Forgot password" and "Back" map to Keycloak features.

## 5. Recommended stack

Record the choice in a frontend ADR (task F0.1). The recommendation:

| Concern | Choice | Why |
| --- | --- | --- |
| Framework | React 19 + TypeScript 5.9 (strict) + Vite 8 | Keycloak's `medina-web` client already redirects to `localhost:5173` (Vite's default); widest hiring pool |
| Routing | TanStack Router | Typed routes and search params (filters live in the URL) |
| Server state | TanStack Query | Caching, retry and refetch fit "updated just now" stock panels |
| API client | Types generated from `Backend/docs/api/openapi.json` (`openapi-typescript` + `openapi-fetch`) | The spec is already drift-checked in CI; the frontend fails to build when the contract changes |
| Auth | OIDC Authorization Code + PKCE against Keycloak (`oidc-client-ts`) | ADR 0004: the API is a resource server and stores no passwords |
| UI | Tailwind CSS with design tokens + Radix primitives (shadcn/ui style, owned in repo) | Accessible primitives; the frosted-glass look is a token and theme layer |
| Forms | React Hook Form + Zod | Field-level errors map to the backend's `VALIDATION_FAILED` field paths |
| Money and quantities | Decimal strings end to end (`decimal.js` only for display arithmetic) | The backend sends exact amounts as strings and refuses floats |
| Mocks | MSW (Mock Service Worker) | Build sales and procurement screens before their APIs exist |
| Tests | Vitest + Testing Library; Playwright for end-to-end; axe for accessibility | Mirrors the backend's test-first standard |
| Phone screens | PWA (installable, camera via `<input capture>`, barcode via `BarcodeDetector` with a fallback library) | Native is out of scope |

Layout: `Frontend/` is the app (`Frontend/src`, `Frontend/assets` stays; see [Frontend/README.md](../README.md)). CI (`.github/workflows/frontend.yml`) runs API type drift, typecheck, lint, format, unit tests, build, and Playwright at three widths.

**As built (2026-11-21):**
- Everything above is in use. TypeScript stays on 5.9 because openapi-typescript and typescript-eslint don't support 6+ yet.
- **Mock mode** (`npm run dev:mock`) runs the app with synthetic personas and a mocked API, for UI work without the backend. It is a build-time switch, so production bundles contain no mock code.
- In development Vite proxies `/api` to the Rust API, so the API needs no CORS setup. Production serves both from one host.
- The sign-in form is a **Keycloak login theme** (`Backend/deploy/keycloak/themes/medina`) built from the sign-in design. It styles every Keycloak page (sign-in, errors, forgot and update password), not just the form.

## 6. Rules the frontend must follow

These come from the PRD and the backend contract. Treat them like the backend's AGENTS.md.

1. **Never compute business truth in the browser.** Stock, prices, discounts, credit and approvals come from the API. The UI may preview arithmetic but labels it as an estimate.
2. **Permissions drive the UI, the API enforces them.** Use `GET /me` permissions and branch scope to show or hide modules, tabs and buttons. Treat a 403 as normal and handle it gracefully.
3. **Working branch** is selected through `/me/working-branch`; the branch switcher lists only `/me/branches`.
4. **Every create or command sends an `Idempotency-Key`.** Generate it once per user intent and reuse it on retry, so double clicks and network retries never create two orders.
5. **Edits send `expected_version`.** A `409 VERSION_CONFLICT` shows "This record changed. Reload to see the latest" without losing the user's input.
6. **Maker–checker in the UI:** when the current user made a record, hide Approve or show why it's disabled (`SELF_APPROVAL`).
7. **Exact numbers:** no JavaScript floats for money, strengths or quantities; always show the unit.
8. **Errors** use the envelope `{code, message, request_id, details}`. Show the message, map field errors to fields, and show `request_id` for support.
9. **Connectivity** is visible (the phone screens' "Online" dot). Failed or pending commands are shown and can be retried safely (PRD: online-first). Branch offline over LAN (ADR 0006) is a later concern; don't design against it.
10. **No sample data in production builds.** Fixtures are synthetic and marked as such, like the backend's.
11. **Accessibility:** keyboard-first for telesales (search, add line, quantity, review), visible focus, WCAG AA contrast (check the white-on-light-blue chips).

## 7. Task list

Progress on these tasks is tracked in [TASKS.md](TASKS.md).

Phases follow the backend increments, so each screen lands when its API exists. Screens whose API isn't ready yet are built against MSW mocks and switched to the real API when it lands. Each phase ends with a gate.

### F0. Foundation (start now)

| ID | Task |
| --- | --- |
| F0.1 | Frontend ADR: stack (section 5), folder layout, conventions |
| F0.2 | Clean up designs: remove the duplicate review PNGs, mark canonical files (section 4.1), add a design index to the README |
| F0.3 | Decide the open design questions in section 4.2 and 4.3 with the business; record the answers |
| F0.4 | Scaffold Vite + React + TS, ESLint/Prettier, Vitest, Playwright, CI job (typecheck, lint, test, build) |
| F0.5 | Generate API types from `openapi.json`; add a CI check that fails when generated types drift |
| F0.6 | Design tokens from section 2.2 (colours, radii, shadows, type scale, spacing) in Tailwind; confirm brand colours and font |
| F0.7 | Logo assets: SVG trace of the PNG (full, compact, mark-only), favicon, PWA icons |
| F0.8 | Base components, each responsive (section 2.5): Button (primary, outline, danger), Input, Select, Checkbox, Segmented control, Chip/StatusBadge, Card (glass), Table that becomes a card list on phone, Pagination, Tabs/Pill nav and bottom tab bar, Stepper, Timeline, Dialog that becomes a full-screen sheet, bottom sheet, sticky summary bar, Toast, Empty/Error states |
| F0.9 | Living component catalogue page (Storybook or Ladle) with every component in every state, at phone, tablet and desktop widths |
| F0.10 | Design the missing screens from Appendix A in priority order (section 4.4), at their primary device first and then the other two sizes |

**Gate:** a new developer runs `npm i && npm run dev`, sees the component catalogue at all three widths, and CI is green.

### F1. Shell, sign-in and administration (backend increment 1: built)

| ID | Task |
| --- | --- |
| F1.1 | OIDC sign-in/out with Keycloak (`medina-web` client, PKCE), token refresh, session-expired handling; add CORS to the API, or a dev proxy |
| F1.2 | Keycloak login theme from the "Centered Medina Remedies Sign-In" design |
| F1.3 | Responsive app shell: top bar, breadcrumb, branch switcher (`/me/branches`, `/me/working-branch`), user menu with sign-out (`/me/sign-out`), footer; pill nav on desktop, bottom tab bar on phone |
| F1.9 | My tasks inbox and global search (A.1); empty, error, offline and no-permission states |
| F1.4 | Workspace module grid with `Ctrl K` search, filtered by permissions |
| F1.5 | API layer: fetch wrapper with auth header, error envelope, idempotency keys, `expected_version`, request ID display |
| F1.6 | User administration (design needed): users list, invite, roles and branch access, suspend/reactivate, revoke sessions |
| F1.7 | Audit log viewer (`/audit-events`) |
| F1.8 | Organisation: branches and locations |

**Gate:** a dev user signs in through Keycloak, switches branch, sees only permitted modules, an admin changes another user's access, and every 401/403/404/409 has a designed state.

### F2. Products and catalogue (backend 2a merged, 2b ready; designs needed)

| ID | Task |
| --- | --- |
| F2.1 | Design catalogue screens in the same visual language (list, detail, draft form, review) |
| F2.2 | Catalogue list per collection (ingredients, manufacturers, brands, formulations, products, SKUs) with status filter and cursor pagination |
| F2.3 | Draft forms per record type, including formulation ingredients with exact strengths and device attributes; nested field errors |
| F2.4 | Review actions: submit, approve, reject (comment required), deactivate; self-approval shown as disabled with reason |
| F2.5 | Duplicate flags: list on a record, resolve as duplicate / not duplicate |
| F2.6 | Packaging (2b): units of measure, conversions, barcodes, aliases |
| F2.7 | Product detail view used by "Product details →" in the order workspace |

**Gate:** two different users take a synthetic SKU from draft to approved in the browser; telesales sees it only after approval.

### F3. Order workspace building blocks (backend increments 2c, 3, 4)

| ID | Task |
| --- | --- |
| F3.1 | Medicine search component (by brand, ingredient, code, barcode) with Form / Strength / Location filters, "Available only", Exact brand / Alternative tags (2c search API) |
| F3.2 | Stock availability table (on hand, reserved, available per location; "updated just now" with refresh) (increment 3) |
| F3.3 | Customer bar and customer picker: terms, available credit, overdue status (increment 4) |
| F3.4 | Customer list and detail (design needed) |
| F3.5 | Price display: customer price, estimate bar, discount with reason and limit (increment 4 quote API) |

**Gate:** in the browser, find "Panadol 500 mg", see exact vs alternative, per-location stock and the customer's price.

### F4. Sales orders and telesales (backend increment 5)

| ID | Task |
| --- | --- |
| F4.1 | Sales orders list: search, filters (channel, created by, salesperson, branch, status), pagination |
| F4.2 | New order wizard step 1: customer, contact, channel (phone, WhatsApp, email, walk-in, sales rep) and source details with attachment |
| F4.3 | Order workspace: search plus current order panel (lines, steppers, discount, totals, source warehouse, delivery route), autosaved draft |
| F4.4 | Source header variants for every channel |
| F4.5 | Review & confirm: confirmation checks from the API, delivery and notes, verified checkbox, Confirm & reserve stock; handle recheck failures (stock gone, price changed, credit) |
| F4.6 | Order confirmed view: lifecycle stepper, status summary, source & provenance, event history, download summary |
| F4.7 | Telesales call desk: callbacks (all, missed, scheduled), draft orders to resume, recent calls, availability status |
| F4.8 | Manual call record bar (replaces live telephony): start call, outcome, notes; callback created on save |
| F4.9 | Lost demand capture: "asked for, not available" from the search (SCOPE gap 20) |
| F4.10 | Keyboard flow and performance for telesales (search to added line without the mouse) |

**Gate:** the first milestone in the browser: sign in, select a customer, find the exact pack, see stock and price, confirm; a double click or network retry never creates two orders.

### F5. Warehouse handoff, picking and dispatch (backend increment 6; designs needed)

| ID | Task |
| --- | --- |
| F5.1 | Design and build warehouse queues: allocation, pick tasks, dispatch |
| F5.2 | Pick list (desktop and phone) with batch / FEFO guidance from the API |
| F5.3 | Partial dispatch and order progress shown on the order's stepper |

**Gate:** a confirmed order goes allocated → picked → dispatched in the browser without overselling.

### F6. Procurement and receiving (backend increment 7, post-pilot)

| ID | Task |
| --- | --- |
| F6.1 | Purchase planning: demand table, branch movement, demand review panel, create request from selection |
| F6.2 | Purchase request: items, justification, supplier quote comparison, attachments, submit for approval |
| F6.3 | Request approval (maker–checker card, approval history) |
| F6.4 | Purchase order: supplier, contact, terms, items, PDF; record sent and acknowledgement manually |
| F6.5 | Phone receiving: home (scan PO, my receipts), item capture (counting unit, received, quarantine, batch, expiry, location, issue, photo), inspection checklist and photos, review and submit |
| F6.6 | Supervisor GRN review and quality release (design needed) |
| F6.7 | Posted goods receipt: summary, stock impact, traceability PR → PO → GRN, attachments, event history |
| F6.8 | File upload component (photos, PDFs) once the storage ADR exists (SCOPE gap 2) |

**Gate:** a PO is received in parts on a phone, quarantined boxes can't be sold, and a retried submit posts once.

### Later phases

Import staging review (2d), governed settings (ADR 0007), branch transfers, counts and adjustments (increment 8), replenishment and allocation screens (increments 9–10), and reports. Each needs designs first.

## 8. Open questions for the team

1. Brand: confirm the exact colours and font, and whether an SVG logo exists.
2. Telephony: is a manual call record acceptable for the pilot, given the designs show Africa's Talking?
3. Receiving: does received stock need quality release before it's available, or can the receiver's acceptance release it?
4. Order numbering: one `SO-` sequence for every channel?
5. Who designs the missing screens (section 4.4), and in what tool? Exporting PNGs from a shared design file (Figma or similar) would let us inspect exact spacing and colours instead of sampling images.
6. Which browsers and devices does the warehouse use (Android model, camera, barcode scanner hardware)?
7. Sign-in: should "Remember me" (in the design) be enabled? It keeps people signed in longer, so it's a security decision. The theme supports it; the realm has it off.

## Appendix A. Screen inventory

Brainstormed from the workspace's 16 modules, the PRD increments, the access model's roles and the discovery notes. It's a starting list for review: add, merge or cut screens as the team decides.

**Legend.** Design: ✅ designed (file name) · ✏️ needs design · 🟢 built (see [TASKS.md](TASKS.md)). Device: the primary device to design for first (**D** desktop, **T** tablet, **P** phone); every screen must still work on all three. Backend: the increment or ADR the screen depends on. Users use the access model's roles: Admin, Director, Branch head, Telesales, Sales, Supervisor, Procurement, Finance, Warehouse, Receiver, Verifier, QA, Branch operator, Planner, Auditor. **Catalogue editors** are Procurement, Warehouse and Branch head (`catalogue.draft`, `imports.stage`); Branch head and the super admin approve (`catalogue.approve`, `imports.approve`). The catalogue steward role was removed on 2026-12-07.

### A.1 Cross-cutting

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Sign-in (Keycloak theme) | Sign in, forgot password, locked-out message | All | Inc 1 | ✅ Centered Sign-In · 🟢 | D |
| Account not set up | Shown for `403 ACCOUNT_NOT_PROVISIONED`: "Ask your administrator to invite you" | All | Inc 1 | 🟢 (designed in code, same frame as sign-in) | P |
| Account suspended | Shown for `403 ACCOUNT_DISABLED` | All | Inc 1 | 🟢 | P |
| Signed out | After sign-out; sign in again | All | Inc 1 | 🟢 | P |
| Session expired | Token expired, revoked or signed out elsewhere; returns to the same page after sign-in | All | Inc 1 | 🟢 | P |
| Sign-in failed | The redirect from Keycloak didn't complete; try again | All | Inc 1 | 🟢 | P |
| Choose working branch | After sign-in, when the user has several branches and none chosen | Multi-branch users | Inc 1 | 🟢 | P |
| Workspace (module grid) | Home; modules filtered by permission | All | Inc 1 | ✅ Borderless Workspace Dashboard · 🟢 | D |
| Module placeholder | A module not built yet: what it does and which increment it waits for; "no access" when the user's roles don't open it | All | Inc 1 | 🟢 | D |
| Branch switcher | Choose working branch from `/me/branches` | All | Inc 1 | ✅ (dropdown in designs) · 🟢 dropdown on desktop, bottom sheet on phone | D |
| **My tasks** | One inbox of everything waiting for me: catalogue reviews, discount exceptions, PR approvals, GRN reviews, quality releases, count approvals, settings changes. Maker–checker depends on this | Every approver | Inc 1+ | ✏️ | D |
| Global search (`Ctrl K`) | Jump to an order, customer, product, PO or GRN by number or name | All | Inc 2c+ | ✏️ | D |
| Notifications | Order confirmed, callback due, approval decided, stock arrived | All | Later | ✏️ | P |
| My profile | Name, roles, branches, active sessions, sign out everywhere | All | Inc 1 | ✏️ | D |
| Management overview | Today's orders, value by channel, stockouts, expiring stock, pending approvals, sync health | Director, Branch head | Inc 5+ | ✏️ | D |
| System states | No permission, not found, session expired, offline, version conflict, retry pending, maintenance | All | Inc 1 | 🟢 no permission, not found, session expired, API unreachable · ✏️ version conflict, retry pending, maintenance | P |

### A.2 Telesales

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| My call desk | Callbacks, draft orders, recent calls | Telesales | Inc 5 | ✅ Telesales Call Desk | D |
| Incoming call popup | Match caller to customer, open order | Telesales | Inc 5 | ✅ Incoming call for Coast Care (manual record, see 4.3) | D |
| Active call order entry | Order workspace during a call | Telesales | Inc 5 | ✅ Active call medicine order entry | D |
| Callback order | Order workspace on an outgoing callback | Telesales | Inc 5 | ✅ Connected callback order workspace | D |
| Call outcome dialog | Record outcome, notes, next callback; completes the callback | Telesales | Inc 5 | ✏️ | D |
| Schedule callback | Customer, time, reason, assignee | Telesales, Supervisor | Inc 5 | ✏️ (button only) | D |
| Call history | All calls with filters by agent, customer, outcome, date | Telesales, Supervisor | Inc 5 | ✏️ | D |
| Call record detail | One call: customer, duration, outcome, linked order | Telesales, Supervisor | Inc 5 | ✏️ | D |
| Unknown caller | Number not matched: search customer or start a new customer | Telesales | Inc 4–5 | ✏️ | D |
| Team desk | Supervisor view: callbacks per agent, overdue, reassign | Supervisor | Inc 5 | ✏️ | D |
| Lost demand log | "Asked for, not available" entries (SCOPE gap 20) | Telesales, Planner | Inc 5 | ✏️ | D |

### A.3 Sales orders

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Sales orders list | Search and filter by channel, creator, salesperson, branch, status | Sales, Telesales, Supervisor | Inc 5 | ✅ Medina sales orders workspace | D |
| Create order wizard: customer & source | Customer, contact, channel, source details | Sales, Telesales | Inc 5 | ✅ Sales order setup with WhatsApp source | D |
| Order workspace: WhatsApp / email / sales rep / walk-in | Same workspace, different source header | Sales | Inc 5 | ✅ (WhatsApp, Email, Sales rep); ✏️ walk-in | D |
| Review & confirm | Checks, delivery, notes, confirm & reserve | Sales, Telesales | Inc 5 | ✅ Order review and confirmation; WhatsApp variant | D |
| Confirmation failed | Recheck found a problem: stock gone, price changed, credit exceeded. Shows each line's problem and how to fix it | Sales, Telesales | Inc 5 | ✏️ | D |
| Order confirmed | Status summary, provenance, event history | Sales, Telesales | Inc 5 | ✅ Corrected order confirmation with allocation pending | D |
| Order detail (any status) | One page for draft → delivered, with the lifecycle stepper and actions allowed in that status | All sales roles | Inc 5–6 | ✏️ | D |
| Cancel order / cancel remainder | Reason, which lines, release reservations | Sales, Supervisor | Inc 5 | ✏️ | D |
| Backorders | Lines waiting for stock, expected arrival, notify customer | Sales, Telesales | Inc 5 | ✏️ | D |
| Exception approval queue | Discounts over limit, credit overrides, needing `sales.order.approve_exception` | Supervisor, Branch head | Inc 5 | ✏️ | D |
| Expiring reservations | Reservations about to lapse; extend or release | Sales, Supervisor | Inc 5 | ✏️ | D |
| Order summary (print/PDF) | Customer-facing summary | Sales | Inc 5 | ✏️ (button only) | D |
| Branch counter sale | Quick walk-in sale at a branch counter | Branch operator | Inc 5 | ✏️ (needs a business decision: is this in scope?) | T |

### A.4 Customers

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Customer list | Search by name, phone, town; filter by branch, status, credit state | Sales, Telesales | Inc 4 | ✏️ | D |
| Customer detail: overview | Terms, credit, overdue, preferred branch, delivery route | Sales, Telesales | Inc 4 | ✏️ | D |
| Customer detail: contacts | Several contacts, primary per purpose | Sales | Inc 4 | ✏️ | D |
| Customer detail: addresses and delivery | Delivery addresses, route through a branch (SCOPE gap 9) | Sales | Inc 4 | ✏️ | D |
| Customer detail: orders, calls, callbacks | History on one page | Sales, Telesales | Inc 5 | ✏️ | D |
| Customer detail: price agreement | Which price rules apply and why | Sales, Finance | Inc 4 | ✏️ | D |
| New / edit customer | Create and edit with duplicate warning | Sales (`customers.manage`) | Inc 4 | ✏️ | D |

### A.5 Products (catalogue)

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Product browser | Approved products for everyone: search, filters, stock and price at a glance | All with `catalogue.read` | Inc 2a–2c | ✏️ | D |
| Product detail | Identity, strength, packs, barcodes, aliases, stock by location, alternatives | All | Inc 2–3 | ✏️ (linked as "Product details →") | D |
| Barcode lookup | Scan a barcode to open the product | Warehouse, Receiver, Branch operator | Inc 2b | ✏️ | P |
| Catalogue management | Lists per record type (ingredients, manufacturers, brands, formulations, products, SKUs) with status filter | Catalogue editors | Inc 2a | ✏️ | D |
| Draft forms | One form per record type; formulation ingredients with exact strengths; device attributes | Catalogue editors | Inc 2a | ✏️ | D |
| Catalogue review queue | Records in review; approve, reject with comment | Branch head (not the maker) | Inc 2a | ✏️ | D |
| Duplicate flags | Compare flagged record with candidate side by side; answer duplicate / not duplicate | Branch head | Inc 2a | ✏️ | D |
| Packaging | Units, conversions, barcodes, aliases on a SKU | Catalogue editors | Inc 2b | ✏️ | D |
| Record history | Review and audit trail of one record | Catalogue editors, Auditor | Inc 2a | ✏️ | D |
| Import: upload | Upload the legacy workbook; shows the existing run if the same file was uploaded before | Catalogue editors | Inc 2d | 🟢 Products → Import | D |
| Import: run detail | Status, row counts by class, progress | Catalogue editors | Inc 2d | 🟢 Products → Import | D |
| Import: review queue | Uncertain rows by reason (unit, strength, duplicate, manufacturer) | Catalogue editors | Inc 2d | 🟢 Products → Import | D |
| Import: mapping | Map a legacy code to an approved SKU or create a draft; approve the source unit | Catalogue editors | Inc 2d | ✏️ (not in the backend yet; the dosage-form mappings 2d needs are 🟢 Products → Import → Dosage-form mappings) | D |
| Import: dry-run reconciliation | Counts and differences before approval; review export | Branch head (`imports.approve`) | Inc 2d | ✏️ | D |

### A.6 Pricing & margins

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Price lists and rules | Versioned rules by customer group, product, branch | Finance (`pricing.manage`) | Inc 4 | ✏️ | D |
| Price rule editor | Draft a new version, effective dates, submit for approval | Finance | Inc 4, ADR 0007 | ✏️ | D |
| Customer price agreements | Agreements per customer | Finance, Sales | Inc 4 | ✏️ | D |
| Quote explainer | Why a price is what it is: rule, version, discount | Sales, Finance | Inc 4 | ✏️ | D |
| Price override log | Who overrode what, why, approved by | Finance, Auditor | Inc 4 | ✏️ | D |
| Margin view | Margin by product and channel (branch supply margins, BD-04) | Finance, Director | Inc 4+ | ✏️ | D |

### A.7 Inventory

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Stock overview | Per SKU and location: available, reserved, quarantine, damaged, expired | Warehouse, Sales, Planner | Inc 3 | ✏️ | D |
| SKU stock detail | Batches with expiry, buckets per location, reservations | Warehouse | Inc 3 | ✏️ | D |
| Stock movements | Ledger history with filters; links to source document | Warehouse, Auditor | Inc 3 | ✏️ | D |
| Batch detail | One batch: receipt, movements, expiry, status | Warehouse, QA | Inc 3 | ✏️ | D |
| Expiry watch | Near-expiry and expired stock by location | Warehouse, Planner, QA | Inc 3 | ✏️ | D |
| Quarantine and quality release | Quarantined stock; release, damage or return to supplier, with reason | QA (`inventory.quality.release`) | Inc 7 | ✏️ | T |
| Adjustment request / approval | Propose adjustment with reason; a second person approves | Warehouse, Branch head | Inc 8 | ✏️ | D |
| Write-off | Expired or damaged stock out, with evidence | Warehouse, Branch head | Inc 8 | ✏️ | D |
| Stock count: plan | Count sheet, locations, counters, cutoff | Warehouse, Branch head | Inc 8 | ✏️ | D |
| Stock count: entry | Count by location on the floor, scan products, blind count | Counters | Inc 8 | ✏️ | P |
| Stock count: variances | Variance list, recount, cause codes, approval | Branch head, Supervisor | Inc 8 | ✏️ | D |
| Opening balances | Commit approved import balances (`imports.commit`) | Director | Inc 3 | ✏️ | D |

### A.8 Warehouse

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Warehouse board | Queues: to allocate, to pick, to check, to dispatch, to receive | Warehouse | Inc 6 | ✏️ | T |
| Allocation queue | Allocate confirmed orders; reallocate when short | Warehouse | Inc 6 | ✏️ | D |
| Pick list | Tasks by location, batch suggestion (FEFO) | Warehouse | Inc 6 | ✏️ | P |
| Pick execution | Scan location, batch and quantity; report short pick | Warehouse | Inc 6 | ✏️ | P |
| Packing check | Second person checks the picked order before dispatch | Verifier | Inc 6 | ✏️ | T |
| Locations and bins | Warehouse locations, putaway areas | Warehouse, Admin | Inc 1, 3 | ✏️ | D |
| Putaway | Move received stock to a location | Warehouse | Inc 7 | ✏️ | P |
| Goods receiving home | Scan PO, my receipts | Receiver | Inc 7 | ✅ Medina Goods Receiving Screen | P |
| Receipt item capture | Count, quarantine, batch, expiry, location, issue, photo | Receiver | Inc 7 | ✅ Warehouse Receipt Item Capture | P |
| Inspection and photos | Photo evidence and checklist | Receiver | Inc 7 | ✅ Receiving inspection photo checklist | P |
| Receipt review | Review and submit | Receiver | Inc 7 | ✅ Warehouse Receipt Review — Ready to Submit | P |

### A.9 Procurement

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Purchase planning | Consolidated demand, suggested buy | Procurement | Inc 7, 9–10 | ✅ Procurement desk and buying plan | D |
| Purchase requests list | All requests by status | Procurement, Director | Inc 7 | ✏️ ("Active purchase requests" button only) | D |
| New purchase request | Items, justification, quotes | Procurement | Inc 7 | ✅ New purchase request | D |
| Request approval | Approve, reject, request changes | Director | Inc 7 | ✅ Updated procurement approval screen | D |
| Supplier quotations | Record several quotes per requirement; compare (SCOPE gap 6) | Procurement | Inc 7 | ✏️ (comparison shown inside the request) | D |
| Purchase orders list | POs by status: approved, sent, acknowledged, partly received, closed | Procurement | Inc 7 | ✏️ | D |
| Purchase order | Supplier, items, terms; record sent and acknowledgement | Procurement | Inc 7 | ✅ Purchase order and supplier communication | D |
| Goods receipts list | GRNs by status | Procurement, Warehouse | Inc 7 | ✏️ | D |
| Supervisor GRN review | Check the receiver's count and evidence; approve posting | Supervisor | Inc 7 | ✏️ | D |
| Posted goods receipt | Stock impact, traceability | Procurement, Warehouse | Inc 7 | ✅ Posted goods receipt with stock impact | D |
| Receiving discrepancy | PO vs received vs invoice differences; record decision (SCOPE gap 7) | Procurement, Finance | Inc 7 | ✏️ | D |
| Supplier invoice capture | Enter invoice reference and amounts against the GRN; not a ledger | Finance | Inc 7 | ✏️ | D |
| Supplier return | Return quarantined or wrong goods | Procurement, QA | Inc 8 | ✏️ | D |

### A.10 Suppliers

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Supplier list | Search, status | Procurement | Inc 7 | ✏️ | D |
| Supplier detail | Contacts by purpose (sales, accounts, dispatch), terms, lead times | Procurement | Inc 7 | ✏️ | D |
| Supplier products | Supplier-SKU and pack mappings, last prices | Procurement | Inc 7 | ✏️ | D |
| Supplier performance | Lead time kept, short deliveries, rejected goods | Procurement, Director | Inc 7+ | ✏️ | D |
| New / edit supplier | Create and edit | Procurement | Inc 7 | ✏️ | D |

### A.11 Branch transfers

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Transfers list | Requested, approved, in transit, received, with discrepancies | Branch head, Warehouse | Inc 8 | ✏️ | D |
| Branch requisition | Branch asks main for stock | Branch operator, Branch head | Inc 8 | ✏️ | T |
| Transfer approval | Approve, adjust quantities | Director, Branch head | Inc 8 | ✏️ | D |
| Transfer dispatch | Pick and dispatch at main | Warehouse | Inc 8 | ✏️ | P |
| Transfer receipt at branch | Count and confirm arrival; record shortages | Branch operator | Inc 8 | ✏️ | P |
| Incoming to branch | What is arriving and for whom, including customer orders routed through the branch (SCOPE gap 9) | Branch operator | Inc 6, 8 | ✏️ | T |

### A.12 Dispatch & delivery

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Dispatch queue | Orders and transfers ready to leave | Warehouse | Inc 6 | ✏️ | T |
| Delivery run | Group by vehicle and route (Medina transport, courier) | Warehouse | Inc 6 | ✏️ | D |
| Delivery note | Printable note per order or run | Warehouse | Inc 6 | ✏️ | D |
| Proof of delivery | Recipient name, photo or signature, partial delivery | Driver, Branch operator | Inc 6+ | ✏️ | P |
| Customer returns | Request, receive into quarantine, disposition | Sales, QA | Inc 8 | ✏️ | D |

### A.13 Planning (replenishment)

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Branch replenishment | Suggestions per branch with inputs and arithmetic shown | Planner, Branch head | Inc 9–10 | ✏️ | D |
| Warehouse allocation | Share scarce stock across branches | Planner | Inc 9–10 | ✏️ | D |
| Central purchasing plan | Weekly projection; buy, hold, transfer, return, review data | Planner, Procurement | Inc 9–10 | ✏️ | D |
| Suggestion detail | One product: cover, lead time, incoming, reservations, rule used | Planner | Inc 9–10 | ✏️ | D |
| Excess review | Stock above 3, 6, 12 months of cover | Planner, Director | Inc 9–10 | ✏️ | D |

### A.14 Reports

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Report library | List of reports the user may run | Director, Finance, Auditor | Inc 5+ | ✏️ | D |
| Sales report | By channel, agent, branch, customer, product | Director, Supervisor | Inc 5 | ✏️ | D |
| Stock and expiry report | Stock value, near-expiry, slow movers | Director, Warehouse | Inc 3 | ✏️ | D |
| Lost demand report | Asked for, not available, by product | Planner, Director | Inc 5 | ✏️ | D |
| Procurement report | Spend by supplier, lead times, open POs | Director, Procurement | Inc 7 | ✏️ | D |
| Export | CSV / PDF export with the same permissions as the screen | All report users | Inc 5+ | ✏️ | D |

### A.15 User administration

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Users list | Search, status, roles, branches; resend invitation, reset password by email | Admin | Inc 1 | 🟢 (no design; follows the customer list) | D |
| Invite user | Email, roles, branch scope | Admin | Inc 1 | ✏️ | D |
| User detail | Roles and branch access (`expected_version`), sessions, suspend, reactivate, revoke sessions | Admin | Inc 1 | ✏️ | D |
| Roles and permissions | Read-only matrix from `/roles` | Admin, Auditor | Inc 1 | ✏️ | D |
| Audit log | Filter by actor, action, record, date; event detail | Admin, Auditor | Inc 1 | ✏️ | D |

### A.16 System settings

| Screen | Purpose | Users | Backend | Design | Device |
| --- | --- | --- | --- | --- | --- |
| Organisation profile | Name, logo, currency, time zone | Admin | Inc 1 | ✏️ | D |
| Branches and locations | Create and edit branches and their locations | Admin | Inc 1 | ✏️ | D |
| Governed settings | Pricing percentages, cover days, discount limits; each with current value and history | Admin, Director | ADR 0007 | ✏️ | D |
| Propose setting change | New value, reason, effective date | Admin, Finance, Planner | ADR 0007 | ✏️ | D |
| Review setting change | Approve or reject (not the proposer) | Director | ADR 0007 | ✏️ | D |
| Number sequences | Prefixes for SO, PR, PO, GRN (read-only) | Admin | Inc 5+ | ✏️ | D |
| Branch sync status | Per-site sync lag, last contact, conflicts to review (ADR 0006) | Admin, Director | Sync increment | ✏️ | D |
| System health | API, database, background jobs, identity provider status | Admin | Inc 0, 11 | ✏️ | D |

### A.17 Accounts & finance, payments

Out of scope (no ledger, payments or M-Pesa; SCOPE.md). Hide these tiles for now. The only finance screens in scope are customer credit status (A.4), supplier invoice capture (A.9) and price management (A.6).
