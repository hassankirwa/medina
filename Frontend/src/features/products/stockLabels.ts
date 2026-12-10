//! Words, tones and small rules for the catalogue and product detail screens.
//! The API decides every figure; these only label, order and explain them.

import type {
  BatchStock,
  BranchStock,
  Movement,
  ProductListFilter,
  ProductStockStatus,
  Schedule,
  SkuStockByBranch,
  StockStatus,
} from "./stockApi";
import { humanize } from "./labels";

export const PRODUCT_STOCK_LABEL: Record<ProductStockStatus, string> = {
  in_stock: "In stock",
  below_reorder: "Low stock",
  out_of_stock: "Out of stock",
  no_sku: "No SKU yet",
};

export const PRODUCT_STOCK_TONE: Record<ProductStockStatus, string> = {
  in_stock: "bg-success-50 text-success",
  below_reorder: "bg-warning-50 text-warning",
  out_of_stock: "bg-danger-50 text-danger",
  no_sku: "bg-line/60 text-ink-muted",
};

export const PRODUCT_STOCK_BAR: Record<ProductStockStatus, string> = {
  in_stock: "bg-success",
  below_reorder: "bg-warning",
  out_of_stock: "bg-danger",
  no_sku: "bg-line",
};

/** At one branch, against its reorder rule. */
export function branchStockLabel(row: Pick<BranchStock, "status" | "reorder_rule">): string {
  if (row.status === "out_of_stock") return "Out of stock";
  if (row.status === "below_reorder") return "Below reorder level";
  return row.reorder_rule ? "Healthy" : "In stock · no rule";
}

/** How much brings a branch back up to its maximum; null without a rule or when not low. */
export function topUpQuantity(row: Pick<BranchStock, "status" | "reorder_rule" | "quantities">) {
  if (!row.reorder_rule || row.status === "in_stock") return null;
  const need = row.reorder_rule.max - row.quantities.available_to_promise;
  return need > 0 ? need : null;
}

/**
 * How a product stands over the branches read, the way the API rates it in the
 * list: nothing available to sell (sellable less reserved) anywhere is out of
 * stock; otherwise any branch at or below its reorder level makes it low. Null
 * until a SKU's stock is known.
 */
export function productStockStatus(
  skus: Array<Pick<SkuStockByBranch, "branches" | "total"> | null>,
): ProductStockStatus | null {
  if (skus.length === 0 || skus.some((s) => s == null)) return null;
  const known = skus as Array<Pick<SkuStockByBranch, "branches" | "total">>;
  if (known.reduce((n, s) => n + s.total.available_to_promise, 0) === 0) return "out_of_stock";
  const low = known.some((s) =>
    s.branches.some(
      (b) => b.reorder_rule && b.quantities.available_to_promise <= b.reorder_rule.reorder_at,
    ),
  );
  return low ? "below_reorder" : "in_stock";
}

/** A whole number of base units typed by a person, or null (never a float). */
export function parseWholeUnits(text: string): number | null {
  const t = text.trim().replace(/,/g, "");
  if (!/^\d{1,15}$/.test(t)) return null;
  return Number(t);
}

export const BRANCH_STOCK_TONE: Record<StockStatus, string> = {
  in_stock: "bg-success-50 text-success",
  below_reorder: "bg-warning-50 text-warning",
  out_of_stock: "bg-danger-50 text-danger",
};

export const SCHEDULE_SHORT: Record<Schedule, string> = { otc: "OTC", rx: "Rx" };
export const SCHEDULE_LONG: Record<Schedule, string> = {
  otc: "OTC · no prescription",
  rx: "Rx · prescription only",
};
export const SCHEDULE_TONE: Record<Schedule, string> = {
  otc: "bg-brand-50 text-brand-700",
  rx: "bg-danger-50 text-danger",
};

const MONTH = new Intl.DateTimeFormat("en-KE", {
  month: "short",
  year: "numeric",
  timeZone: "UTC",
});
const DAY = new Intl.DateTimeFormat("en-KE", {
  day: "2-digit",
  month: "short",
  year: "numeric",
  timeZone: "UTC",
});

