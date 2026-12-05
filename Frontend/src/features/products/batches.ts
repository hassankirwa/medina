//! Pure helpers for the Batches & expiry screen and the mobile lookup: the
//! expiry tabs held in the URL, the suggested next step for a batch, the
//! 12-month expiry chart, the pick-first batch and the recently viewed list.

import type { Schemas } from "../../api/client";

export type BatchRow = Schemas["BatchStockDto"];
export type ExpiryWindow = Schemas["ExpiryWindowDto"];
export type Bucket = Schemas["StockBucketDto"];

/** The filter tabs, as written in the URL (`?view=`). */
export const BATCH_VIEWS = ["short", "expired", "30", "90", "quarantine", "all"] as const;
export type BatchView = (typeof BATCH_VIEWS)[number];

export const VIEW_LABEL: Record<BatchView, string> = {
  short: "All short-dated",
  expired: "Expired",
  "30": "1–30 days",
  "90": "31–90 days",
  quarantine: "Quarantine",
  all: "All batches",
};

export function isBatchView(v: unknown): v is BatchView {
  return typeof v === "string" && (BATCH_VIEWS as readonly string[]).includes(v);
}

/** The API filters behind a tab. */
export function viewQuery(view: BatchView): { expiry?: ExpiryWindow; bucket?: Bucket } {
  switch (view) {
    case "short":
      return { expiry: "short_dated" };
    case "expired":
      return { expiry: "expired" };
    case "30":
      return { expiry: "within_30_days" };
    case "90":
      return { expiry: "within_31_to_90_days" };
    case "quarantine":
      return { bucket: "quarantine" };
    case "all":
      return {};
  }
}

export type Tone = "danger" | "warning" | "info" | "neutral";

export const TONE_CLASS: Record<Tone, string> = {
  danger: "bg-danger-50 text-danger",
  warning: "bg-warning-50 text-warning",
  info: "bg-brand-50 text-brand-700",
  neutral: "bg-white text-ink-muted ring-1 ring-line",
};

/** "Expired 5 d", "Expires today"... as the days-left chip reads. */
export function daysLeft(row: Pick<BatchRow, "days_left" | "expired">): {
  label: string;
  tone: Tone;
} {
  const d = row.days_left;
  if (row.expired || d <= 0) {
    return { label: d === 0 ? "Expired today" : `Expired ${-d} d ago`, tone: "danger" };
  }
  if (d <= 30) return { label: d === 1 ? "1 day" : `${d} days`, tone: "warning" };
  if (d <= 90) return { label: `${d} days`, tone: "info" };
  return { label: `${d} days`, tone: "neutral" };
}

export type NextStep =
  | { kind: "remove"; label: string }
  | { kind: "quarantine"; label: string }
  | { kind: "advice"; label: string }
  | { kind: "none"; label: string };

/**
 * What to do about a batch. Only expired stock and quarantine decisions are
 * actions the system supports today; the rest is advice, not a workflow.
 */
export function nextStep(row: BatchRow): NextStep {
  const q = row.quantities;
  if (row.expired || row.days_left <= 0) {
    return q.available > 0
      ? { kind: "remove", label: "Take off the shelf: adjust out or return" }
      : { kind: "advice", label: "Already out of sale: dispose or return" };
  }
  if (q.quarantine > 0) return { kind: "quarantine", label: "Decide in the quarantine queue" };
  if (row.days_left <= 30) return { kind: "advice", label: "Sell or return to the supplier first" };
  if (row.days_left <= 90) return { kind: "advice", label: "Pick and sell this batch first" };
  return { kind: "none", label: "No action needed" };
}

/** The quantity a row shows under a tab: the quarantine bucket under Quarantine, else on hand. */
export function rowQuantity(row: BatchRow, view: BatchView): number {
  return view === "quarantine" ? row.quantities.quarantine : row.quantities.on_hand;
}

