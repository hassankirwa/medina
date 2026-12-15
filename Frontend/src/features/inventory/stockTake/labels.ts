//! Stock take words and rules the screens share (plan `stock-take`): status labels, who may
//! do what next, progress, the sheet's filters and scan lookup, the review's flags and
//! filters, the same-counter warning and the checks before approval. Pure, so unit-tested.

import type { Me } from "../../../api/client";
import { formatQty } from "../../products/labels";
import { branchesWith, canAt } from "../../products/stockAdjust";
import type { CountLine, CountStatus, StockCount, StockCountSummary } from "./api";

export const COUNT_STATUSES: CountStatus[] = ["counting", "submitted", "posted", "cancelled"];

export const COUNT_STATUS_LABEL: Record<CountStatus, string> = {
  counting: "Counting",
  submitted: "Waiting for review",
  posted: "Posted",
  cancelled: "Cancelled",
};

export const COUNT_STATUS_TONE: Record<CountStatus, string> = {
  counting: "bg-info-50 text-brand-700",
  submitted: "bg-warning-50 text-warning",
  posted: "bg-success-50 text-success",
  cancelled: "bg-line/60 text-ink-muted",
};

export function isCountStatus(v: unknown): v is CountStatus {
  return COUNT_STATUSES.includes(v as CountStatus);
}

/** Sites where `me` starts counts: count.post or count.approve there. */
export function startSites(me: Me) {
  const seen = new Map<string, ReturnType<typeof branchesWith>[number]>();
  for (const p of ["inventory.count.post", "inventory.count.approve"])
    for (const b of branchesWith(me, p)) seen.set(b.id, b);
  return [...seen.values()];
}

/** "Whole branch", "2 locations · 3 products", for the list. */
export function scopeText(
  c: Pick<StockCountSummary, "all_locations" | "all_skus" | "location_count">,
) {
  if (c.all_locations && c.all_skus) return "Whole branch";
  const where = c.all_locations
    ? "Every location"
    : `${c.location_count} ${c.location_count === 1 ? "location" : "locations"}`;
  return c.all_skus ? where : `${where} · chosen products`;
}

/** Counted of lines, as a whole percent (0 for an empty sheet). */
export function progress(c: Pick<StockCountSummary, "counted_count" | "line_count">): number {
  return c.line_count > 0 ? Math.floor((c.counted_count / c.line_count) * 100) : 0;
}

/** Who counted a line or submitted the count: they never review it (four eyes). */
export function isCountMaker(c: Pick<StockCount, "counter_ids" | "submitted_by">, userId: string) {
  return c.counter_ids.includes(userId) || c.submitted_by === userId;
}

export const SELF_REVIEW =
  "You counted lines on this count or submitted it, so someone else reviews it.";

export interface CountActions {
  /** Save counts and add found stock (count.post, while counting). */
  count: boolean;
  submit: boolean;
  /** The review screen: expected, counted and variance (a reviewer while submitted). */
  review: boolean;
  /** Send back for recount and approve; `reviewBlocked` says why a reviewer still can't. */
  decide: boolean;
  reviewBlocked: string | null;
  cancel: boolean;
  liftFreeze: boolean;
}

/** What `me` may do next on `c`, by the permissions the API checks at the count's site. */
export function countActions(c: StockCount, me: Me): CountActions {
  const post = canAt(me, c.branch_id, "inventory.count.post");
  const approve = canAt(me, c.branch_id, "inventory.count.approve");
  const open = c.status === "counting" || c.status === "submitted";
  const submitted = c.status === "submitted";
  return {
    count: c.status === "counting" && post,
    submit: c.status === "counting" && post,
    review: submitted && approve && !c.blind,
    decide: submitted && approve,
    reviewBlocked: submitted && approve && isCountMaker(c, me.user_id) ? SELF_REVIEW : null,
    cancel: open && approve,
    liftFreeze: open && approve && c.frozen,
  };
}

