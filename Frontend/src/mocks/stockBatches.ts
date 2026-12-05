//! Mock batches, per-branch SKU stock and the products overview, for the Batches
//! & expiry screen and the mobile lookup. Synthetic lots on the mock catalogue's
//! approved SKU, dated relative to today so every expiry window has rows. It
//! applies the API's access rules: stock needs `inventory.stock.read`, lots and
//! expiry also `inventory.batch.read`, at each branch shown.

import { delay, http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { catalogueRecords } from "./catalogue";
import { branches, personas } from "./personas";

type Row = Schemas["BatchStockDto"];
type Quantities = Schemas["BucketQuantitiesDto"];
type BranchKey = keyof typeof branches;

const BATCH = (n: number) => `20000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const LOCATION: Record<BranchKey, { id: string; code: string; name: string }> = {
  main: { id: "30000000-0000-4000-8000-000000000001", code: "MAIN.WH", name: "Main store" },
  mombasa: { id: "30000000-0000-4000-8000-000000000002", code: "MSA.SHOP", name: "Shop floor" },
  kisumu: { id: "30000000-0000-4000-8000-000000000003", code: "KSM.SHOP", name: "Shop floor" },
};
const QA = { id: "30000000-0000-4000-8000-000000000004", code: "MAIN.QA", name: "Quarantine" };

interface Lot {
  n: number;
  lot: string;
  branch: BranchKey;
  location?: typeof QA;
  /** Days from today to expiry. */
  days: number;
  month?: boolean;
  available?: number;
  quarantine?: number;
  damaged?: number;
  expired?: number;
}

/** Synthetic lots: one expired, two within 30 days, two in 31–90, the rest later. */
const LOTS: Lot[] = [
  { n: 1, lot: "SYN-EXP-01", branch: "mombasa", days: -5, available: 32 },
  { n: 2, lot: "SYN-ORS-12", branch: "main", days: 26, available: 1200 },
  { n: 2, lot: "SYN-ORS-12", branch: "mombasa", days: 26, available: 400 },
  { n: 3, lot: "SYN-QA-02", branch: "main", location: QA, days: 41, quarantine: 100 },
  { n: 4, lot: "SYN-MF-23", branch: "main", days: 57, available: 700 },
  { n: 5, lot: "SYN-AM-24", branch: "kisumu", days: 85, available: 500 },
  { n: 6, lot: "SYN-DM-07", branch: "main", days: 150, available: 80, damaged: 20 },
  { n: 7, lot: "SYN-LOT-1", branch: "main", days: 200, month: true, available: 1200 },
  { n: 8, lot: "SYN-LOT-9", branch: "kisumu", days: 330, available: 300 },
];

/** Reorder rules: Mombasa runs low, Nairobi is fine, Kisumu has none. */
const RULES: Partial<Record<BranchKey, { reorder_at: number; max: number }>> = {
  main: { reorder_at: 500, max: 4000 },
  mombasa: { reorder_at: 500, max: 1500 },
};

function err(status: number, code: string, message: string) {
  return HttpResponse.json(
    { code, message, request_id: `mock-${Math.random().toString(16).slice(2, 10)}`, details: {} },
    { status },
  );
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

/** Branches where `me` holds every permission in `perms`. */
function branchKeys(me: Me, perms: string[]): BranchKey[] {
  const org = new Set(me.organization_permissions);
  const ids = me.branches
    .filter((b) => perms.every((p) => org.has(p) || b.permissions.includes(p)))
    .map((b) => b.branch.id);
  return (Object.keys(branches) as BranchKey[]).filter((k) => ids.includes(branches[k].id));
}

const iso = (d: Date) => d.toISOString().slice(0, 10);

function todayUtc(): Date {
  const now = new Date();
  return new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate()));
}

function approvedSku() {
  const all = catalogueRecords();
  const sku = all.find((r) => r.entity === "sku" && r.status === "approved");
  if (!sku || sku.entity !== "sku") return null;
  const product = all.find((r) => r.id === sku.product_id);
  return { sku, productLabel: product?.entity === "product" ? product.display_label : "" };
}

/** Every mock batch row, dated from today. */
function allRows(): Row[] {
  const s = approvedSku();
  if (!s) return [];
  const today = todayUtc();
  return LOTS.map((l) => {
    let exp = new Date(today.getTime() + l.days * 86_400_000);
    if (l.month) exp = new Date(Date.UTC(exp.getUTCFullYear(), exp.getUTCMonth(), 1));
    const daysLeft = Math.round((exp.getTime() - today.getTime()) / 86_400_000);
    const expired = daysLeft <= 0;
    const q = {
      available: l.available ?? 0,
      quarantine: l.quarantine ?? 0,
      damaged: l.damaged ?? 0,
      expired: l.expired ?? 0,
    };
    const loc = l.location ?? LOCATION[l.branch];
    const b = branches[l.branch];
    return {
      batch_id: BATCH(l.n),
      lot_number: l.lot,
      expires_on: iso(exp),
      expiry_precision: l.month ? "month" : "day",
      manufactured_on: null,
      days_left: daysLeft,
      expired,
      sku_id: s.sku.id,
      stock_code: s.sku.stock_code,
      sku_label: s.sku.display_label,
      base_unit: s.sku.base_unit,
      product_id: s.sku.product_id,
      product_label: s.productLabel,
      branch_id: b.id,
      branch_code: b.code,
      branch_name: b.name,
      location_id: loc.id,
      location_code: loc.code,
      location_name: loc.name,
      quantities: {
        ...q,
        on_hand: q.available + q.quarantine + q.damaged + q.expired,
        usable: expired ? 0 : q.available,
      },
      first_received_at: "2026-11-20T08:00:00Z",
    };
  }).sort(
    (a, b) =>
      a.expires_on.localeCompare(b.expires_on) ||
      a.lot_number.localeCompare(b.lot_number) ||
      a.location_code.localeCompare(b.location_code),
  );
}

function inWindow(r: Row, w: string | null): boolean {
  const d = r.days_left;
  switch (w) {
    case null:
      return true;
    case "expired":
      return d <= 0;
    case "within_30_days":
      return d >= 1 && d <= 30;
    case "within_31_to_90_days":
      return d >= 31 && d <= 90;
    case "short_dated":
      return d <= 90;
    default:
      return false;
  }
}

const zero = (): Quantities => ({
  available: 0,
  quarantine: 0,
  damaged: 0,
  expired: 0,
  on_hand: 0,
  usable: 0,
});

function add(into: Quantities, q: Quantities) {
  for (const k of Object.keys(into) as Array<keyof Quantities>) into[k] += q[k];
}

function status(usable: number, rule?: { reorder_at: number }): Schemas["StockStatusDto"] {
  if (usable <= 0) return "out_of_stock";
  if (rule && usable <= rule.reorder_at) return "below_reorder";
  return "in_stock";
}

/** Out of scope branch: the API answers 404 for a branch_id the caller can't read. */
function scope(me: Me, perms: string[], branchId: string | null): BranchKey[] | null {
  const keys = branchKeys(me, perms);
  if (!branchId) return keys;
  const k = keys.find((x) => branches[x].id === branchId);
  return k ? [k] : null;
}

export const stockBatchHandlers = [
  http.get("*/api/v1/stock/batches", async ({ request }) => {
    await delay(120);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const p = (k: string) => url.searchParams.get(k);
    const need = ["inventory.stock.read", "inventory.batch.read"];
    if (branchKeys(me, need).length === 0)
      return err(403, "FORBIDDEN", "inventory.stock.read and inventory.batch.read are required");
    const keys = scope(me, need, p("branch_id"));
    if (!keys) return err(404, "NOT_FOUND", "branch not found");
    const ids = new Set(keys.map((k) => branches[k].id));
    const bucket = p("bucket") as keyof Quantities | null;
    const rows = allRows().filter(
      (r) =>
        ids.has(r.branch_id) &&
        (!p("sku_id") || r.sku_id === p("sku_id")) &&
        (!p("product_id") || r.product_id === p("product_id")) &&
        inWindow(r, p("expiry")) &&
        (!bucket || r.quantities[bucket] > 0),
    );
    const limit = Math.min(200, Math.max(1, Number(p("limit") ?? 50)));
    const start = Number(p("after") ?? 0);
    const items = rows.slice(start, start + limit);
    const next = start + limit < rows.length ? String(start + limit) : null;
    return HttpResponse.json({ items, next_cursor: next });
  }),

  http.get("*/api/v1/skus/:skuId/stock", async ({ params, request }) => {
    await delay(100);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const need = ["inventory.stock.read"];
    if (branchKeys(me, need).length === 0)
      return err(403, "FORBIDDEN", "inventory.stock.read is required");
    const sku = catalogueRecords().find((r) => r.entity === "sku" && r.id === params.skuId);
    if (!sku) return err(404, "NOT_FOUND", "SKU not found");
    const keys = scope(me, need, new URL(request.url).searchParams.get("branch_id"));
    if (!keys) return err(404, "NOT_FOUND", "branch not found");
    const rows = allRows().filter((r) => r.sku_id === sku.id);
    const total = zero();
    const out = keys.map((k) => {
      const b = branches[k];
      const q = zero();
      for (const r of rows) if (r.branch_id === b.id) add(q, r.quantities);
      add(total, q);
      const rule = RULES[k];
      const perms = me.branches.find((x) => x.branch.id === b.id)?.permissions ?? [];
      return {
        branch_id: b.id,
        branch_code: b.code,
        branch_name: b.name,
        quantities: q,
        reorder_rule: rule
          ? {
              branch_id: b.id,
              sku_id: sku.id,
              ...rule,
              version: 1,
              updated_by: "00000000-0000-4000-8000-0000000000a2",
              updated_at: "2026-11-20T08:00:00Z",
            }
          : null,
        status: status(q.usable, rule),
        can_manage_rule:
          perms.includes("inventory.rules.manage") ||
          me.organization_permissions.includes("inventory.rules.manage"),
      };
    });
    return HttpResponse.json({ sku_id: sku.id, branches: out, total });
  }),

  http.get("*/api/v1/products/overview", async ({ request }) => {
    await delay(100);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const all = catalogueRecords();
    const products = all.filter((r) => r.entity === "product");
    const approved = products.filter((r) => r.status === "approved");
    const keys = scope(
      me,
      ["inventory.stock.read"],
      new URL(request.url).searchParams.get("branch_id"),
    );
    if (!keys) return err(404, "NOT_FOUND", "branch not found");
    const ids = new Set(keys.map((k) => branches[k].id));
    const rows = allRows().filter((r) => ids.has(r.branch_id));
    const count = (f: (r: Row) => boolean) =>
      new Set(rows.filter(f).map((r) => `${r.batch_id}:${r.branch_id}`)).size;
    const skus = all.filter((r) => r.entity === "sku" && r.status === "approved");
    const withSku = new Set(skus.map((s) => (s.entity === "sku" ? s.product_id : "")));
    const worst = approved.map((p) => {
      if (!withSku.has(p.id)) return "no_sku";
      const st = keys.map((k) => {
        const usable = rows
          .filter((r) => r.product_id === p.id && r.branch_id === branches[k].id)
          .reduce((n, r) => n + r.quantities.usable, 0);
        return status(usable, RULES[k]);
      });
      return st.includes("out_of_stock")
        ? "out_of_stock"
        : st.includes("below_reorder")
          ? "below_reorder"
          : "in_stock";
    });
    return HttpResponse.json({
      active_products: approved.length,
      inactive_products: products.filter((r) => r.status === "inactive").length,
      prescription_products: 0,
      categories_in_use: 0,
      stock_branch_ids: keys.map((k) => branches[k].id),
      stock:
        keys.length === 0
          ? null
          : {
              below_reorder: worst.filter((s) => s === "below_reorder").length,
              out_of_stock: worst.filter((s) => s === "out_of_stock").length,
              without_sku: worst.filter((s) => s === "no_sku").length,
              expired_batches: count((r) => r.days_left <= 0),
              expiring_within_30_days: count((r) => r.days_left >= 1 && r.days_left <= 30),
              expiring_in_31_to_90_days: count((r) => r.days_left >= 31 && r.days_left <= 90),
              quarantine_batches: count((r) => r.quantities.quarantine > 0),
            },
    } satisfies Schemas["ProductsOverviewDto"]);
  }),
];