const MONTH = new Intl.DateTimeFormat("en-KE", { month: "short", timeZone: "UTC" });
const MONTH_YEAR = new Intl.DateTimeFormat("en-KE", {
  month: "short",
  year: "numeric",
  timeZone: "UTC",
});
const DAY = new Intl.DateTimeFormat("en-KE", { dateStyle: "medium", timeZone: "UTC" });

/** A batch expiry as printed: month-only expiries show the month, not the first day. */
export function formatExpiry(expiresOn: string, precision: string): string {
  const d = new Date(`${expiresOn}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return expiresOn;
  return precision === "month" ? MONTH_YEAR.format(d) : DAY.format(d);
}

export interface MonthBar {
  /** `YYYY-MM`. */
  key: string;
  label: string;
  year: number;
  quantity: number;
  batches: number;
}

/**
 * Quantity on hand by month of expiry, for the 12 months from `today`'s month.
 * Rows already expired or past the horizon are left out.
 */
export function expiryByMonth(rows: BatchRow[], today: Date): MonthBar[] {
  const y0 = today.getUTCFullYear();
  const m0 = today.getUTCMonth();
  const bars: MonthBar[] = Array.from({ length: 12 }, (_, i) => {
    const d = new Date(Date.UTC(y0, m0 + i, 1));
    return {
      key: `${d.getUTCFullYear()}-${String(d.getUTCMonth() + 1).padStart(2, "0")}`,
      label: MONTH.format(d),
      year: d.getUTCFullYear(),
      quantity: 0,
      batches: 0,
    };
  });
  const index = new Map(bars.map((b, i) => [b.key, i]));
  for (const r of rows) {
    if (r.expired || r.days_left <= 0) continue;
    const i = index.get(r.expires_on.slice(0, 7));
    if (i === undefined) continue;
    const bar = bars[i]!;
    bar.quantity += r.quantities.on_hand;
    bar.batches += 1;
  }
  return bars;
}

/** The first day after the chart's 12 months (`YYYY-MM-DD`): load batches until this. */
export function horizonEnd(today: Date): string {
  const d = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + 12, 1));
  return d.toISOString().slice(0, 10);
}

/**
 * The batch to pick first: the soonest-expiring one with sellable stock. Rows come
 * soonest expiry first from the API; this does not trust that order.
 */
export function pickFirst(rows: BatchRow[]): BatchRow | null {
  let best: BatchRow | null = null;
  for (const r of rows) {
    if (r.expired || r.days_left <= 0 || r.quantities.usable <= 0) continue;
    if (!best || r.expires_on < best.expires_on) best = r;
  }
  return best;
}

// Recently viewed products on the lookup screen, kept for this browser tab only.

export interface RecentItem {
  productId: string;
  label: string;
  viewedAt: string;
}

export const RECENT_KEY = "medina.products.lookup.recent";
export const RECENT_MAX = 8;

export function readRecent(storage: Storage = window.sessionStorage): RecentItem[] {
  try {
    const raw: unknown = JSON.parse(storage.getItem(RECENT_KEY) ?? "[]");
    if (!Array.isArray(raw)) return [];
    return raw
      .filter(
        (x): x is RecentItem =>
          typeof x === "object" &&
          x !== null &&
          typeof (x as RecentItem).productId === "string" &&
          typeof (x as RecentItem).label === "string" &&
          typeof (x as RecentItem).viewedAt === "string",
      )
      .slice(0, RECENT_MAX);
  } catch {
    return [];
  }
}

/** Puts a product at the top of the list (once), keeping the newest `RECENT_MAX`. */
export function pushRecent(
  item: RecentItem,
  storage: Storage = window.sessionStorage,
): RecentItem[] {
  const next = [item, ...readRecent(storage).filter((r) => r.productId !== item.productId)].slice(
    0,
    RECENT_MAX,
  );
  try {
    storage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Storage full or blocked: the list just isn't kept.
  }
  return next;
}

export function clearRecent(storage: Storage = window.sessionStorage): void {
  try {
    storage.removeItem(RECENT_KEY);
  } catch {
    // Nothing to do.
  }
}