export const counted = (l: CountLine) => l.counted_base != null;

/** Lines without a count yet. */
export function uncounted(lines: CountLine[]): CountLine[] {
  return lines.filter((l) => !counted(l));
}

export type SheetFilter = "all" | "uncounted" | "counted";

export function sheetLines(lines: CountLine[], filter: SheetFilter): CountLine[] {
  const sorted = [...lines].sort((a, b) => a.line_no - b.line_no);
  if (filter === "uncounted") return sorted.filter((l) => !counted(l));
  if (filter === "counted") return sorted.filter(counted);
  return sorted;
}

/** Lines whose lot matches what was scanned or typed (case and spaces ignored). */
export function linesForLot(lines: CountLine[], scanned: string): CountLine[] {
  const want = scanned.trim().toUpperCase().replace(/\s+/g, "");
  if (!want) return [];
  return lines
    .filter((l) => l.lot_number.toUpperCase().replace(/\s+/g, "") === want)
    .sort((a, b) => Number(counted(a)) - Number(counted(b)) || a.line_no - b.line_no);
}

/**
 * The count a counter enters: whole units of 0 or more. "" or anything else is null.
 */
export function parseCount(raw: string): number | null {
  const t = raw.trim();
  if (!/^\d+$/.test(t)) return null;
  const n = Number(t);
  return Number.isSafeInteger(n) ? n : null;
}

/**
 * The same person counts a line again after it was sent back: allowed, but a second pair of
 * eyes is better. True when `userId` counted the round before, or already counts this round
 * after counting the one before.
 */
export function sameCounter(l: CountLine, userId: string): boolean {
  return l.round > 1 && l.previous_counter_id === userId;
}

/** A recount saved by whoever counted the round before (for the reviewer). */
export function recountedBySame(l: CountLine): boolean {
  return l.round > 1 && !!l.counted_by && l.counted_by === l.previous_counter_id;
}

export const hasVariance = (l: CountLine) => l.variance != null && l.variance !== 0;

export type ReviewFilter = "all" | "variance" | "moved" | "reserved";

export function reviewLines(lines: CountLine[], filter: ReviewFilter): CountLine[] {
  const keep = (l: CountLine) =>
    filter === "variance"
      ? hasVariance(l)
      : filter === "moved"
        ? !!l.moved_since_counted
        : filter === "reserved"
          ? (l.reserved_shortfall ?? 0) > 0
          : true;
  // Variances first, the largest first; then the sheet order.
  return lines
    .filter(keep)
    .sort(
      (a, b) =>
        Number(hasVariance(b)) - Number(hasVariance(a)) ||
        Math.abs(b.variance ?? 0) - Math.abs(a.variance ?? 0) ||
        a.line_no - b.line_no,
    );
}

export interface ReviewTotals {
  variances: number;
  moved: number;
  reserved: number;
  /** Units found over, and missing, in base units. */
  over: number;
  short: number;
  /** Net value of the variances, when the reader sees cost. */
  value: string | null;
}

export function reviewTotals(lines: CountLine[]): ReviewTotals {
  let micro = 0n;
  let anyValue = false;
  for (const l of lines) {
    if (l.value == null) continue;
    anyValue = true;
    micro += toMicro(l.value);
  }
  return {
    variances: lines.filter(hasVariance).length,
    moved: lines.filter((l) => !!l.moved_since_counted).length,
    reserved: lines.filter((l) => (l.reserved_shortfall ?? 0) > 0).length,
    over: lines.reduce((a, l) => a + Math.max(0, l.variance ?? 0), 0),
    short: lines.reduce((a, l) => a + Math.max(0, -(l.variance ?? 0)), 0),
    value: anyValue ? fromMicro(micro) : null,
  };
}

