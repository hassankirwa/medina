# Inventory module: stock out of Products, into its own module

Ticket: none (user request 2026-12-15, after testing: "can't comprehend difference between inventory
and warehouse"). Options 1 and 2 of the explanation: Products = what we sell, Inventory = how much we
have and where, Warehouse = the work of moving it (unchanged).

## Today (research 2026-12-15)

- The workspace tile **Inventory** (`features/workspace/modules.ts`) is not in `BUILT`, so it opens the
  "Not built yet" page. Every screen it promises is built, as tabs of Products
  (`features/products/ProductsShell.tsx` `PRODUCT_SECTIONS`): Batches & expiry, Lookup, Stock
  adjustments, Transfers, Stock take (placeholder). Product detail also carries Stock and Movements tabs.
- Backend stock API (all `inventory.*` permissions, already one domain):
  - `GET /branches/{id}/stock/balances` (rows by SKU, location, batch, bucket; cursor paged)
  - `GET /branches/{id}/stock/postings` (newest first, filter `kind` only, no lines, no SKU names)
  - `GET /stock/postings/{id}`, `POST /stock/postings/{id}/reverse`
  - `GET /branches/{id}/stock/reconciliation`, `POST /branches/{id}/stock/adjustments`
  - `GET /stock/batches`, `GET /skus/{id}/stock`, `GET /skus/{id}/movements`, reorder rules PUT/DELETE
  - `GET /products/overview` (needs `catalogue.read`): below reorder, out of stock, expiry buckets,
    quarantine, value at cost (BD-43 gated). Catalogue list has `stock_status` and `branch_id` filters.
- Stock take: only the permission `inventory.count.approve` exists. No tables, no endpoints.
- Page widths today vary: Lookup `max-w-md` (phone), Adjustments `max-w-4xl`, Transfers `max-w-6xl`,
  Batches `max-w-7xl`; AppShell content is `max-w-7xl`.
- Warehouse (`/warehouse`, board, pick, pack, delivery note, goods receiving tab) is untouched.

## Target

**Products** (`/products`): Products, Catalogue, Review, Import, Price lists, Categories & units.
Product detail keeps Overview, Pricing, Suppliers, Audit, and a compact stock card linking to Inventory.

**Inventory** (`/inventory`), tabs:

| Tab | Route | Source |
| --- | --- | --- |
| Overview | `/inventory` | new screen, new endpoint |
| Stock on hand | `/inventory/stock` | new screen on the catalogue-with-stock list |
| Product stock | `/inventory/p/$productId` | moved from product detail Stock + Movements + reorder rules |
| Batches & expiry | `/inventory/batches` | moved |
| Movements | `/inventory/movements` (+ posting drawer) | new screen, postings endpoint extended |
| Adjustments | `/inventory/adjustments`, `/inventory/p/$productId/adjust` | moved |
| Transfers | `/inventory/transfers[/new, /$id]` | moved |
| Stock take | `/inventory/stock-take` | per gate Q1 |
| Lookup (phone) | `/inventory/lookup` | moved |

Every old `/products/...` stock URL redirects to its new home (search params kept).

## Phases

### Phase 1: Backend
Verified when: `cd Backend; set -a; . ./.env; ./scripts/check.sh` passes; openapi regenerated.

#### Step 1.1: Inventory overview endpoint (Size: M)
- Acceptance: `GET /api/v1/inventory/overview?branch_id=` needs `inventory.stock.read` (not
  `catalogue.read`); returns quantities by bucket (usable, reserved, quarantine, damaged, expired),
  SKUs in stock, below reorder, out of stock, expiring ≤30 / 31–90 days and expired batches (null
  without `inventory.batch.read`), open transfers in and out, adjustments in the last 30 days, value at
  cost (null without BD-43 pricing permission), `stock_branch_ids`.
- Reuses the products overview queries; no new tables.
- Tests: e2e in `Backend/tests` for figures, per-branch scope, 403 without stock read, null fields
  without batch/pricing permission, 404 branch outside the caller's.
- Blocked by: none

#### Step 1.2: Movements feed filters (Size: S)
- Acceptance: `GET /branches/{id}/stock/postings` gains `sku_id`, `from`, `to` (site-local dates),
  `source_type`; each summary gains `line_count`, `net_quantity` and up to 3 `skus` (id, code, name).
  Existing callers unchanged (all new params optional, fields additive).
- Tests: e2e filters, date edges at site-local midnight, page continuation with filters.
- Blocked by: none

#### Step 1.3: Spec and client types (Size: XS)
- `scripts/openapi.sh`, then Frontend `npm run gen:api`.
- Blocked by: 1.1, 1.2

### Phase 2: Frontend move (no new screens yet)
Verified when: `npm run check` green; e2e green in mock mode; every old URL lands on the new screen.

#### Step 2.1: Inventory shell and routes (Size: M)
- `features/inventory/` with `InventoryShell` (tabs above, access from `inventory.*`, transfers perms),
  moved pages re-homed under `/inventory`, redirects from the old paths, `BUILT.inventory = "/inventory"`,
  Inventory tile permissions add `inventory.adjust.post` and the transfer permissions.
- Products shell loses the stock tabs; product detail Stock/Movements become a stock card with a link.
- Blocked by: none (pure move; can start before Phase 1)

#### Step 2.2: Mocks and e2e paths (Size: S)
- Mock handlers serve the new endpoints (overview, filtered postings); playwright specs updated to the
  new URLs; testing guide sections renamed.
- Blocked by: 1.3, 2.1

### Phase 3: Designed screens (full width, responsive)
Verified when: unit tests per screen, e2e for overview → stock → product → movements, screenshots at
375, 768, 1280 and 1920 px reviewed.

#### Step 3.1: Overview (Size: M)
- KPI cards (bucket quantities, value at cost when allowed), attention list (below reorder, out of
  stock, expiring, quarantine) each linking to the filtered screen, open transfers, recent movements,
  reconciliation badge. Branch switcher (all my branches / one).
- Blocked by: 1.3, 2.1

#### Step 3.2: Stock on hand (Size: M)
- Table by product: on hand, usable, reserved, quarantine, reorder level, status chip, nearest expiry;
  filters status / branch / category / search in the URL; cards on phones; sticky header and first
  column on wide screens.
- Blocked by: 2.1

#### Step 3.3: Movements (Size: M)
- Ledger table (date, posting no., kind, source link, products, net qty, by whom), filters in the URL,
  posting drawer with lines and reverse action for `inventory.adjust.post` holders.
- Blocked by: 1.3, 2.1

#### Step 3.4: Product stock page and width pass on moved screens (Size: M)
- Product stock page: by branch, by batch, reorder rules, movements. Moved screens adopt the
  module's width and responsive table pattern (Lookup stays phone-first).
- Blocked by: 2.1

### Phase 4: Stock take
Out of this plan (gate Q1). Own plan later: count sessions, blind counts, recounts, approval by
`inventory.count.approve` (never the counter), posting the differences.

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Warehouse module | Unchanged, separate | Floor task queue for phone users; user chose option 1+2, not merge |
| Overview endpoint | New `/inventory/overview`, not `/products/overview` | Needs `inventory.stock.read` only; stock-only figures |
| Old URLs | Redirect, keep params | Bookmarks, task links and testing guide links keep working |
| Stock take (Q1) | Separate plan later; tab stays a placeholder | Whole workflow with no backend; user 2026-12-15 |
| Width (Q2) | Edge to edge on wide screens, cards on phones | User 2026-12-15 |
| Product detail stock (Q3) | Move to `/inventory/p/$id`; product detail keeps a stock card + link | One home for stock; user 2026-12-15 |
| Design (Q4) | Build from existing Medina patterns, no design brief | User 2026-12-15 |
| Posting summary fields (build) | `skus` (≤3), `sku_count`, `posted_by_name`; no `net_quantity` | A sum across different products' base units means nothing; the feed needs who posted |
| Movements filter (build) | By pack (`sku`), picked through catalogue search | The API filters by SKU; a product can have several packs |
| Branch Transfers tile (build) | Opens Inventory → Transfers, no longer "not built" | Same confusion the user reported: transfers were built but the tile said otherwise |
| Product detail `?tab=stock|movements` (build) | Redirect to `/inventory/p/$id` | Old links keep working |

## Not yet specified
- Stock take: its own plan, after this one.

## Always / Never
- Always: backend tests for every new field and permission; mocks match the API; old links redirect.
- Never: change Warehouse or Dispatch screens; change stock posting rules; touch `schema.txt`.

## Progress
| Phase | Status |
| --- | --- |
| 1 Backend | done: overview endpoint, postings filters and fields; check.sh green (800 tests) |
| 2 Move | done: shell, routes, redirects, mocks, unit and e2e tests, testing guide |
| 3 Screens | done: overview, stock on hand, movements, product stock; widths reviewed at 375/768/1280/1920 |
| 4 Stock take | separate plan |