/** "2027-06-30" → "30 Jun 2027"; a month-only expiry → "Jun 2027". */
export function formatDate(date: string, precision: "day" | "month" | string = "day"): string {
  const d = new Date(`${date.slice(0, 10)}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return date;
  return precision === "month" ? MONTH.format(d) : DAY.format(d);
}

/** Whole days from `today` (YYYY-MM-DD) to `date`. */
export function daysUntil(date: string, today: string = localToday()): number {
  const a = Date.parse(`${today}T00:00:00Z`);
  const b = Date.parse(`${date.slice(0, 10)}T00:00:00Z`);
  return Math.round((b - a) / 86_400_000);
}

export function localToday(now: Date = new Date()): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export type ExpiryBand = "expired" | "within_30" | "within_90" | "later";

export function expiryBand(days: number): ExpiryBand {
  if (days <= 0) return "expired";
  if (days <= 30) return "within_30";
  if (days <= 90) return "within_90";
  return "later";
}

export const EXPIRY_TEXT_TONE: Record<ExpiryBand, string> = {
  expired: "font-semibold text-danger",
  within_30: "font-semibold text-danger",
  within_90: "font-semibold text-warning",
  later: "",
};

export function daysLeftLabel(days: number): string {
  if (days <= 0) return days === 0 ? "expires today" : "expired";
  return days === 1 ? "1 day left" : `${days} days left`;
}

/** "+150", "−2" (a true minus sign), "0". */
export function signedQty(n: number): string {
  const s = new Intl.NumberFormat("en-KE").format(Math.abs(n));
  return n > 0 ? `+${s}` : n < 0 ? `−${s}` : "0";
}

/** Share of on-hand stock that can be sold, 0-100 (the bar in the stock column). */
export function sellableShare(
  usable: number | null | undefined,
  onHand: number | null | undefined,
) {
  if (!usable || !onHand || onHand <= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((usable / onHand) * 100)));
}

const SOURCE_LABEL: Record<string, string> = {
  goods_receipt: "Goods receipt",
  stock_adjustment: "Stock adjustment",
  quality_decision: "Quality decision",
  posting_reversal: "Reversal",
  transfer_dispatch: "Transfer dispatched",
  transfer_release: "Transfer received (released from transit)",
  transfer_receipt: "Transfer received",
  transfer_resolution: "Transfer short settled",
  transfer_resolution_receipt: "Transfer short found",
  pick_list_line: "Picked for an order",
  pick_return: "Picked stock returned to the shelf",
  delivery_dispatch: "Dispatched on a delivery run",
  delivery_issue: "Delivered to the customer",
  delivery_return: "Returned from a delivery run",
  hand_over_pick: "Handed over at the counter (picked)",
  hand_over_dispatch: "Handed over at the counter",
  hand_over_issue: "Handed over at the counter (issued)",
};

/** "Goods receipt · batch PN-2411", "Stock adjustment · damaged in handling". */
export function movementTitle(m: Movement): string {
  const what = SOURCE_LABEL[m.source_type] ?? humanize(m.source_type);
  const lots = [...new Set(m.lines.map((l) => l.lot_number).filter(Boolean))];
  const parts = [what];
  if (m.kind === "bucket_move") {
    const buckets = [...new Set(m.lines.map((l) => humanize(l.bucket)))];
    parts.push(buckets.join(" → "));
  }
  if (m.reason) parts.push(m.reason);
  if (lots.length > 0) parts.push(`batch ${lots.join(", ")}`);
  return parts.join(" · ");
}

export function movementTone(m: Movement): string {
  if (m.kind === "bucket_move" || m.net_quantity === 0) return "bg-info-50 text-brand-700";
  return m.net_quantity > 0 ? "bg-success-50 text-success" : "bg-danger-50 text-danger";
}

export type PickOrder =
  { kind: "pick"; rank: number } | { kind: "expired" } | { kind: "held"; bucket: string };

/**
 * First-expiry-first-out order per branch: sellable batches ranked by expiry
 * (the API already lists soonest first), expired and held stock never picked.
 */
export function fefoOrder(rows: BatchStock[]): Map<string, PickOrder> {
  const out = new Map<string, PickOrder>();
  const rankAt = new Map<string, { expiry: string; rank: number }>();
  const sorted = [...rows].sort((a, b) => a.expires_on.localeCompare(b.expires_on));
  for (const r of sorted) {
    const key = batchRowKey(r);
    if (r.expired) {
      out.set(key, { kind: "expired" });
      continue;
    }
    if (r.quantities.usable <= 0) {
      const held = (["quarantine", "damaged"] as const).find((b) => r.quantities[b] > 0);
      out.set(key, { kind: "held", bucket: held ?? "available" });
      continue;
    }
    // The same expiry at two locations of a branch shares a rank; the next expiry goes up one.
    const prev = rankAt.get(r.branch_id);
    const rank = !prev ? 1 : prev.expiry === r.expires_on ? prev.rank : prev.rank + 1;
    rankAt.set(r.branch_id, { expiry: r.expires_on, rank });
    out.set(key, { kind: "pick", rank });
  }
  return out;
}

export function batchRowKey(r: Pick<BatchStock, "batch_id" | "location_id">): string {
  return `${r.batch_id}:${r.location_id}`;
}

export function ordinal(n: number): string {
  if (n % 100 >= 11 && n % 100 <= 13) return `${n}th`;
  const suffix: Record<number, string> = { 1: "st", 2: "nd", 3: "rd" };
  return `${n}${suffix[n % 10] ?? "th"}`;
}

export function pickLabel(p: PickOrder | undefined): string {
  if (!p) return "—";
  if (p.kind === "expired") return "Expired · do not pick";
  if (p.kind === "held") return `${humanize(p.bucket)} · not for sale`;
  return p.rank === 1 ? "1st · FEFO" : ordinal(p.rank);
}

// ------------------------------------------------------------- catalogue view

/** The status tabs on the catalogue. `undefined` is "All products". */
export const CATALOGUE_VIEWS = ["low", "expiring", "rx", "inactive"] as const;
export type CatalogueView = (typeof CATALOGUE_VIEWS)[number];

export const STOCK_FILTERS = ["in_stock", "below_reorder", "out_of_stock", "no_sku"] as const;

export interface CatalogueSearch {
  q?: string;
  view?: CatalogueView;
  category?: string;
  schedule?: Schedule;
  stock?: ProductStockStatus;
  branch?: string;
}

/** What the catalogue asks the API for: a tab narrows on top of the filters. */
export function listFilterFor(s: CatalogueSearch): ProductListFilter {
  const f: ProductListFilter = { status: "approved" };
  if (s.q) f.q = s.q;
  if (s.category) f.category_id = s.category;
  if (s.schedule) f.schedule = s.schedule;
  if (s.stock) f.stock_status = s.stock;
  if (s.branch) f.branch_id = s.branch;
  switch (s.view) {
    case "low":
      f.stock_status = "below_reorder";
      break;
    case "expiring":
      f.expiring = true;
      break;
    case "rx":
      f.schedule = "rx";
      break;
    case "inactive":
      f.status = "inactive";
      break;
  }
  return f;
}

const str = (v: unknown) => (typeof v === "string" && v.trim() !== "" ? v : undefined);

/** The catalogue's URL search, checked: unknown values are dropped. */
export function catalogueSearch(s: Record<string, unknown>): CatalogueSearch {
  return {
    q: str(s.q),
    view: CATALOGUE_VIEWS.find((v) => v === s.view),
    category: str(s.category),
    schedule: (["otc", "rx"] as const).find((v) => v === s.schedule),
    stock: STOCK_FILTERS.find((v) => v === s.stock),
    branch: str(s.branch),
  };
}

/** The detail page's tabs after Overview, as in the design; held in the URL (`?tab=`). */
export const DETAIL_TABS = ["stock", "pricing", "suppliers", "movements", "audit"] as const;
export type DetailTab = (typeof DETAIL_TABS)[number];

/** "Showing 51–100 of 1,248". */
export function pageRange(pageIndex: number, limit: number, count: number, total: number): string {
  const fmt = new Intl.NumberFormat("en-KE");
  if (count === 0) return `Showing 0 of ${fmt.format(total)}`;
  const start = pageIndex * limit + 1;
  return `Showing ${fmt.format(start)}–${fmt.format(start + count - 1)} of ${fmt.format(total)}`;
}