/** "12.50" / "-3.1" → millionths, exactly. */
function toMicro(v: string): bigint {
  const neg = v.trim().startsWith("-");
  const [int = "0", frac = ""] = v.trim().replace(/^[-+]/, "").split(".");
  const n = BigInt(int || "0") * 1_000_000n + BigInt((frac + "000000").slice(0, 6));
  return neg ? -n : n;
}

function fromMicro(n: bigint): string {
  const neg = n < 0n;
  const abs = neg ? -n : n;
  const int = abs / 1_000_000n;
  const frac = String(abs % 1_000_000n)
    .padStart(6, "0")
    .slice(0, 2);
  return `${neg ? "-" : ""}${int}.${frac}`;
}

/** "+3", "−2", "0". */
export function signedQty(n: number): string {
  const abs = new Intl.NumberFormat("en-KE").format(Math.abs(n));
  return n > 0 ? `+${abs}` : n < 0 ? `−${abs}` : "0";
}

/**
 * Variance lines still without a reason when `all` is the reason for every line and
 * `overrides` the per-line ones (line id → text).
 */
export function missingReasons(
  lines: CountLine[],
  all: string,
  overrides: Record<string, string>,
): CountLine[] {
  if (all.trim()) return [];
  return lines.filter(hasVariance).filter((l) => !overrides[l.id]?.trim());
}

/** The approve request's reasons: the shared one, and the lines that differ from it. */
export function approveBody(
  lines: CountLine[],
  all: string,
  overrides: Record<string, string>,
): { reason: string | null; lines: Array<{ line_id: string; reason: string }> } {
  const ids = new Set(lines.filter(hasVariance).map((l) => l.id));
  return {
    reason: all.trim() || null,
    lines: Object.entries(overrides)
      .filter(([id, r]) => ids.has(id) && r.trim())
      .map(([line_id, r]) => ({ line_id, reason: r.trim() })),
  };
}

/** `lines.<line_no>.reason` field errors from the API, by line number. */
export function reasonErrors(fields: Array<{ field: string; message: string }>) {
  const out: Record<number, string> = {};
  for (const f of fields) {
    const m = /^lines\.(\d+)\.reason$/.exec(f.field);
    if (m) out[Number(m[1])] ??= f.message;
  }
  return out;
}

/** Errors the screens put in their own words (the API's message follows underneath). */
export const COUNT_ERROR: Record<string, string> = {
  COUNT_SCOPE_OPEN:
    "Some of this stock is already in another open count. Finish or cancel that count first, or count something else.",
  COUNT_TOO_LARGE:
    "That is too much for one count. Count part of the branch at a time: a few locations or some products.",
  COUNT_LINE_EXISTS: "This stock is already on the sheet. Count it on its line instead.",
  COUNT_INCOMPLETE: "Some lines have no count yet. Count them, or press None found.",
  RESERVED_SHORTFALL:
    "Some lines would take stock that is reserved for customer orders. Release or move those reservations, or send the lines for recount, then approve.",
  STOCK_FROZEN:
    "This stock is frozen for a count. It can't move until the count is approved or cancelled, or the reviewer lifts the freeze.",
  SELF_APPROVAL: SELF_REVIEW,
  VERSION_CONFLICT: "Someone changed this count since you opened it. Reload to see the latest.",
  INVALID_STATE: "This count has moved on since you opened it. Reload to see where it is.",
  BATCH_MISMATCH: "This lot is already recorded with another expiry date. Check the pack.",
};

/** "2 box (200 tablet)", or "200 tablet"; "None found" for zero. */
export function enteredText(
  l: Pick<CountLine, "counted_base" | "entered_quantity" | "entered_unit" | "base_unit">,
): string {
  if (l.counted_base == null) return "Not counted yet";
  if (l.counted_base === 0) return "None found";
  const base = `${formatQty(l.counted_base)} ${l.base_unit}`;
  if (l.entered_unit && l.entered_unit !== l.base_unit && l.entered_quantity != null)
    return `${formatQty(l.entered_quantity)} ${l.entered_unit} (${base})`;
  return base;
}
